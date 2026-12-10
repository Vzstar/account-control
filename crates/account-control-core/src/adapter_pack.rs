use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use reqwest::Client;
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::domain::{
    AdapterPack, AdapterPackChallengeSelectors, AdapterPackEndpoints, AdapterPackErrorSignatures,
    AdapterPackOptionalSelectors, AdapterPackRequiredSelectors, Platform,
    SignedAdapterPackEnvelope,
};
use crate::error::CoreError;

pub const BUNDLED_PUBLIC_KEY_ID: &str = "ac-xhs-ed25519-v1";
pub const BUNDLED_BASELINE_VERSION: &str = "1.0.0";
pub const DEFAULT_ROLLBACK_THRESHOLD: u32 = 2;

const BUNDLED_PUBLIC_KEY_HEX: &str =
    "198b2355e75227b13e1a369892606e4a94e0db2811e90ba0ba5961abbb4ef81d";
const BUNDLED_BASELINE_SIGNATURE_B64: &str =
    "mbQKCxNiDFsczVwAuBTpSFfIpACZH0Jg6462s85dpCJizO9yt3LRctVjYKxn20DUlXOJ5I950e0tfnc1cAsnBQ==";

const FORBIDDEN_SCRIPT_PATTERNS: &[&str] = &[
    "javascript:",
    "<script",
    "</script",
    "eval(",
    "new function",
    "=>",
    "function(",
    "function (",
    "settimeout(",
    "setinterval(",
];

pub fn bundled_public_key() -> VerifyingKey {
    let bytes = hex::decode(BUNDLED_PUBLIC_KEY_HEX).expect("valid bundled public key hex");
    let raw: [u8; 32] = bytes.try_into().expect("32-byte Ed25519 public key");
    VerifyingKey::from_bytes(&raw).expect("valid Ed25519 verifying key")
}

pub fn bundled_baseline_pack() -> AdapterPack {
    AdapterPack {
        platform: Platform::Xiaohongshu,
        version: BUNDLED_BASELINE_VERSION.to_string(),
        min_core_version: "0.1.0".to_string(),
        published_at: "2026-06-01T00:00:00Z".to_string(),
        endpoints: AdapterPackEndpoints {
            home_path: "/new/home".to_string(),
            login_path: "/login".to_string(),
            publish_image_path: "/publish/publish?target=image".to_string(),
            draft_box_path: "/new/note-manager?tab=draft".to_string(),
            user_info_api: "/api/galaxy/user/info".to_string(),
            media_upload_api: "/api/galaxy/creator/media/upload".to_string(),
            save_draft_api: "/api/galaxy/creator/note/draft".to_string(),
            list_drafts_api: "/api/galaxy/creator/note/drafts".to_string(),
        },
        required_selectors: AdapterPackRequiredSelectors {
            upload_input: vec![
                "input[data-testid='xhs-image-upload']".to_string(),
                "input.upload-input[type='file']".to_string(),
                "input[type='file'][accept*='image']".to_string(),
            ],
            title_input: vec![
                "input[data-testid='xhs-title-input']".to_string(),
                "input.d-text[placeholder*='标题']".to_string(),
                "input[placeholder*='填写标题']".to_string(),
            ],
            body_editor: vec![
                "[data-testid='xhs-body-editor']".to_string(),
                "#post-textarea".to_string(),
                ".ql-editor[contenteditable='true']".to_string(),
                "textarea[name='body']".to_string(),
            ],
            ai_disclosure: vec![
                "input[data-testid='xhs-ai-disclosure']".to_string(),
                "[data-testid='xhs-ai-disclosure'] input[type='checkbox']".to_string(),
                ".ai-disclosure-toggle input[type='checkbox']".to_string(),
            ],
            save_draft_button: vec![
                "button[data-testid='xhs-save-draft-btn']".to_string(),
                "button:has-text('暂存离开')".to_string(),
                "button:has-text('存草稿')".to_string(),
            ],
        },
        optional_selectors: AdapterPackOptionalSelectors {
            hashtag_input: vec!["input[data-testid='xhs-hashtag-input']".to_string()],
            idempotency_input: vec!["input[data-testid='xhs-idempotency-key']".to_string()],
            uploaded_image_item: vec![
                "[data-testid='uploaded-image-item']".to_string(),
                ".img-preview-area .img-item".to_string(),
                ".upload-success".to_string(),
            ],
            draft_saved_id: vec!["[data-testid='xhs-draft-saved-id']".to_string()],
            draft_item: vec![
                "[data-testid='xhs-draft-item']".to_string(),
                ".note-manager-list .draft-item".to_string(),
            ],
        },
        challenge_selectors: AdapterPackChallengeSelectors {
            captcha_required: vec![
                "[data-testid='xhs-captcha-challenge']".to_string(),
                ".captcha-container".to_string(),
                "#captcha".to_string(),
                ".red-captcha".to_string(),
            ],
            account_risk: vec![
                "[data-testid='xhs-account-risk']".to_string(),
                ".account-risk-banner".to_string(),
            ],
            auth_expired: vec![
                "[data-testid='xhs-login-form']".to_string(),
                ".login-box".to_string(),
                ".qrcode-login".to_string(),
            ],
        },
        error_signatures: AdapterPackErrorSignatures {
            captcha_url_markers: vec![
                "captcha".to_string(),
                "verify".to_string(),
                "slider".to_string(),
                "redcaptcha".to_string(),
            ],
            captcha_text_markers: vec![
                "安全验证".to_string(),
                "滑块验证".to_string(),
                "人机验证".to_string(),
                "请完成安全验证".to_string(),
                "captcha_required".to_string(),
                "captcha verification".to_string(),
            ],
            captcha_api_codes: vec![300011, 461],
            risk_url_markers: vec![
                "account-risk".to_string(),
                "/risk".to_string(),
                "/ban".to_string(),
                "/restrict".to_string(),
                "/appeal".to_string(),
            ],
            risk_text_markers: vec![
                "账号异常".to_string(),
                "账号已被限制".to_string(),
                "风控限制".to_string(),
                "禁止发布".to_string(),
                "account_risk".to_string(),
            ],
            risk_api_codes: vec![300012, 40310],
            auth_url_markers: vec![
                "/login".to_string(),
                "/website-login".to_string(),
                "/signin".to_string(),
            ],
            auth_text_markers: vec![
                "扫码登录".to_string(),
                "短信登录".to_string(),
                "登录已过期".to_string(),
                "请重新登录".to_string(),
                "auth_expired".to_string(),
            ],
            auth_api_codes: vec![-100, 401, 10001],
        },
    }
}

pub fn bundled_baseline_envelope() -> SignedAdapterPackEnvelope {
    SignedAdapterPackEnvelope {
        key_id: BUNDLED_PUBLIC_KEY_ID.to_string(),
        signature_base64: BUNDLED_BASELINE_SIGNATURE_B64.to_string(),
        payload: bundled_baseline_pack(),
    }
}

fn canonicalize_value(val: Value) -> Value {
    match val {
        Value::Array(items) => Value::Array(items.into_iter().map(canonicalize_value).collect()),
        Value::Object(map) => {
            let mut sorted: BTreeMap<String, Value> = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k, canonicalize_value(v));
            }
            let mut out = Map::new();
            for (k, v) in sorted {
                out.insert(k, v);
            }
            Value::Object(out)
        }
        other => other,
    }
}

pub fn canonical_adapter_pack_bytes(pack: &AdapterPack) -> Result<Vec<u8>, CoreError> {
    let val = serde_json::to_value(pack)?;
    let canonical = canonicalize_value(val);
    serde_json::to_vec(&canonical).map_err(CoreError::from)
}

pub fn sign_adapter_pack_with_key(
    pack: &AdapterPack,
    signing_key: &SigningKey,
    key_id: &str,
) -> Result<SignedAdapterPackEnvelope, CoreError> {
    let bytes = canonical_adapter_pack_bytes(pack)?;
    let sig = signing_key.sign(&bytes);
    Ok(SignedAdapterPackEnvelope {
        key_id: key_id.to_string(),
        signature_base64: STANDARD.encode(sig.to_bytes()),
        payload: pack.clone(),
    })
}

fn parse_semver(s: &str) -> Result<(u64, u64, u64), CoreError> {
    let trimmed = s.trim();
    let core_part = trimmed.split(['-', '+']).next().unwrap_or(trimmed);
    let parts: Vec<&str> = core_part.split('.').collect();
    if parts.len() != 3 {
        return Err(CoreError::Validation(format!(
            "invalid semantic version '{s}'"
        )));
    }
    let major = parts[0]
        .parse::<u64>()
        .map_err(|_| CoreError::Validation(format!("invalid semver major in '{s}'")))?;
    let minor = parts[1]
        .parse::<u64>()
        .map_err(|_| CoreError::Validation(format!("invalid semver minor in '{s}'")))?;
    let patch = parts[2]
        .parse::<u64>()
        .map_err(|_| CoreError::Validation(format!("invalid semver patch in '{s}'")))?;
    Ok((major, minor, patch))
}

fn check_no_executable_script(field_name: &str, text: &str) -> Result<(), CoreError> {
    let lower = text.to_ascii_lowercase();
    for pat in FORBIDDEN_SCRIPT_PATTERNS {
        if lower.contains(pat) {
            return Err(CoreError::Validation(format!(
                "adapter pack field '{field_name}' contains forbidden executable script pattern '{pat}'"
            )));
        }
    }
    Ok(())
}

fn validate_selector_list(
    field_name: &str,
    items: &[String],
    require_non_empty: bool,
) -> Result<(), CoreError> {
    if require_non_empty && items.is_empty() {
        return Err(CoreError::Validation(format!(
            "adapter pack required selector list '{field_name}' must not be empty"
        )));
    }
    for (idx, item) in items.iter().enumerate() {
        if item.trim().is_empty() {
            return Err(CoreError::Validation(format!(
                "adapter pack selector '{field_name}[{idx}]' must not be empty"
            )));
        }
        check_no_executable_script(&format!("{field_name}[{idx}]"), item)?;
    }
    Ok(())
}

fn validate_endpoint(field_name: &str, path: &str) -> Result<(), CoreError> {
    let trimmed = path.trim();
    if trimmed.is_empty() || !trimmed.starts_with('/') {
        return Err(CoreError::Validation(format!(
            "adapter pack endpoint '{field_name}' must be a non-empty relative path starting with '/'"
        )));
    }
    check_no_executable_script(field_name, trimmed)
}

pub fn validate_adapter_pack(pack: &AdapterPack) -> Result<(), CoreError> {
    let _pack_ver = parse_semver(&pack.version)?;
    let min_core_ver = parse_semver(&pack.min_core_version)?;
    let current_core_ver = parse_semver(env!("CARGO_PKG_VERSION"))?;
    if current_core_ver < min_core_ver {
        return Err(CoreError::Validation(format!(
            "adapter pack '{}' requires core version >= {}, current core is {}",
            pack.version,
            pack.min_core_version,
            env!("CARGO_PKG_VERSION")
        )));
    }

    if pack.published_at.trim().is_empty() {
        return Err(CoreError::Validation(
            "adapter pack published_at must not be empty".to_string(),
        ));
    }
    check_no_executable_script("version", &pack.version)?;
    check_no_executable_script("min_core_version", &pack.min_core_version)?;
    check_no_executable_script("published_at", &pack.published_at)?;

    validate_endpoint("endpoints.home_path", &pack.endpoints.home_path)?;
    validate_endpoint("endpoints.login_path", &pack.endpoints.login_path)?;
    validate_endpoint(
        "endpoints.publish_image_path",
        &pack.endpoints.publish_image_path,
    )?;
    validate_endpoint("endpoints.draft_box_path", &pack.endpoints.draft_box_path)?;
    validate_endpoint("endpoints.user_info_api", &pack.endpoints.user_info_api)?;
    validate_endpoint(
        "endpoints.media_upload_api",
        &pack.endpoints.media_upload_api,
    )?;
    validate_endpoint("endpoints.save_draft_api", &pack.endpoints.save_draft_api)?;
    validate_endpoint("endpoints.list_drafts_api", &pack.endpoints.list_drafts_api)?;

    validate_selector_list(
        "required_selectors.upload_input",
        &pack.required_selectors.upload_input,
        true,
    )?;
    validate_selector_list(
        "required_selectors.title_input",
        &pack.required_selectors.title_input,
        true,
    )?;
    validate_selector_list(
        "required_selectors.body_editor",
        &pack.required_selectors.body_editor,
        true,
    )?;
    validate_selector_list(
        "required_selectors.ai_disclosure",
        &pack.required_selectors.ai_disclosure,
        true,
    )?;
    validate_selector_list(
        "required_selectors.save_draft_button",
        &pack.required_selectors.save_draft_button,
        true,
    )?;

    validate_selector_list(
        "optional_selectors.hashtag_input",
        &pack.optional_selectors.hashtag_input,
        false,
    )?;
    validate_selector_list(
        "optional_selectors.idempotency_input",
        &pack.optional_selectors.idempotency_input,
        false,
    )?;
    validate_selector_list(
        "optional_selectors.uploaded_image_item",
        &pack.optional_selectors.uploaded_image_item,
        false,
    )?;
    validate_selector_list(
        "optional_selectors.draft_saved_id",
        &pack.optional_selectors.draft_saved_id,
        false,
    )?;
    validate_selector_list(
        "optional_selectors.draft_item",
        &pack.optional_selectors.draft_item,
        false,
    )?;

    validate_selector_list(
        "challenge_selectors.captcha_required",
        &pack.challenge_selectors.captcha_required,
        false,
    )?;
    validate_selector_list(
        "challenge_selectors.account_risk",
        &pack.challenge_selectors.account_risk,
        false,
    )?;
    validate_selector_list(
        "challenge_selectors.auth_expired",
        &pack.challenge_selectors.auth_expired,
        false,
    )?;

    for (name, list) in [
        (
            "error_signatures.captcha_url_markers",
            &pack.error_signatures.captcha_url_markers,
        ),
        (
            "error_signatures.captcha_text_markers",
            &pack.error_signatures.captcha_text_markers,
        ),
        (
            "error_signatures.risk_url_markers",
            &pack.error_signatures.risk_url_markers,
        ),
        (
            "error_signatures.risk_text_markers",
            &pack.error_signatures.risk_text_markers,
        ),
        (
            "error_signatures.auth_url_markers",
            &pack.error_signatures.auth_url_markers,
        ),
        (
            "error_signatures.auth_text_markers",
            &pack.error_signatures.auth_text_markers,
        ),
    ] {
        validate_selector_list(name, list, false)?;
    }

    Ok(())
}

#[derive(Debug, Clone)]
pub struct AdapterPackVerifier {
    keys: HashMap<String, VerifyingKey>,
}

impl Default for AdapterPackVerifier {
    fn default() -> Self {
        let mut keys = HashMap::new();
        keys.insert(BUNDLED_PUBLIC_KEY_ID.to_string(), bundled_public_key());
        Self { keys }
    }
}

impl AdapterPackVerifier {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_extra_public_key(mut self, key_id: impl Into<String>, key: VerifyingKey) -> Self {
        self.keys.insert(key_id.into(), key);
        self
    }

    pub fn verify_envelope(&self, envelope: &SignedAdapterPackEnvelope) -> Result<(), CoreError> {
        validate_adapter_pack(&envelope.payload)?;

        let key = self.keys.get(&envelope.key_id).ok_or_else(|| {
            CoreError::Validation(format!(
                "untrusted adapter pack signing key_id '{}'",
                envelope.key_id
            ))
        })?;

        let sig_bytes = STANDARD
            .decode(envelope.signature_base64.trim())
            .map_err(|e| {
                CoreError::Validation(format!("invalid base64 in adapter pack signature: {e}"))
            })?;
        let sig_arr: [u8; 64] = sig_bytes.try_into().map_err(|_| {
            CoreError::Validation("adapter pack Ed25519 signature must be 64 bytes".to_string())
        })?;
        let signature = Signature::from_bytes(&sig_arr);

        let canonical_bytes = canonical_adapter_pack_bytes(&envelope.payload)?;
        key.verify_strict(&canonical_bytes, &signature).map_err(|_| {
            CoreError::Validation(
                "adapter pack Ed25519 signature verification failed (payload tampered or invalid signature)"
                    .to_string(),
            )
        })
    }
}

#[async_trait]
pub trait AdapterPackManifestClient: Send + Sync {
    async fn fetch_latest(&self, manifest_url: &str) -> Result<SignedAdapterPackEnvelope, CoreError>;
}

#[derive(Debug, Clone)]
pub struct HttpAdapterPackManifestClient {
    client: Client,
}

impl Default for HttpAdapterPackManifestClient {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpAdapterPackManifestClient {
    pub fn new() -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .expect("adapter pack manifest HTTP client build");
        Self { client }
    }
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum ManifestPayload {
    Wrapped { latest: SignedAdapterPackEnvelope },
    Direct(SignedAdapterPackEnvelope),
}

pub async fn fetch_manifest_envelope(url: &str) -> Result<SignedAdapterPackEnvelope, CoreError> {
    let client = HttpAdapterPackManifestClient::new();
    client.fetch_latest(url).await
}

#[async_trait]
impl AdapterPackManifestClient for HttpAdapterPackManifestClient {
    async fn fetch_latest(&self, manifest_url: &str) -> Result<SignedAdapterPackEnvelope, CoreError> {
        let trimmed = manifest_url.trim();
        if trimmed.is_empty() {
            return Err(CoreError::Validation(
                "未配置适配器规则包更新地址（manifest URL）".to_string(),
            ));
        }

        let resp = self
            .client
            .get(trimmed)
            .send()
            .await
            .map_err(|e| CoreError::Io(format!("拉取适配器规则包清单失败: {e}")))?;
        if !resp.status().is_success() {
            return Err(CoreError::Io(format!(
                "适配器规则包清单返回 HTTP {}",
                resp.status()
            )));
        }

        let parsed: ManifestPayload = resp
            .json()
            .await
            .map_err(|e| CoreError::Validation(format!("适配器规则包清单 JSON 格式无效: {e}")))?;
        match parsed {
            ManifestPayload::Wrapped { latest } => Ok(latest),
            ManifestPayload::Direct(env) => Ok(env),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_baseline_passes_ed25519_verification() {
        let verifier = AdapterPackVerifier::default();
        let envelope = bundled_baseline_envelope();
        verifier
            .verify_envelope(&envelope)
            .expect("bundled baseline pack must verify cleanly with bundled Ed25519 public key");
    }
}
