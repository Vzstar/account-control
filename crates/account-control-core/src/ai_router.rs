use std::time::{Duration, Instant};

use reqwest::{redirect::Policy, Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::domain::{
    AccountVariantPayload, AiRoleSettingsInput, AiRoleSettingsView, AppSettingsView, Brief,
    CanonicalAsset, Persona, SettingsMode, TestAiConnectionRequest, TestAiConnectionResponse,
    UpdateAppSettingsRequest,
};
use crate::error::CoreError;
use crate::gates::{
    local_char_ngram_embedding, EmbeddingSpace, TextEmbedding, LOCAL_EMBEDDING_DIM,
};
use crate::store::{Store, StoredAppSettings, StoredAppSettingsSecrets};
use tracing::{error, warn};

const MAX_STRUCTURED_RETRIES: usize = 2;
const DEFAULT_OPENAI_BASE_URL: &str = "https://api.openai.com/v1";

#[derive(Debug, Clone)]
pub struct AiRoleEndpoint {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub temperature: f32,
}

#[derive(Debug, Clone)]
pub struct AiRouterConfig {
    pub canonical_writer: AiRoleEndpoint,
    pub variant_adapter: AiRoleEndpoint,
    pub embedding: AiRoleEndpoint,
    pub optional_image_gen: Option<AiRoleEndpoint>,
    pub request_timeout: Duration,
}

impl AiRouterConfig {
    pub fn from_env() -> Self {
        let canonical = AiRoleEndpoint {
            base_url: env_or("AI_CANONICAL_BASE_URL", DEFAULT_OPENAI_BASE_URL),
            api_key: std::env::var("AI_CANONICAL_API_KEY").unwrap_or_default(),
            model: env_or("AI_CANONICAL_MODEL", "gpt-4o-mini"),
            temperature: 0.4,
        };
        let variant_base = env_or("AI_VARIANT_BASE_URL", &canonical.base_url);
        let variant = AiRoleEndpoint {
            api_key: std::env::var("AI_VARIANT_API_KEY").unwrap_or_else(|_| {
                provider_api_key(
                    &variant_base,
                    &[(&canonical.base_url, Some(&canonical.api_key))],
                )
                .unwrap_or_default()
                .to_string()
            }),
            base_url: variant_base,
            model: env_or("AI_VARIANT_MODEL", &canonical.model),
            temperature: 0.7,
        };
        let embedding_base = env_or("AI_EMBEDDING_BASE_URL", &canonical.base_url);
        let embedding = AiRoleEndpoint {
            api_key: std::env::var("AI_EMBEDDING_API_KEY").unwrap_or_else(|_| {
                provider_api_key(
                    &embedding_base,
                    &[(&canonical.base_url, Some(&canonical.api_key))],
                )
                .unwrap_or_default()
                .to_string()
            }),
            base_url: embedding_base,
            model: env_or("AI_EMBEDDING_MODEL", "text-embedding-3-small"),
            temperature: 0.0,
        };
        let optional_image_gen = std::env::var("AI_IMAGE_BASE_URL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(|base_url| AiRoleEndpoint {
                base_url,
                api_key: std::env::var("AI_IMAGE_API_KEY").unwrap_or_default(),
                model: env_or("AI_IMAGE_MODEL", "gpt-image-1"),
                temperature: 0.0,
            });

        Self {
            canonical_writer: canonical,
            variant_adapter: variant,
            embedding,
            optional_image_gen,
            request_timeout: Duration::from_secs(60),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct AiEnvOverrides {
    pub canonical_base_url: Option<String>,
    pub canonical_api_key: Option<String>,
    pub canonical_model: Option<String>,
    pub variant_base_url: Option<String>,
    pub variant_api_key: Option<String>,
    pub variant_model: Option<String>,
    pub embedding_base_url: Option<String>,
    pub embedding_api_key: Option<String>,
    pub embedding_model: Option<String>,
    pub image_base_url: Option<String>,
    pub image_api_key: Option<String>,
    pub image_model: Option<String>,
}

impl AiEnvOverrides {
    pub fn from_env() -> Self {
        Self {
            canonical_base_url: env_opt("AI_CANONICAL_BASE_URL"),
            canonical_api_key: env_opt("AI_CANONICAL_API_KEY"),
            canonical_model: env_opt("AI_CANONICAL_MODEL"),
            variant_base_url: env_opt("AI_VARIANT_BASE_URL"),
            variant_api_key: env_opt("AI_VARIANT_API_KEY"),
            variant_model: env_opt("AI_VARIANT_MODEL"),
            embedding_base_url: env_opt("AI_EMBEDDING_BASE_URL"),
            embedding_api_key: env_opt("AI_EMBEDDING_API_KEY"),
            embedding_model: env_opt("AI_EMBEDDING_MODEL"),
            image_base_url: env_opt("AI_IMAGE_BASE_URL"),
            image_api_key: env_opt("AI_IMAGE_API_KEY"),
            image_model: env_opt("AI_IMAGE_MODEL"),
        }
    }

    pub fn active_override_fields(&self) -> Vec<String> {
        let mut out = Vec::new();
        let pairs = [
            ("AI_CANONICAL_BASE_URL", &self.canonical_base_url),
            ("AI_CANONICAL_API_KEY", &self.canonical_api_key),
            ("AI_CANONICAL_MODEL", &self.canonical_model),
            ("AI_VARIANT_BASE_URL", &self.variant_base_url),
            ("AI_VARIANT_API_KEY", &self.variant_api_key),
            ("AI_VARIANT_MODEL", &self.variant_model),
            ("AI_EMBEDDING_BASE_URL", &self.embedding_base_url),
            ("AI_EMBEDDING_API_KEY", &self.embedding_api_key),
            ("AI_EMBEDDING_MODEL", &self.embedding_model),
            ("AI_IMAGE_BASE_URL", &self.image_base_url),
            ("AI_IMAGE_API_KEY", &self.image_api_key),
            ("AI_IMAGE_MODEL", &self.image_model),
        ];
        for (name, val) in pairs {
            if val.is_some() {
                out.push(name.to_string());
            }
        }
        out
    }

    pub fn is_any_active(&self) -> bool {
        !self.active_override_fields().is_empty()
    }
}

fn env_opt(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn env_or(key: &str, default: &str) -> String {
    env_opt(key).unwrap_or_else(|| default.to_string())
}

pub fn mask_api_key(key: &str) -> String {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        "****".to_string()
    } else {
        let prefix: String = chars[..3].iter().collect();
        let suffix: String = chars[chars.len() - 4..].iter().collect();
        format!("{prefix}****{suffix}")
    }
}

#[derive(Clone)]
pub struct AiRouter {
    static_config: Option<AiRouterConfig>,
    env_overrides: AiEnvOverrides,
    store: Option<Store>,
    client: Client,
    connectivity_timeout: Duration,
}

impl std::fmt::Debug for AiRouter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiRouter")
            .field("has_static_config", &self.static_config.is_some())
            .field("has_store", &self.store.is_some())
            .field("env_override_active", &self.env_overrides.is_any_active())
            .finish()
    }
}

#[derive(Debug, Serialize)]
struct ChatMessage {
    role: String,
    content: String,
}

#[derive(Debug, Deserialize)]
struct ChatCompletionResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Debug, Deserialize)]
struct ChatChoice {
    message: ChatChoiceMessage,
}

#[derive(Debug, Deserialize)]
struct ChatChoiceMessage {
    content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct EmbeddingResponse {
    data: Vec<EmbeddingItem>,
    model: Option<String>,
}

#[derive(Debug, Deserialize)]
struct EmbeddingItem {
    embedding: Vec<f32>,
}

#[derive(Debug, Clone, Copy)]
pub struct VariantGenerationInput<'a> {
    pub brief: &'a Brief,
    pub canonical: &'a CanonicalAsset,
    pub persona: &'a Persona,
    pub account_id: &'a str,
    pub account_display_name: &'a str,
    pub rewrite_feedback: Option<&'a str>,
    pub attempt_index: u32,
}

impl AiRouter {
    pub fn new(config: AiRouterConfig) -> Result<Self, CoreError> {
        let client = Client::builder()
            .redirect(Policy::none())
            .timeout(config.request_timeout)
            .build()
            .map_err(|e| CoreError::AiRouter(format!("failed to build HTTP client: {e}")))?;
        Ok(Self {
            static_config: Some(config),
            env_overrides: AiEnvOverrides::default(),
            store: None,
            client,
            connectivity_timeout: Duration::from_secs(10),
        })
    }

    pub fn with_store(env_overrides: AiEnvOverrides, store: Store) -> Result<Self, CoreError> {
        let client = Client::builder()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| CoreError::AiRouter(format!("failed to build HTTP client: {e}")))?;
        Ok(Self {
            static_config: None,
            env_overrides,
            store: Some(store),
            client,
            connectivity_timeout: Duration::from_secs(10),
        })
    }

    pub fn with_connectivity_timeout(mut self, timeout: Duration) -> Self {
        self.connectivity_timeout = timeout;
        self
    }

    pub fn env_overrides(&self) -> &AiEnvOverrides {
        &self.env_overrides
    }

    pub fn resolve_effective_config(&self, store_override: Option<&Store>) -> Result<AiRouterConfig, CoreError> {
        if let Some(ref static_cfg) = self.static_config {
            if !self.env_overrides.is_any_active() && self.store.is_none() {
                return Ok(static_cfg.clone());
            }
        }

        let effective_store = store_override.or(self.store.as_ref());
        let (stored, secrets) = match effective_store {
            Some(st) => st.load_app_settings()?,
            None => (StoredAppSettings::default(), StoredAppSettingsSecrets::default()),
        };

        let resolved = resolve_from_env_and_stored(&self.env_overrides, &stored, &secrets);
        if resolved.canonical_writer.base_url.trim().is_empty()
            || resolved.canonical_writer.api_key.trim().is_empty()
            || resolved.canonical_writer.model.trim().is_empty()
        {
            if let Some(ref static_cfg) = self.static_config {
                return Ok(static_cfg.clone());
            }
            return Err(CoreError::Config(
                "尚未配置 AI 模型参数，请前往「系统设置」填写 API Base URL、密钥与模型名称"
                    .to_string(),
            ));
        }

        Ok(resolved)
    }

    pub fn build_settings_view(&self, store: &Store) -> Result<AppSettingsView, CoreError> {
        let (stored, secrets) = store.load_app_settings()?;
        let effective = resolve_from_env_and_stored(&self.env_overrides, &stored, &secrets);

        let effective_or_static_configured = (!effective.canonical_writer.base_url.trim().is_empty()
            && !effective.canonical_writer.api_key.trim().is_empty()
            && !effective.canonical_writer.model.trim().is_empty())
            || self.static_config.as_ref().is_some_and(|c| {
                !c.canonical_writer.base_url.trim().is_empty()
                    && !c.canonical_writer.model.trim().is_empty()
            });

        let simple_has_api_key = secrets
            .simple_api_key
            .as_deref()
            .is_some_and(|k| !k.trim().is_empty());
        let simple_api_key_masked = secrets
            .simple_api_key
            .as_deref()
            .filter(|k| !k.trim().is_empty())
            .map(mask_api_key);

        let role_view = |ep: &AiRoleEndpoint| AiRoleSettingsView {
            base_url: ep.base_url.clone(),
            model: ep.model.clone(),
            has_api_key: !ep.api_key.trim().is_empty(),
            api_key_masked: if ep.api_key.trim().is_empty() {
                None
            } else {
                Some(mask_api_key(&ep.api_key))
            },
        };

        let env_override_fields = self.env_overrides.active_override_fields();
        let env_override_active = !env_override_fields.is_empty();

        Ok(AppSettingsView {
            settings_mode: stored.settings_mode,
            simple_base_url: stored.simple_base_url,
            simple_model: stored.simple_model,
            simple_embedding_model: stored.simple_embedding_model,
            simple_has_api_key,
            simple_api_key_masked,
            canonical_writer: role_view(&effective.canonical_writer),
            variant_adapter: role_view(&effective.variant_adapter),
            embedding: role_view(&effective.embedding),
            optional_image_gen: effective.optional_image_gen.as_ref().map(role_view),
            adspower_api_url: stored.adspower_api_url,
            bitbrowser_api_url: stored.bitbrowser_api_url,
            browser_executable_path: stored.browser_executable_path,
            adapter_pack_manifest_url: stored.adapter_pack_manifest_url,
            preflight_egress_probe_url: stored.preflight_egress_probe_url,
            env_override_active,
            env_override_fields,
            ai_configured: effective_or_static_configured,
        })
    }

    pub async fn test_connectivity(
        &self,
        req: TestAiConnectionRequest,
        store: &Store,
    ) -> TestAiConnectionResponse {
        let (stored, secrets) = store.load_app_settings().unwrap_or_default();
        let config = self
            .static_config
            .clone()
            .unwrap_or_else(|| resolve_from_env_and_stored(&self.env_overrides, &stored, &secrets));
        let canonical = &config.canonical_writer;

        let model = req
            .model
            .as_deref()
            .and_then(non_empty_str)
            .or_else(|| non_empty_str(&canonical.model))
            .or_else(|| non_empty_str(&stored.simple_model))
            .unwrap_or_default()
            .to_string();
        let base_url = req
            .base_url
            .as_deref()
            .and_then(non_empty_str)
            .or_else(|| non_empty_str(&canonical.base_url))
            .or_else(|| non_empty_str(&stored.simple_base_url))
            .and_then(normalized_provider_base_url);

        let Some(base_url) = base_url.filter(|_| !model.is_empty()) else {
            return TestAiConnectionResponse {
                ok: false,
                latency_ms: 0,
                model,
                message: "请填写有效的 HTTP(S) API Base URL 和模型名称后再测试连接".to_string(),
                error_code: Some("invalid_config".to_string()),
            };
        };
        let api_key = req.api_key.as_deref().and_then(non_empty_str).or_else(|| {
            provider_api_key(
                &base_url,
                &[
                    (&canonical.base_url, Some(&canonical.api_key)),
                    (&stored.simple_base_url, secrets.simple_api_key.as_deref()),
                ],
            )
        });

        let probe_client = match Client::builder()
            .redirect(Policy::none())
            .timeout(self.connectivity_timeout)
            .build()
        {
            Ok(c) => c,
            Err(e) => {
                return TestAiConnectionResponse {
                    ok: false,
                    latency_ms: 0,
                    model,
                    message: format!("创建 HTTP 客户端失败：{e}"),
                    error_code: Some("network_error".to_string()),
                };
            }
        };

        let url = format!("{base_url}/chat/completions");
        let body = json!({
            "model": model,
            "max_tokens": 8,
            "messages": [{ "role": "user", "content": "ping" }]
        });

        let mut http_req = probe_client.post(&url).json(&body);
        if let Some(api_key) = api_key {
            http_req = http_req.bearer_auth(api_key);
        }

        let started = Instant::now();
        match http_req.send().await {
            Ok(resp) => {
                let latency_ms = started.elapsed().as_millis() as u64;
                let status = resp.status();
                if status.is_success() {
                    return TestAiConnectionResponse {
                        ok: true,
                        latency_ms,
                        model,
                        message: format!("连接成功，模型响应正常（耗时 {latency_ms} ms）"),
                        error_code: None,
                    };
                }
                let err_text = resp.text().await.unwrap_or_default();
                let (code, msg) = match status.as_u16() {
                    401 | 403 => (
                        "auth_failed",
                        format!("API Key 无效或无访问权限（HTTP {}）", status.as_u16()),
                    ),
                    404 => (
                        "model_unavailable",
                        format!("模型「{model}」不可用或 Base URL 路径错误（HTTP 404）"),
                    ),
                    429 => (
                        "rate_limited",
                        "接口触发限流或账户余额不足（HTTP 429）".to_string(),
                    ),
                    _ => (
                        "http_error",
                        format!(
                            "上游接口返回异常状态 HTTP {}：{}",
                            status.as_u16(),
                            err_text.chars().take(160).collect::<String>()
                        ),
                    ),
                };
                TestAiConnectionResponse {
                    ok: false,
                    latency_ms,
                    model,
                    message: msg,
                    error_code: Some(code.to_string()),
                }
            }
            Err(err) => {
                let latency_ms = started.elapsed().as_millis() as u64;
                if err.is_timeout() {
                    TestAiConnectionResponse {
                        ok: false,
                        latency_ms,
                        model,
                        message: format!(
                            "连接超时（超过 {} 秒），请检查 Base URL 或网络代理设置",
                            self.connectivity_timeout.as_secs()
                        ),
                        error_code: Some("timeout".to_string()),
                    }
                } else {
                    TestAiConnectionResponse {
                        ok: false,
                        latency_ms,
                        model,
                        message: format!("网络请求失败：{err}"),
                        error_code: Some("network_error".to_string()),
                    }
                }
            }
        }
    }

    pub fn has_image_generator(&self) -> bool {
        self.resolve_effective_config(None)
            .ok()
            .and_then(|c| c.optional_image_gen)
            .is_some()
    }

    pub async fn generate_canonical_asset(&self, brief: &Brief) -> Result<CanonicalAsset, CoreError> {
        let cfg = self.resolve_effective_config(None)?;
        let system_prompt = "You are a structured editorial strategist for multi-account social content. \
Return ONLY valid JSON matching the CanonicalAsset schema: \
{\"core_angle\":\"10..200 chars\",\"headline\":\"4..40 chars\",\"key_points\":[\"3..8 items\"],\"body_outline\":\"string\",\"suggested_hashtags\":[\"3..10 items\"],\"target_card_count\":4..9}.";

        let user_prompt = format!(
            "Brief Title: {}\nTopic Instruction: {}\nReference Text: {}\nRaw Images Count: {}",
            brief.title,
            brief.topic_instruction,
            brief.reference_text.as_deref().unwrap_or("(none)"),
            brief.raw_image_paths.len()
        );

        let mut messages = vec![
            ChatMessage {
                role: "system".to_string(),
                content: system_prompt.to_string(),
            },
            ChatMessage {
                role: "user".to_string(),
                content: user_prompt,
            },
        ];

        let mut last_error = String::new();
        for attempt in 0..=MAX_STRUCTURED_RETRIES {
            let raw = self
                .call_chat_completion(&cfg.canonical_writer, &messages)
                .await?;
            match parse_json_payload::<CanonicalAsset>(&raw).and_then(|asset| {
                asset.validate()?;
                Ok(asset)
            }) {
                Ok(asset) => return Ok(asset),
                Err(err) => {
                    last_error = format!("attempt {} failed: {err}", attempt + 1);
                    if attempt < MAX_STRUCTURED_RETRIES {
                        messages.push(ChatMessage {
                            role: "assistant".to_string(),
                            content: raw,
                        });
                        messages.push(ChatMessage {
                            role: "user".to_string(),
                            content: format!(
                                "Your JSON failed validation ({err}). Return ONLY corrected JSON matching the CanonicalAsset schema."
                            ),
                        });
                    }
                }
            }
        }

        Err(CoreError::AiRouter(format!(
            "canonical_writer exhausted structured retries: {last_error}"
        )))
    }

    pub async fn generate_account_variant(
        &self,
        input: VariantGenerationInput<'_>,
    ) -> Result<AccountVariantPayload, CoreError> {
        let cfg = self.resolve_effective_config(None)?;
        let VariantGenerationInput {
            brief,
            canonical,
            persona,
            account_id,
            account_display_name,
            rewrite_feedback,
            attempt_index,
        } = input;
        let system_prompt = "You adapt a CanonicalAsset into a distinct Xiaohongshu AccountVariant tailored to one Persona. \
Return ONLY valid JSON matching AccountVariantPayload: \
{\"title\":\"<=20 chars\",\"body\":\"<=1000 chars\",\"hashtags\":[\"1..10 items\"],\"template_id\":\"checklist|breakdown|headline\",\"cards\":[{\"kind\":\"cover|body\",\"heading\":\"string\",\"bullets\":[\"string\"],\"body\":\"string\",\"footer\":\"string\"}]}. \
Use 4..9 cards with card[0].kind='cover'.";

        let feedback_block = rewrite_feedback
            .map(|fb| format!("\nCRITICAL REWRITE FEEDBACK (Attempt #{attempt_index}): {fb}"))
            .unwrap_or_default();

        let user_prompt = format!(
            "Account ID: {account_id}\nAccount Display Name: {account_display_name}\n\
Persona Name: {}\nTopic Positioning: {}\nTone of Voice: {}\nDefault Template: {}\n\
Brief Title: {}\nCanonical Asset JSON: {}{}",
            persona.name,
            persona.topic_positioning,
            persona.tone_of_voice,
            persona.default_template_id.as_str(),
            brief.title,
            serde_json::to_string(canonical)?,
            feedback_block
        );

        let mut messages = vec![
            ChatMessage {
                role: "system".to_string(),
                content: system_prompt.to_string(),
            },
            ChatMessage {
                role: "user".to_string(),
                content: user_prompt,
            },
        ];

        let mut last_error = String::new();
        for attempt in 0..=MAX_STRUCTURED_RETRIES {
            let raw = self
                .call_chat_completion(&cfg.variant_adapter, &messages)
                .await?;
            match parse_json_payload::<AccountVariantPayload>(&raw).and_then(|mut payload| {
                payload.validate_structure()?;
                for (idx, img_path) in brief.raw_image_paths.iter().enumerate() {
                    if let Some(card) = payload.cards.get_mut(idx) {
                        if card.image_path.is_none() {
                            card.image_path = Some(img_path.clone());
                        }
                    }
                }
                Ok(payload)
            }) {
                Ok(payload) => return Ok(payload),
                Err(err) => {
                    last_error = format!("attempt {} failed: {err}", attempt + 1);
                    if attempt < MAX_STRUCTURED_RETRIES {
                        messages.push(ChatMessage {
                            role: "assistant".to_string(),
                            content: raw,
                        });
                        messages.push(ChatMessage {
                            role: "user".to_string(),
                            content: format!(
                                "Your JSON failed validation ({err}). Return ONLY corrected JSON matching AccountVariantPayload."
                            ),
                        });
                    }
                }
            }
        }

        Err(CoreError::AiRouter(format!(
            "variant_adapter exhausted structured retries: {last_error}"
        )))
    }

    pub async fn embed_text(&self, text: &str) -> Result<TextEmbedding, CoreError> {
        let cfg = self.resolve_effective_config(None)?;
        let endpoint = cfg.embedding;
        let base_url = normalized_provider_base_url(&endpoint.base_url)
            .ok_or_else(|| CoreError::Config("AI embedding Base URL is invalid".to_string()))?;
        let url = format!("{base_url}/embeddings");
        let body = json!({
            "model": endpoint.model,
            "input": text,
        });

        let mut req = self.client.post(&url).json(&body);
        if !endpoint.api_key.is_empty() {
            req = req.bearer_auth(&endpoint.api_key);
        }

        let resp = req
            .send()
            .await
            .map_err(|e| CoreError::AiRouter(format!("embedding HTTP request failed: {e}")))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let err_body = resp.text().await.unwrap_or_default();
            let preview: String = err_body.chars().take(240).collect();
            if is_embedding_unsupported_response(status, &err_body) {
                warn!(
                    url = %url,
                    model = %endpoint.model,
                    status = status.as_u16(),
                    body_preview = %preview,
                    "remote embedding endpoint unsupported; falling back to local char n-gram embedding"
                );
                return Ok(TextEmbedding {
                    space: EmbeddingSpace::LocalCharNgramV1,
                    vector: local_char_ngram_embedding(text, LOCAL_EMBEDDING_DIM),
                });
            }
            error!(
                url = %url,
                model = %endpoint.model,
                status = status.as_u16(),
                body_preview = %preview,
                "remote embedding endpoint returned error"
            );
            return Err(CoreError::AiRouter(format!(
                "embedding endpoint returned {status}: {err_body}"
            )));
        }

        let parsed: EmbeddingResponse = resp
            .json()
            .await
            .map_err(|e| CoreError::AiRouter(format!("invalid embedding JSON response: {e}")))?;

        let vector = parsed
            .data
            .into_iter()
            .next()
            .map(|item| item.embedding)
            .filter(|vec| !vec.is_empty() && vec.iter().all(|value| value.is_finite()))
            .ok_or_else(|| {
                CoreError::AiRouter("embedding endpoint returned an unusable vector".to_string())
            })?;
        let requested_model = endpoint.model;
        let model = parsed
            .model
            .as_deref()
            .and_then(non_empty_str)
            .unwrap_or(&requested_model)
            .to_string();
        Ok(TextEmbedding {
            space: EmbeddingSpace::Remote {
                base_url,
                requested_model,
                model,
            },
            vector,
        })
    }

    async fn call_chat_completion(
        &self,
        endpoint: &AiRoleEndpoint,
        messages: &[ChatMessage],
    ) -> Result<String, CoreError> {
        let base_url = normalized_provider_base_url(&endpoint.base_url)
            .ok_or_else(|| CoreError::Config("AI chat Base URL is invalid".to_string()))?;
        let url = format!("{base_url}/chat/completions");
        let body: Value = json!({
            "model": endpoint.model,
            "temperature": endpoint.temperature,
            "response_format": { "type": "json_object" },
            "messages": messages,
        });

        let mut req = self.client.post(&url).json(&body);
        if !endpoint.api_key.is_empty() {
            req = req.bearer_auth(&endpoint.api_key);
        }

        let resp = req
            .send()
            .await
            .map_err(|e| CoreError::AiRouter(format!("chat completion request failed: {e}")))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let err_body = resp.text().await.unwrap_or_default();
            let preview: String = err_body.chars().take(240).collect();
            error!(
                url = %url,
                model = %endpoint.model,
                status = status.as_u16(),
                body_preview = %preview,
                "chat completion endpoint returned error"
            );
            return Err(CoreError::AiRouter(format!(
                "chat completion returned {status}: {err_body}"
            )));
        }

        let parsed: ChatCompletionResponse = resp
            .json()
            .await
            .map_err(|e| CoreError::AiRouter(format!("invalid chat completion response: {e}")))?;

        parsed
            .choices
            .into_iter()
            .next()
            .and_then(|c| c.message.content)
            .ok_or_else(|| CoreError::AiRouter("chat completion returned empty choice".to_string()))
    }
}

fn is_embedding_unsupported_response(status: reqwest::StatusCode, err_body: &str) -> bool {
    if matches!(status.as_u16(), 404 | 405 | 501) {
        return true;
    }
    if status.as_u16() == 400 {
        let lower = err_body.to_ascii_lowercase();
        return lower.contains("model_not_found")
            || lower.contains("not_found_error")
            || lower.contains("does not exist")
            || lower.contains("does not support")
            || lower.contains("not supported")
            || lower.contains("unsupported");
    }
    false
}

fn non_empty_str(s: &str) -> Option<&str> {
    let trimmed = s.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn normalized_provider_base_url(base_url: &str) -> Option<String> {
    let url = Url::parse(base_url.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    Some(url.as_str().trim_end_matches('/').to_string())
}

fn provider_api_key<'a>(
    base_url: &str,
    candidates: &[(&str, Option<&'a str>)],
) -> Option<&'a str> {
    let destination = normalized_provider_base_url(base_url)?;
    candidates.iter().find_map(|(source, key)| {
        let key = key.and_then(non_empty_str)?;
        (normalized_provider_base_url(source).as_deref() == Some(destination.as_str()))
            .then_some(key)
    })
}

struct StoredProviderUrls<'a> {
    simple: &'a str,
    canonical: &'a str,
    variant: &'a str,
    embedding: &'a str,
    image: &'a str,
}

impl<'a> StoredProviderUrls<'a> {
    fn new(stored: &'a StoredAppSettings) -> Self {
        let simple = stored.simple_base_url.trim();
        let canonical = non_empty_str(&stored.canonical_base_url).unwrap_or(simple);
        let shared = non_empty_str(simple).unwrap_or(canonical);
        Self {
            simple,
            canonical,
            variant: non_empty_str(&stored.variant_base_url).unwrap_or(shared),
            embedding: non_empty_str(&stored.embedding_base_url).unwrap_or(shared),
            image: stored
                .image_base_url
                .as_deref()
                .map(str::trim)
                .unwrap_or_default(),
        }
    }
}

fn update_bound_key(
    key: &mut Option<String>,
    candidate: Option<&str>,
    clear: bool,
    before: &str,
    after: &str,
) {
    if clear {
        *key = None;
    } else if let Some(candidate) = candidate.and_then(non_empty_str) {
        *key = Some(candidate.to_string());
    } else if before != after {
        let previous = normalized_provider_base_url(before);
        if previous.is_none() || previous != normalized_provider_base_url(after) {
            *key = None;
        }
    }
}

fn apply_role_settings(
    base_url: &mut String,
    model: &mut String,
    input: Option<&AiRoleSettingsInput>,
) {
    if let Some(input) = input {
        *base_url = input.base_url.trim().to_string();
        *model = input.model.trim().to_string();
    }
}

pub(crate) fn update_stored_ai_settings(
    stored: &mut StoredAppSettings,
    secrets: &mut StoredAppSettingsSecrets,
    req: &UpdateAppSettingsRequest,
) {
    let previous = stored.clone();
    stored.settings_mode = req.settings_mode;
    if let Some(url) = &req.simple_base_url {
        stored.simple_base_url = url.trim().to_string();
    }
    if let Some(model) = &req.simple_model {
        stored.simple_model = model.trim().to_string();
    }
    if let Some(model) = &req.simple_embedding_model {
        stored.simple_embedding_model = model.trim().to_string();
    }
    apply_role_settings(
        &mut stored.canonical_base_url,
        &mut stored.canonical_model,
        req.canonical_writer.as_ref(),
    );
    apply_role_settings(
        &mut stored.variant_base_url,
        &mut stored.variant_model,
        req.variant_adapter.as_ref(),
    );
    apply_role_settings(
        &mut stored.embedding_base_url,
        &mut stored.embedding_model,
        req.embedding.as_ref(),
    );
    if let Some(input) = &req.optional_image_gen {
        stored.image_base_url = non_empty_str(&input.base_url).map(str::to_string);
        stored.image_model = non_empty_str(&input.model).map(str::to_string);
    }

    let before = StoredProviderUrls::new(&previous);
    let after = StoredProviderUrls::new(stored);
    update_bound_key(
        &mut secrets.simple_api_key,
        req.simple_api_key.as_deref(),
        req.clear_simple_api_key,
        before.simple,
        after.simple,
    );
    for (key, input, before, after) in [
        (
            &mut secrets.canonical_api_key,
            req.canonical_writer.as_ref(),
            before.canonical,
            after.canonical,
        ),
        (
            &mut secrets.variant_api_key,
            req.variant_adapter.as_ref(),
            before.variant,
            after.variant,
        ),
        (
            &mut secrets.embedding_api_key,
            req.embedding.as_ref(),
            before.embedding,
            after.embedding,
        ),
        (
            &mut secrets.image_api_key,
            req.optional_image_gen.as_ref(),
            before.image,
            after.image,
        ),
    ] {
        let (candidate, clear) = input
            .map(|role| (role.api_key.as_deref(), role.clear_api_key))
            .unwrap_or_default();
        update_bound_key(key, candidate, clear, before, after);
    }
}

fn resolve_from_env_and_stored(
    env: &AiEnvOverrides,
    stored: &StoredAppSettings,
    secrets: &StoredAppSettingsSecrets,
) -> AiRouterConfig {
    let urls = StoredProviderUrls::new(stored);
    let simple_model = non_empty_str(&stored.simple_model);
    let simple_emb_model = non_empty_str(&stored.simple_embedding_model)
        .unwrap_or("text-embedding-3-small");
    let simple_key = (urls.simple, secrets.simple_api_key.as_deref());

    let is_advanced = stored.settings_mode == SettingsMode::Advanced;
    let canonical_env_url = env.canonical_base_url.as_deref();
    let canonical_env_key = (
        canonical_env_url.unwrap_or(DEFAULT_OPENAI_BASE_URL),
        env.canonical_api_key.as_deref(),
    );

    let canonical_base_url = canonical_env_url.unwrap_or(if is_advanced {
        urls.canonical
    } else {
        urls.simple
    });
    let stored_canonical_model = if is_advanced {
        non_empty_str(&stored.canonical_model).or(simple_model)
    } else {
        simple_model
    };
    let canonical_api_key = provider_api_key(
        canonical_base_url,
        &[
            canonical_env_key,
            (
                urls.canonical,
                secrets.canonical_api_key.as_deref().filter(|_| is_advanced),
            ),
            simple_key,
        ],
    );
    let canonical_model = env
        .canonical_model
        .as_deref()
        .or(stored_canonical_model)
        .unwrap_or_default();
    let canonical_key = (canonical_base_url, canonical_api_key);

    let stored_variant_model = if is_advanced {
        non_empty_str(&stored.variant_model).or(simple_model)
    } else {
        simple_model
    };
    let variant_env_url = env.variant_base_url.as_deref().or(canonical_env_url);
    let variant_base_url = variant_env_url
        .or_else(|| non_empty_str(if is_advanced { urls.variant } else { urls.simple }))
        .unwrap_or(canonical_base_url);
    let variant_api_key = provider_api_key(
        variant_base_url,
        &[
            (
                variant_env_url.unwrap_or(DEFAULT_OPENAI_BASE_URL),
                env.variant_api_key.as_deref(),
            ),
            canonical_env_key,
            (
                urls.variant,
                secrets.variant_api_key.as_deref().filter(|_| is_advanced),
            ),
            simple_key,
            canonical_key,
        ],
    );
    let variant_model = env
        .variant_model
        .as_deref()
        .or(env.canonical_model.as_deref())
        .or(stored_variant_model)
        .unwrap_or(canonical_model);
    let stored_emb_model = if is_advanced {
        non_empty_str(&stored.embedding_model).unwrap_or(simple_emb_model)
    } else {
        simple_emb_model
    };
    let embedding_env_url = env.embedding_base_url.as_deref().or(canonical_env_url);
    let embedding_base_url = embedding_env_url
        .or_else(|| non_empty_str(if is_advanced { urls.embedding } else { urls.simple }))
        .unwrap_or(canonical_base_url);
    let embedding_api_key = provider_api_key(
        embedding_base_url,
        &[
            (
                embedding_env_url.unwrap_or(DEFAULT_OPENAI_BASE_URL),
                env.embedding_api_key.as_deref(),
            ),
            canonical_env_key,
            (
                urls.embedding,
                secrets.embedding_api_key.as_deref().filter(|_| is_advanced),
            ),
            simple_key,
            canonical_key,
        ],
    );
    let embedding_model = env
        .embedding_model
        .as_deref()
        .unwrap_or(stored_emb_model);

    let image_env_url = env.image_base_url.as_deref();
    let image_base_url = image_env_url.or_else(|| non_empty_str(urls.image));
    let optional_image_gen = image_base_url.map(|base_url| AiRoleEndpoint {
        base_url: base_url.to_string(),
        api_key: provider_api_key(
            base_url,
            &[
                (
                    image_env_url.or(canonical_env_url).unwrap_or(DEFAULT_OPENAI_BASE_URL),
                    env.image_api_key.as_deref(),
                ),
                (urls.image, secrets.image_api_key.as_deref()),
                canonical_key,
            ],
        )
        .unwrap_or_default()
        .to_string(),
        model: env
            .image_model
            .as_deref()
            .or_else(|| stored.image_model.as_deref().and_then(non_empty_str))
            .unwrap_or("gpt-image-1")
            .to_string(),
        temperature: 0.0,
    });

    AiRouterConfig {
        canonical_writer: AiRoleEndpoint {
            base_url: canonical_base_url.to_string(),
            api_key: canonical_api_key.unwrap_or_default().to_string(),
            model: canonical_model.to_string(),
            temperature: 0.4,
        },
        variant_adapter: AiRoleEndpoint {
            base_url: variant_base_url.to_string(),
            api_key: variant_api_key.unwrap_or_default().to_string(),
            model: variant_model.to_string(),
            temperature: 0.7,
        },
        embedding: AiRoleEndpoint {
            base_url: embedding_base_url.to_string(),
            api_key: embedding_api_key.unwrap_or_default().to_string(),
            model: embedding_model.to_string(),
            temperature: 0.0,
        },
        optional_image_gen,
        request_timeout: Duration::from_secs(60),
    }
}

fn parse_json_payload<T: serde::de::DeserializeOwned>(raw: &str) -> Result<T, CoreError> {
    let trimmed = raw.trim();
    let stripped = if let Some(rest) = trimmed.strip_prefix("```json") {
        rest.trim().strip_suffix("```").unwrap_or(rest).trim()
    } else if let Some(rest) = trimmed.strip_prefix("```") {
        rest.trim().strip_suffix("```").unwrap_or(rest).trim()
    } else {
        trimmed
    };

    serde_json::from_str(stripped)
        .map_err(|e| CoreError::Validation(format!("malformed structured JSON: {e}")))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use axum::http::StatusCode;
    use axum::routing::post;
    use axum::{Json, Router};
    use serde_json::json;

    use super::{AiRoleEndpoint, AiRouter, AiRouterConfig};
    use crate::gates::{cosine_similarity, local_char_ngram_embedding, EmbeddingSpace};

    async fn spawn_mock_embedding_server(
        status: StatusCode,
        body: serde_json::Value,
    ) -> String {
        let app = Router::new().route(
            "/v1/embeddings",
            post(move || {
                let payload = body.clone();
                async move { (status, Json(payload)) }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock embedding server");
        let addr = listener.local_addr().expect("mock local addr");
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://{addr}/v1")
    }

    fn router_for_base(base_url: String) -> AiRouter {
        let ep = AiRoleEndpoint {
            base_url,
            api_key: "sk-test".to_string(),
            model: "text-embedding-3-small".to_string(),
            temperature: 0.0,
        };
        AiRouter::new(AiRouterConfig {
            canonical_writer: ep.clone(),
            variant_adapter: ep.clone(),
            embedding: ep,
            optional_image_gen: None,
            request_timeout: Duration::from_secs(5),
        })
        .expect("build ai router")
    }

    #[tokio::test]
    async fn embed_text_falls_back_to_local_ngram_when_endpoint_returns_404() {
        let base_url = spawn_mock_embedding_server(
            StatusCode::NOT_FOUND,
            json!({
                "error": {
                    "message": "Not Found (request_id: repro-404)",
                    "type": "not_found_error",
                    "param": null,
                    "code": "not_found_error"
                }
            }),
        )
        .await;

        let router = router_for_base(base_url);
        let text = "冬季通勤效率工作清单：地铁、电动车、公交与自驾对比";
        let embedding = router
            .embed_text(text)
            .await
            .expect("404 unsupported embedding endpoint must fall back to local n-gram vector");
        assert_eq!(embedding.space, EmbeddingSpace::LocalCharNgramV1);
        assert_eq!(embedding.vector.len(), 4096);
        let expected = local_char_ngram_embedding(text, 4096);
        assert!((cosine_similarity(&embedding.vector, &expected) - 1.0).abs() < 1e-5);
    }

    #[tokio::test]
    async fn embed_text_still_errors_on_401_unauthorized() {
        let base_url = spawn_mock_embedding_server(
            StatusCode::UNAUTHORIZED,
            json!({
                "error": {
                    "message": "Invalid API key",
                    "type": "invalid_request_error",
                    "code": "invalid_api_key"
                }
            }),
        )
        .await;

        let router = router_for_base(base_url);
        let err = router
            .embed_text("测试鉴权失败不降级")
            .await
            .expect_err("401 unauthorized must not silently fall back");
        assert!(err.to_string().contains("401"));
    }

    #[tokio::test]
    async fn embed_text_falls_back_when_provider_returns_400_model_not_found() {
        let base_url = spawn_mock_embedding_server(
            StatusCode::BAD_REQUEST,
            json!({
                "error": {
                    "message": "The model `text-embedding-3-small` does not exist",
                    "type": "invalid_request_error",
                    "code": "model_not_found"
                }
            }),
        )
        .await;

        let router = router_for_base(base_url);
        let embedding = router
            .embed_text("模型不存在时自动降级到本地向量")
            .await
            .expect("400 model_not_found must fall back to local n-gram vector");
        assert_eq!(embedding.space, EmbeddingSpace::LocalCharNgramV1);
        assert_eq!(embedding.vector.len(), 4096);
    }

    #[tokio::test]
    async fn embed_text_records_the_remote_endpoint_and_reported_model() {
        let base_url = spawn_mock_embedding_server(
            StatusCode::OK,
            json!({ "model": "embedding-v2", "data": [{ "embedding": [0.0, 1.0] }] }),
        )
        .await;
        let router = router_for_base(base_url.clone());
        let embedding = router.embed_text("早起清单").await.unwrap();
        assert_eq!(embedding.vector, vec![0.0, 1.0]);
        assert_eq!(embedding.space, EmbeddingSpace::Remote {
            base_url,
            requested_model: "text-embedding-3-small".to_string(),
            model: "embedding-v2".to_string(),
        });
    }
}
