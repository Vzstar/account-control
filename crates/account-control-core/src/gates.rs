use std::f64::consts::PI;
use std::path::Path;

use image::imageops::FilterType;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::domain::{
    AccountVariantPayload, CardKind, CardSpec, ComplianceGateReport, ComplianceViolation,
    DeduplicationGateReport, DeduplicationMatch, ProhibitedRule, RenderedCardFile,
};
use crate::error::CoreError;

pub const XHS_MAX_TITLE_CHARS: usize = 20;
pub const XHS_MAX_BODY_CHARS: usize = 1000;
pub const XHS_MIN_HASHTAGS: usize = 1;
pub const XHS_MAX_HASHTAGS: usize = 10;
pub const XHS_MIN_CARDS: usize = 4;
pub const XHS_MAX_CARDS: usize = 9;
pub const XHS_CARD_WIDTH: u32 = 1080;
pub const XHS_CARD_HEIGHT: u32 = 1440;
pub const XHS_MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
pub const LOCAL_EMBEDDING_DIM: usize = 4096;

#[derive(Debug, Clone, Copy)]
pub struct DeduplicationThresholds {
    pub max_sibling_cosine: f32,
    pub max_history_cosine: f32,
    pub min_phash_hamming: u32,
}

impl Default for DeduplicationThresholds {
    fn default() -> Self {
        Self {
            max_sibling_cosine: 0.75,
            max_history_cosine: 0.78,
            min_phash_hamming: 8,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DedupReference {
    pub target_id: String,
    pub scope: String,
    pub text: String,
    pub embedding: Option<TextEmbedding>,
    pub phashes: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmbeddingSpace {
    LocalCharNgramV1,
    Remote {
        base_url: String,
        requested_model: String,
        model: String,
    },
}

#[derive(Debug, Clone)]
pub struct TextEmbedding {
    pub space: EmbeddingSpace,
    pub vector: Vec<f32>,
}

pub fn default_prohibited_rules() -> Vec<ProhibitedRule> {
    vec![
        ProhibitedRule {
            id: "rule-absolute-claims".to_string(),
            pattern: r"(?i)(最有效|绝对第一|100%有效|包治百病|国家级|全网最低)".to_string(),
            is_regex: true,
            category: "advertising_law".to_string(),
            description: "Absolute or exaggerated advertising claims restricted on Xiaohongshu"
                .to_string(),
            enabled: true,
        },
        ProhibitedRule {
            id: "rule-offplatform-funnel".to_string(),
            pattern: r"(?i)(加微信|加V|vx[:：]?\s*[a-z0-9_-]+|私信领资料|扫码进群)".to_string(),
            is_regex: true,
            category: "off_platform_traffic".to_string(),
            description: "Off-platform contact solicitation restricted on Xiaohongshu".to_string(),
            enabled: true,
        },
        ProhibitedRule {
            id: "rule-guaranteed-profit".to_string(),
            pattern: "稳赚不赔".to_string(),
            is_regex: false,
            category: "financial_compliance".to_string(),
            description: "Guaranteed financial return claim".to_string(),
            enabled: true,
        },
    ]
}

pub fn evaluate_compliance_gate(
    variant: &AccountVariantPayload,
    ai_disclosure_enabled: bool,
    rendered_files: &[RenderedCardFile],
    rules: &[ProhibitedRule],
) -> ComplianceGateReport {
    let mut violations = Vec::new();

    if !ai_disclosure_enabled {
        violations.push(ComplianceViolation {
            rule: "mandatory_ai_disclosure".to_string(),
            field: "ai_disclosure_enabled".to_string(),
            matched: Some("false".to_string()),
            message: "AI-generated content disclosure must be enabled by default (ADR-0002)"
                .to_string(),
        });
    }

    let title_chars = variant.title.chars().count();
    if title_chars == 0 || title_chars > XHS_MAX_TITLE_CHARS {
        violations.push(ComplianceViolation {
            rule: "xhs_title_length".to_string(),
            field: "title".to_string(),
            matched: Some(format!("{title_chars} chars")),
            message: format!(
                "Xiaohongshu title must be 1..={XHS_MAX_TITLE_CHARS} characters, got {title_chars}"
            ),
        });
    }

    let body_chars = variant.body.chars().count();
    if body_chars == 0 || body_chars > XHS_MAX_BODY_CHARS {
        violations.push(ComplianceViolation {
            rule: "xhs_body_length".to_string(),
            field: "body".to_string(),
            matched: Some(format!("{body_chars} chars")),
            message: format!(
                "Xiaohongshu body must be 1..={XHS_MAX_BODY_CHARS} characters, got {body_chars}"
            ),
        });
    }

    let tag_count = variant.hashtags.len();
    if !(XHS_MIN_HASHTAGS..=XHS_MAX_HASHTAGS).contains(&tag_count) {
        violations.push(ComplianceViolation {
            rule: "xhs_hashtag_count".to_string(),
            field: "hashtags".to_string(),
            matched: Some(format!("{tag_count} hashtags")),
            message: format!(
                "Xiaohongshu requires {XHS_MIN_HASHTAGS}..={XHS_MAX_HASHTAGS} hashtags, got {tag_count}"
            ),
        });
    }

    let card_count = variant.cards.len();
    if !(XHS_MIN_CARDS..=XHS_MAX_CARDS).contains(&card_count) {
        violations.push(ComplianceViolation {
            rule: "xhs_card_count".to_string(),
            field: "cards".to_string(),
            matched: Some(format!("{card_count} cards")),
            message: format!(
                "Xiaohongshu rendition requires {XHS_MIN_CARDS}..={XHS_MAX_CARDS} cards, got {card_count}"
            ),
        });
    }

    if let Some(first) = variant.cards.first() {
        if first.kind != CardKind::Cover {
            violations.push(ComplianceViolation {
                rule: "xhs_cover_card".to_string(),
                field: "cards[0].kind".to_string(),
                matched: Some("body".to_string()),
                message: "First card in a Xiaohongshu carousel must be a cover card".to_string(),
            });
        }
    }

    if !rendered_files.is_empty() {
        if rendered_files.len() != variant.cards.len() {
            violations.push(ComplianceViolation {
                rule: "rendition_file_count".to_string(),
                field: "rendered_files".to_string(),
                matched: Some(format!(
                    "{} files vs {} cards",
                    rendered_files.len(),
                    variant.cards.len()
                )),
                message: "Rendered file count does not match variant card count".to_string(),
            });
        }
        for file in rendered_files {
            if file.width != XHS_CARD_WIDTH || file.height != XHS_CARD_HEIGHT {
                violations.push(ComplianceViolation {
                    rule: "xhs_dimensions".to_string(),
                    field: format!("rendered_files[{}]", file.index),
                    matched: Some(format!("{}x{}", file.width, file.height)),
                    message: format!(
                        "Card {} must be {}x{} (3:4), got {}x{}",
                        file.index, XHS_CARD_WIDTH, XHS_CARD_HEIGHT, file.width, file.height
                    ),
                });
            }
            if file.bytes > XHS_MAX_IMAGE_BYTES {
                violations.push(ComplianceViolation {
                    rule: "xhs_file_size".to_string(),
                    field: format!("rendered_files[{}]", file.index),
                    matched: Some(format!("{} bytes", file.bytes)),
                    message: format!(
                        "Card {} exceeds max size {} bytes",
                        file.index, XHS_MAX_IMAGE_BYTES
                    ),
                });
            }
            if !file.safe_zone_ok {
                violations.push(ComplianceViolation {
                    rule: "xhs_safe_zone".to_string(),
                    field: format!("rendered_files[{}]", file.index),
                    matched: Some("safe_zone_violation".to_string()),
                    message: format!(
                        "Card {} violates Xiaohongshu 3:4 UI safe-zone margins",
                        file.index
                    ),
                });
            }
            if file.overflow_detected {
                violations.push(ComplianceViolation {
                    rule: "xhs_text_overflow".to_string(),
                    field: format!("rendered_files[{}]", file.index),
                    matched: Some("overflow".to_string()),
                    message: format!("Card {} has detected text overflow", file.index),
                });
            }
        }
    }

    let mut text_fields: Vec<(String, String)> = vec![
        ("title".to_string(), variant.title.clone()),
        ("body".to_string(), variant.body.clone()),
        ("hashtags".to_string(), variant.hashtags.join(" ")),
    ];
    for (idx, card) in variant.cards.iter().enumerate() {
        text_fields.push((format!("cards[{idx}].heading"), card.heading.clone()));
        text_fields.push((format!("cards[{idx}].bullets"), card.bullets.join(" ")));
        text_fields.push((format!("cards[{idx}].body"), card.body.clone()));
        text_fields.push((format!("cards[{idx}].footer"), card.footer.clone()));
    }

    for rule in rules.iter().filter(|r| r.enabled && !r.pattern.is_empty()) {
        if rule.is_regex {
            if let Ok(re) = Regex::new(&rule.pattern) {
                for (field, text) in &text_fields {
                    if let Some(m) = re.find(text) {
                        violations.push(ComplianceViolation {
                            rule: rule.id.clone(),
                            field: field.clone(),
                            matched: Some(m.as_str().to_string()),
                            message: format!(
                                "Matched prohibited regex rule '{}' in {}: '{}'",
                                rule.id,
                                field,
                                m.as_str()
                            ),
                        });
                    }
                }
            }
        } else {
            let needle_lower = rule.pattern.to_lowercase();
            for (field, text) in &text_fields {
                if text.to_lowercase().contains(&needle_lower) {
                    violations.push(ComplianceViolation {
                        rule: rule.id.clone(),
                        field: field.clone(),
                        matched: Some(rule.pattern.clone()),
                        message: format!(
                            "Matched prohibited term '{}' in {}",
                            rule.pattern, field
                        ),
                    });
                }
            }
        }
    }

    ComplianceGateReport {
        passed: violations.is_empty(),
        ai_disclosure_enabled,
        violations,
    }
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0.0_f64;
    let mut norm_a = 0.0_f64;
    let mut norm_b = 0.0_f64;
    for (x, y) in a.iter().zip(b.iter()) {
        let xf = *x as f64;
        let yf = *y as f64;
        dot += xf * yf;
        norm_a += xf * xf;
        norm_b += yf * yf;
    }
    let denom = norm_a.sqrt() * norm_b.sqrt();
    if denom == 0.0 {
        0.0
    } else {
        (dot / denom).clamp(-1.0, 1.0) as f32
    }
}

pub fn hamming_distance(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

/// Computes a 64-bit 2D DCT perceptual hash (pHash) for a PNG/JPEG file.
/// Uses a 32x32 grayscale downsample and extracts 64 low-frequency AC DCT
/// coefficients compared against their median so the hash is robust to mild
/// brightness/compression shifts while discriminating layout and typography.
pub fn compute_phash_64(image_path: &Path) -> Result<u64, CoreError> {
    let img = image::open(image_path).map_err(|e| {
        CoreError::Io(format!(
            "failed to open image for pHash '{}': {e}",
            image_path.display()
        ))
    })?;
    let gray = img.to_luma8();
    let resized = image::imageops::resize(&gray, 32, 32, FilterType::Triangle);

    let mut pixels = [[0.0_f64; 32]; 32];
    for (y, row) in pixels.iter_mut().enumerate() {
        for (x, cell) in row.iter_mut().enumerate() {
            *cell = resized.get_pixel(x as u32, y as u32)[0] as f64;
        }
    }

    // Separable 2D Type-II DCT for top-left 9x8 coefficients (we pick 64 AC terms).
    let mut cos_table = [[0.0_f64; 32]; 9];
    for (k, row) in cos_table.iter_mut().enumerate() {
        for (n, cell) in row.iter_mut().enumerate() {
            *cell = ((2 * n + 1) as f64 * k as f64 * PI / 64.0).cos();
        }
    }

    let mut row_dct = [[0.0_f64; 9]; 32];
    for (y, dst_row) in row_dct.iter_mut().enumerate() {
        for (u, dst) in dst_row.iter_mut().enumerate() {
            let sum: f64 = pixels[y]
                .iter()
                .zip(cos_table[u].iter())
                .map(|(p, c)| p * c)
                .sum();
            let scale = if u == 0 {
                (1.0_f64 / 32.0).sqrt()
            } else {
                (2.0_f64 / 32.0).sqrt()
            };
            *dst = sum * scale;
        }
    }

    let mut coeffs = Vec::with_capacity(64);
    for (v, cos_v) in cos_table.iter().enumerate().take(8) {
        for u in 0..9 {
            if u == 0 && v == 0 {
                continue; // skip DC term
            }
            if u == 8 && v > 0 {
                continue; // keep exactly 64 AC terms: (0..8 x 0..8 without 0,0) + (8,0)
            }
            let sum: f64 = row_dct
                .iter()
                .zip(cos_v.iter())
                .map(|(row, c)| row[u] * c)
                .sum();
            let scale = if v == 0 {
                (1.0_f64 / 32.0).sqrt()
            } else {
                (2.0_f64 / 32.0).sqrt()
            };
            coeffs.push(sum * scale);
        }
    }

    let mut sorted = coeffs.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let median = (sorted[31] + sorted[32]) / 2.0;

    let mut hash = 0_u64;
    for (idx, val) in coeffs.iter().enumerate() {
        if *val > median {
            hash |= 1_u64 << idx;
        }
    }
    Ok(hash)
}

/// Deterministic character n-gram hash embedding used strictly for offline
/// calibration (Spike 4) or explicitly configured local fallback.
pub fn local_char_ngram_embedding(text: &str, dim: usize) -> Vec<f32> {
    let mut vec = vec![0.0_f32; dim];
    let chars: Vec<char> = text
        .chars()
        .filter(|c| !c.is_whitespace() && !c.is_ascii_punctuation())
        .collect();
    if chars.is_empty() {
        return vec;
    }

    for n in [1_usize, 2, 3] {
        if chars.len() < n {
            continue;
        }
        let weight = match n {
            1 => 1.0_f32,
            2 => 1.0_f32,
            _ => 0.5_f32,
        };
        for window in chars.windows(n) {
            let mut h: u64 = 14695981039346656037;
            for ch in window {
                h ^= *ch as u64;
                h = h.wrapping_mul(1099511628211);
            }
            let bucket = (h as usize) % dim;
            vec[bucket] += weight;
        }
    }

    let norm: f32 = vec.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 0.0 {
        for v in &mut vec {
            *v /= norm;
        }
    }
    vec
}

pub fn evaluate_deduplication_gate(
    candidate_text: &str,
    candidate_embedding: &TextEmbedding,
    candidate_phashes: &[u64],
    references: &[DedupReference],
    thresholds: DeduplicationThresholds,
    retry_count: u32,
    retries_exhausted: bool,
) -> DeduplicationGateReport {
    let mut max_sibling_similarity = 0.0_f32;
    let mut max_history_similarity = 0.0_f32;
    let mut global_min_phash: Option<u32> = None;
    let mut matches = Vec::new();
    let mut failure_reasons = Vec::new();
    let mut local_candidate = None;

    for reference in references {
        let text_similarity = reference
            .embedding
            .as_ref()
            .filter(|embedding| embedding.space == candidate_embedding.space)
            .and_then(|embedding| comparable_cosine(&candidate_embedding.vector, &embedding.vector))
            .or_else(|| {
                let local_candidate = local_candidate.get_or_insert_with(|| {
                    local_char_ngram_embedding(candidate_text, LOCAL_EMBEDDING_DIM)
                });
                let local_reference =
                    local_char_ngram_embedding(&reference.text, LOCAL_EMBEDDING_DIM);
                comparable_cosine(local_candidate, &local_reference)
            });
        if text_similarity.is_none() {
            failure_reasons.push(format!(
                "{} '{}' could not be compared using the available text",
                reference.scope, reference.target_id,
            ));
        }
        let text_sim = text_similarity.unwrap_or_default();

        let mut pair_min_phash: Option<u32> = None;
        for &c_hash in candidate_phashes {
            for &r_hash in &reference.phashes {
                let d = hamming_distance(c_hash, r_hash);
                pair_min_phash = Some(match pair_min_phash {
                    Some(prev) => prev.min(d),
                    None => d,
                });
            }
        }

        if let Some(d) = pair_min_phash {
            global_min_phash = Some(match global_min_phash {
                Some(prev) => prev.min(d),
                None => d,
            });
        }

        let text_threshold = if reference.scope == "sibling" {
            if text_sim > max_sibling_similarity {
                max_sibling_similarity = text_sim;
            }
            thresholds.max_sibling_cosine
        } else {
            if text_sim > max_history_similarity {
                max_history_similarity = text_sim;
            }
            thresholds.max_history_cosine
        };

        let text_collision = text_similarity.is_some_and(|similarity| similarity >= text_threshold);
        let phash_collision = pair_min_phash.is_some_and(|d| d <= thresholds.min_phash_hamming);

        if text_collision || phash_collision {
            matches.push(DeduplicationMatch {
                target_id: reference.target_id.clone(),
                scope: reference.scope.clone(),
                text_similarity: text_sim,
                min_phash_distance: pair_min_phash,
            });

            if text_collision {
                failure_reasons.push(format!(
                    "{} '{}' text cosine similarity {:.3} >= {:.2}",
                    reference.scope, reference.target_id, text_sim, text_threshold
                ));
            }
            if phash_collision {
                failure_reasons.push(format!(
                    "{} '{}' image pHash distance {} <= {}",
                    reference.scope,
                    reference.target_id,
                    pair_min_phash.unwrap_or(0),
                    thresholds.min_phash_hamming
                ));
            }
        }
    }

    let passed = failure_reasons.is_empty();
    let reason = if passed {
        None
    } else {
        Some(failure_reasons.join("; "))
    };

    DeduplicationGateReport {
        passed,
        max_sibling_similarity,
        max_history_similarity,
        min_phash_distance: global_min_phash,
        retry_count,
        retries_exhausted,
        matches,
        reason,
    }
}

fn comparable_cosine(left: &[f32], right: &[f32]) -> Option<f32> {
    if left.len() != right.len() || !usable_embedding_vector(left) || !usable_embedding_vector(right) {
        return None;
    }
    Some(cosine_similarity(left, right))
}

fn usable_embedding_vector(vector: &[f32]) -> bool {
    vector.iter().all(|value| value.is_finite()) && vector.iter().any(|&value| value != 0.0)
}

pub fn variant_text_for_embedding(
    title: &str,
    body: &str,
    hashtags: &[String],
    cards: &[CardSpec],
) -> String {
    let mut parts = vec![
        title.to_string(),
        body.to_string(),
        hashtags.join(" "),
    ];
    for card in cards {
        parts.push(card.heading.clone());
        parts.push(card.bullets.join(" "));
        parts.push(card.body.clone());
    }
    parts.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedup_compares_text_in_a_shared_space_and_checks_images_independently() {
        let embedding = TextEmbedding {
            space: EmbeddingSpace::Remote {
                base_url: "http://127.0.0.1:1/v1".to_string(),
                requested_model: "default-embedding".to_string(),
                model: "v2".to_string(),
            },
            vector: vec![1.0, 0.0],
        };
        let EmbeddingSpace::Remote {
            base_url,
            requested_model,
            ..
        } = &embedding.space
        else {
            unreachable!();
        };
        let mut reference = DedupReference {
            target_id: "history-1".to_string(),
            scope: "history".to_string(),
            text: "Running routines for a mountain race".to_string(),
            embedding: Some(TextEmbedding {
                space: EmbeddingSpace::Remote {
                    base_url: base_url.clone(),
                    requested_model: requested_model.clone(),
                    model: "v1".to_string(),
                },
                vector: vec![1.0, 0.0],
            }),
            phashes: vec![u64::MAX],
        };
        let text = "柜门铰链安装方法";
        let check = |reference: &DedupReference| {
            evaluate_deduplication_gate(
                text,
                &embedding,
                &[0],
                std::slice::from_ref(reference),
                DeduplicationThresholds::default(),
                0,
                false,
            )
        };
        let different_model = check(&reference);
        assert!(different_model.passed);
        assert!(different_model.max_history_similarity < 0.78);

        reference.phashes = vec![0];
        let image_collision = check(&reference);
        assert!(!image_collision.passed);
        assert_eq!(image_collision.min_phash_distance, Some(0));

        reference.phashes.clear();
        reference.embedding = Some(embedding.clone());
        let same_model = check(&reference);
        assert!(!same_model.passed);
        assert_eq!(same_model.max_history_similarity, 1.0);

        reference.text = text.to_string();
        reference.embedding.as_mut().unwrap().vector = vec![1.0, 0.0, 0.0];
        let dimension_changed = check(&reference);
        assert!(!dimension_changed.passed);
        assert_eq!(dimension_changed.max_history_similarity, 1.0);
    }
}
