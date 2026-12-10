use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("configuration error: {0}")]
    Config(String),

    #[error("vault error: {0}")]
    Vault(String),

    #[error("not found: {0}")]
    NotFound(String),

    #[error("conflict: {0}")]
    Conflict(String),

    #[error("validation error: {0}")]
    Validation(String),

    #[error("invalid state transition: {0}")]
    InvalidTransition(String),

    #[error("database error: {0}")]
    Database(String),

    #[error("ai router error: {0}")]
    AiRouter(String),

    #[error("runner error: {0}")]
    Runner(String),

    #[error("unauthorized: {0}")]
    Unauthorized(String),

    #[error("credential reset required: {0}")]
    RecoveryRequired(String),

    #[error("io error: {0}")]
    Io(String),
}

#[derive(Debug, Serialize)]
pub struct ApiErrorBody {
    pub code: String,
    pub message: String,
}

impl CoreError {
    pub fn status_and_code(&self) -> (StatusCode, &'static str) {
        match self {
            CoreError::Config(_) => (StatusCode::INTERNAL_SERVER_ERROR, "config_error"),
            CoreError::Vault(_) => (StatusCode::INTERNAL_SERVER_ERROR, "vault_error"),
            CoreError::NotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
            CoreError::Conflict(_) => (StatusCode::CONFLICT, "conflict"),
            CoreError::Validation(_) => (StatusCode::UNPROCESSABLE_ENTITY, "validation_error"),
            CoreError::InvalidTransition(_) => (StatusCode::CONFLICT, "invalid_transition"),
            CoreError::Database(_) => (StatusCode::INTERNAL_SERVER_ERROR, "database_error"),
            CoreError::AiRouter(_) => (StatusCode::BAD_GATEWAY, "ai_router_error"),
            CoreError::Runner(_) => (StatusCode::BAD_GATEWAY, "runner_error"),
            CoreError::Unauthorized(_) => (StatusCode::UNAUTHORIZED, "unauthorized"),
            CoreError::RecoveryRequired(_) => (StatusCode::LOCKED, "credential_reset_required"),
            CoreError::Io(_) => (StatusCode::INTERNAL_SERVER_ERROR, "io_error"),
        }
    }
}

impl IntoResponse for CoreError {
    fn into_response(self) -> Response {
        let (status, code) = self.status_and_code();
        let message = self.to_string();
        if status.is_server_error() {
            tracing::error!(
                status = status.as_u16(),
                code,
                error = %message,
                "API request failed"
            );
        } else {
            tracing::warn!(
                status = status.as_u16(),
                code,
                error = %message,
                "API request rejected"
            );
        }
        let body = ApiErrorBody {
            code: code.to_string(),
            message,
        };
        (status, Json(body)).into_response()
    }
}

impl From<rusqlite::Error> for CoreError {
    fn from(err: rusqlite::Error) -> Self {
        CoreError::Database(err.to_string())
    }
}

impl From<std::io::Error> for CoreError {
    fn from(err: std::io::Error) -> Self {
        CoreError::Io(err.to_string())
    }
}

impl From<serde_json::Error> for CoreError {
    fn from(err: serde_json::Error) -> Self {
        CoreError::Validation(format!("json serialization/deserialization error: {err}"))
    }
}
