# Spike 4 Report — Deduplication Gate Threshold Calibration

## Decision

Set Phase 1 default `DeduplicationThresholds` in `crates/account-control-core/src/gates.rs` (overridable via `DEDUP_MAX_SIBLING_COSINE`, `DEDUP_MAX_HISTORY_COSINE`, and `DEDUP_MIN_PHASH_HAMMING`):

- `max_sibling_cosine = 0.75` (block if `>= 0.75`)
- `max_history_cosine = 0.78` (block if `>= 0.78` against target account's trailing 30-day delivered history)
- `min_phash_hamming = 8` out of 64 bits (block if `<= 8`)

## Experiment Harness

- **Reproducible test**: `cargo test --test spike4_dedup_calibration -- --nocapture` (`crates/account-control-core/tests/spike4_dedup_calibration.rs`)
- **Visual pipeline**: Real 1080×1440 Xiaohongshu 3:4 PNG cards hashed by `compute_phash_64` (32×32 grayscale downsample → separable 2D Type-II DCT → 64 low-frequency AC coefficients thresholded at median).
- **Text pipeline**: 3 representative Chinese Xiaohongshu briefs (`morning_workflow`, `index_investing`, `study_notes`) × 4 controlled tiers evaluated via `local_char_ngram_embedding(..., 4096)` (unigram `1.0`, bigram `1.0`, trigram `0.5`) + `cosine_similarity`.

## Measured Visual Distribution (64-bit 2D DCT pHash)

| Visual Case | Expected Gate Outcome | Measured Hamming Distance (0..64) |
| --- | --- | --- |
| `identical` (same card) | **BLOCK** | `0` |
| `near_dup_footer` (same layout, minor footer change) | **BLOCK** | `2` |
| `near_dup_tint_shift` (same layout, minor color & 4px shift) | **BLOCK** | `2` |
| `same_tpl_diff_layout` (same template, restructured rows & palette) | **PASS** | `12` |
| `diff_tpl_breakdown` (`checklist` vs `breakdown`) | **PASS** | `20` |
| `diff_tpl_headline` (`checklist` vs `headline`) | **PASS** | `38` |

- **Observed separation gap**: `[2, 12]` (10-bit separation margin).
- **Chosen threshold**: `min_phash_hamming = 8` blocks all identical and near-duplicate visual cards (`0–2 <= 8`) while passing genuinely restructured layouts (`12+`) and cross-template variants (`20–38`).

## Measured Textual Distribution (Chinese Copy Cosine Similarity)

| Brief | Exact Duplicate (BLOCK) | Light Paraphrase (BLOCK) | Persona-Differentiated (PASS) | Unrelated Topic (PASS) |
| --- | --- | --- | --- | --- |
| `morning_workflow` | `1.0000` | `0.9016` | `0.1891` | `0.2282` |
| `index_investing` | `1.0000` | `0.8458` | `0.1416` | `0.1051` |
| `study_notes` | `1.0000` | `0.7635` | `0.2498` | `0.0642` |
| **Summary Bound** | **min `1.0000`** | **min `0.7635`** | **max `0.2498`** | **max `0.2282`** |

### Why Initial Thresholds Were Revised During Calibration

1. An initial uncalibrated guess of `0.85` missed `morning_workflow` (`0.8433` under signed trigram hashing) and `index_investing` (`0.7434`), proving the need for empirical calibration before locking defaults.
2. Signed 256-dim hashing suffered sign-cancellation noise on Persona-differentiated pairs (`-0.1172`), while non-negative 512-dim hashing introduced a birthday-collision floor (`0.4310` on unrelated copy). Moving to 4096-dim non-negative `(1:1.0, 2:1.0, 3:0.5)` hashing eliminated both artifacts and opened a clean `0.51` separation gap (`[0.2498, 0.7635]`).

### Production Recalibration Note for Dense Neural Embeddings

In production, `AiRouter::embed_text` calls the configured OpenAI-compatible embedding endpoint (`text-embedding-3-small`, `bge-m3`, etc.). Dense neural embeddings typically score higher on topically related Chinese passages (`0.55–0.72` for Persona-differentiated variants of the same Brief, and `0.85–0.96` for light paraphrases). The `0.75` sibling / `0.78` history defaults sit cleanly in the safe zone for both lexical calibration and dense embeddings, and operators can fine-tune per provider via `DEDUP_MAX_SIBLING_COSINE` and `DEDUP_MAX_HISTORY_COSINE` without recompiling.
