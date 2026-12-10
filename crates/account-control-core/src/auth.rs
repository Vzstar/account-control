use aes_gcm::aead::OsRng;
use axum::extract::{Request, State};
use axum::http::{header, Method};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::RngCore;

use crate::error::CoreError;
use crate::store::Store;

#[derive(Debug, Clone)]
pub enum AuthConfig {
    Disabled,
    EphemeralTokens {
        session_token: String,
        media_token: String,
    },
}

impl AuthConfig {
    pub fn generate_ephemeral() -> Self {
        let mut session_bytes = [0u8; 32];
        let mut media_bytes = [0u8; 32];
        OsRng.fill_bytes(&mut session_bytes);
        OsRng.fill_bytes(&mut media_bytes);
        Self::EphemeralTokens {
            session_token: URL_SAFE_NO_PAD.encode(session_bytes),
            media_token: URL_SAFE_NO_PAD.encode(media_bytes),
        }
    }

    pub fn session_token(&self) -> Option<&str> {
        match self {
            Self::Disabled => None,
            Self::EphemeralTokens { session_token, .. } => Some(session_token.as_str()),
        }
    }

    pub fn media_token(&self) -> Option<&str> {
        match self {
            Self::Disabled => None,
            Self::EphemeralTokens { media_token, .. } => Some(media_token.as_str()),
        }
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn extract_query_param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(v);
            }
        }
    }
    None
}

pub async fn auth_middleware(
    State(auth): State<AuthConfig>,
    req: Request,
    next: Next,
) -> Response {
    if req.method() == Method::OPTIONS {
        return next.run(req).await;
    }

    let AuthConfig::EphemeralTokens {
        session_token,
        media_token,
    } = auth
    else {
        return next.run(req).await;
    };

    if let Some(auth_header) = req.headers().get(header::AUTHORIZATION) {
        let valid_session = auth_header
            .to_str()
            .ok()
            .and_then(|raw| raw.strip_prefix("Bearer "))
            .is_some_and(|tok| constant_time_eq(tok.as_bytes(), session_token.as_bytes()));
        if valid_session {
            return next.run(req).await;
        }
        return CoreError::Unauthorized("invalid Authorization Bearer token".to_string())
            .into_response();
    }

    let path = req.uri().path();
    if req.method() == Method::GET && path.starts_with("/api/v1/media/") {
        let valid_media = req
            .uri()
            .query()
            .and_then(|q| extract_query_param(q, "token"))
            .is_some_and(|tok| constant_time_eq(tok.as_bytes(), media_token.as_bytes()));
        if valid_media {
            return next.run(req).await;
        }
    }

    CoreError::Unauthorized("missing or invalid authentication token".to_string()).into_response()
}

pub async fn recovery_gate_middleware(
    State(store): State<Store>,
    req: Request,
    next: Next,
) -> Response {
    if req.method() == Method::OPTIONS || !store.is_recovery_required() {
        return next.run(req).await;
    }

    let method = req.method();
    let path = req.uri().path();
    let allowed = (*method == Method::GET && path == "/api/v1/health")
        || (*method == Method::GET && path == "/api/v1/system/recovery-status")
        || (*method == Method::POST && path == "/api/v1/system/recovery/reset-credentials");

    if allowed {
        return next.run(req).await;
    }

    let reason = store
        .recovery_reason()
        .unwrap_or_else(|| "主密钥不匹配，请先执行加密凭据重置".to_string());
    CoreError::RecoveryRequired(reason).into_response()
}
