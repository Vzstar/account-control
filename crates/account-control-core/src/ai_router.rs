use std::time::Duration;

use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::domain::{AccountVariantPayload, Brief, CanonicalAsset, Persona};
use crate::error::CoreError;

const MAX_STRUCTURED_RETRIES: usize = 2;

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
            base_url: env_or("AI_CANONICAL_BASE_URL", "https://api.openai.com/v1"),
            api_key: std::env::var("AI_CANONICAL_API_KEY").unwrap_or_default(),
            model: env_or("AI_CANONICAL_MODEL", "gpt-4o-mini"),
            temperature: 0.4,
        };
        let variant = AiRoleEndpoint {
            base_url: env_or("AI_VARIANT_BASE_URL", &canonical.base_url),
            api_key: std::env::var("AI_VARIANT_API_KEY")
                .unwrap_or_else(|_| canonical.api_key.clone()),
            model: env_or("AI_VARIANT_MODEL", &canonical.model),
            temperature: 0.7,
        };
        let embedding = AiRoleEndpoint {
            base_url: env_or("AI_EMBEDDING_BASE_URL", &canonical.base_url),
            api_key: std::env::var("AI_EMBEDDING_API_KEY")
                .unwrap_or_else(|_| canonical.api_key.clone()),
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

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| default.to_string())
}

#[derive(Debug, Clone)]
pub struct AiRouter {
    config: AiRouterConfig,
    client: Client,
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
            .timeout(config.request_timeout)
            .build()
            .map_err(|e| CoreError::AiRouter(format!("failed to build HTTP client: {e}")))?;
        Ok(Self { config, client })
    }

    pub fn has_image_generator(&self) -> bool {
        self.config.optional_image_gen.is_some()
    }

    pub async fn generate_canonical_asset(&self, brief: &Brief) -> Result<CanonicalAsset, CoreError> {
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
                .call_chat_completion(&self.config.canonical_writer, &messages)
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
                .call_chat_completion(&self.config.variant_adapter, &messages)
                .await?;
            match parse_json_payload::<AccountVariantPayload>(&raw).and_then(|mut payload| {
                payload.validate_structure()?;
                // Attach raw brief images to cover/body slots when provided and unspecified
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

    pub async fn embed_text(&self, text: &str) -> Result<Vec<f32>, CoreError> {
        let url = format!(
            "{}/embeddings",
            self.config.embedding.base_url.trim_end_matches('/')
        );
        let body = json!({
            "model": self.config.embedding.model,
            "input": text,
        });

        let mut req = self.client.post(&url).json(&body);
        if !self.config.embedding.api_key.is_empty() {
            req = req.bearer_auth(&self.config.embedding.api_key);
        }

        let resp = req
            .send()
            .await
            .map_err(|e| CoreError::AiRouter(format!("embedding HTTP request failed: {e}")))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let err_body = resp.text().await.unwrap_or_default();
            return Err(CoreError::AiRouter(format!(
                "embedding endpoint returned {status}: {err_body}"
            )));
        }

        let parsed: EmbeddingResponse = resp
            .json()
            .await
            .map_err(|e| CoreError::AiRouter(format!("invalid embedding JSON response: {e}")))?;

        parsed
            .data
            .into_iter()
            .next()
            .map(|item| item.embedding)
            .filter(|vec| !vec.is_empty())
            .ok_or_else(|| CoreError::AiRouter("embedding endpoint returned empty vector".to_string()))
    }

    async fn call_chat_completion(
        &self,
        endpoint: &AiRoleEndpoint,
        messages: &[ChatMessage],
    ) -> Result<String, CoreError> {
        let url = format!(
            "{}/chat/completions",
            endpoint.base_url.trim_end_matches('/')
        );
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
