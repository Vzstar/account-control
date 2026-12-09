use std::path::Path;

use axum::extract::{Path as AxumPath, State};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use tower_http::cors::CorsLayer;

use crate::domain::{
    AccountVariant, ApproveCanonicalRequest, ApproveVariantRequest, AuditEvent, Brief,
    BriefDetailResponse, CanaryProbeResult, ChannelAccount, ComplianceRulesPayload,
    CreateBriefRequest, CreateChannelAccountRequest, CreatePersonaRequest, CreateProxyRequest,
    DraftDelivery, Persona, ProxyEndpoint, ReconcileDeliveryRequest, RejectVariantRequest,
    SchedulerTickReport, UpdatePersonaRequest, UpdateVariantRequest,
};
use crate::error::CoreError;
use crate::orchestrator::Orchestrator;

pub fn build_router(orchestrator: Orchestrator) -> Router {
    let cors = CorsLayer::new()
        .allow_origin([
            HeaderValue::from_static("http://localhost:5173"),
            HeaderValue::from_static("http://127.0.0.1:5173"),
        ])
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([header::CONTENT_TYPE, header::ACCEPT, header::AUTHORIZATION]);

    Router::new()
        // Health & Settings
        .route("/api/v1/health", get(get_health))
        .route(
            "/api/v1/compliance-rules",
            get(get_compliance_rules).put(put_compliance_rules),
        )
        // Personas
        .route("/api/v1/personas", get(list_personas).post(create_persona))
        .route("/api/v1/personas/{id}", patch(update_persona))
        // Proxy Endpoints
        .route("/api/v1/proxies", get(list_proxies).post(create_proxy))
        .route("/api/v1/proxies/{id}", delete(delete_proxy))
        // Channel Accounts, Quarantine & Canary
        .route("/api/v1/accounts", get(list_accounts).post(create_account))
        .route("/api/v1/accounts/{id}/session/login", post(login_account))
        .route(
            "/api/v1/accounts/{id}/quarantine/resolve",
            post(resolve_quarantine),
        )
        .route("/api/v1/accounts/{id}/canary", post(run_canary))
        // Briefs, Variants & Human Review Gate
        .route("/api/v1/briefs", get(list_briefs).post(create_brief))
        .route("/api/v1/briefs/{id}", get(get_brief_detail))
        .route(
            "/api/v1/briefs/{id}/canonical/approve",
            post(approve_canonical),
        )
        .route("/api/v1/review-queue", get(list_review_queue))
        .route("/api/v1/variants/{id}", patch(update_variant))
        .route("/api/v1/variants/{id}/approve", post(approve_variant))
        .route("/api/v1/variants/{id}/reject", post(reject_variant))
        // Draft Deliveries, Reconciliation & Audit
        .route("/api/v1/deliveries", get(list_deliveries))
        .route("/api/v1/deliveries/{id}/reconcile", post(reconcile_delivery))
        .route("/api/v1/scheduler/tick", post(scheduler_tick))
        .route("/api/v1/audit-events", get(list_audit_events))
        .route(
            "/api/v1/media/{rendition_id}/{filename}",
            get(serve_media_file),
        )
        .layer(cors)
        .with_state(orchestrator)
}

async fn get_health() -> Json<Value> {
    Json(json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

async fn get_compliance_rules(State(orch): State<Orchestrator>) -> Result<Json<Value>, CoreError> {
    let rules = orch.store.list_compliance_rules()?;
    Ok(Json(json!({ "rules": rules })))
}

async fn put_compliance_rules(
    State(orch): State<Orchestrator>,
    Json(payload): Json<ComplianceRulesPayload>,
) -> Result<Json<Value>, CoreError> {
    let rules = orch.store.replace_compliance_rules(payload.rules)?;
    Ok(Json(json!({ "rules": rules })))
}

async fn list_personas(State(orch): State<Orchestrator>) -> Result<Json<Vec<Persona>>, CoreError> {
    Ok(Json(orch.store.list_personas()?))
}

async fn create_persona(
    State(orch): State<Orchestrator>,
    Json(req): Json<CreatePersonaRequest>,
) -> Result<(StatusCode, Json<Persona>), CoreError> {
    let persona = orch.store.create_persona(req, orch.clock.now())?;
    Ok((StatusCode::CREATED, Json(persona)))
}

async fn update_persona(
    State(orch): State<Orchestrator>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<UpdatePersonaRequest>,
) -> Result<Json<Persona>, CoreError> {
    let persona = orch.store.update_persona(&id, req, orch.clock.now())?;
    Ok(Json(persona))
}

async fn list_proxies(
    State(orch): State<Orchestrator>,
) -> Result<Json<Vec<ProxyEndpoint>>, CoreError> {
    Ok(Json(orch.store.list_proxies()?))
}

async fn create_proxy(
    State(orch): State<Orchestrator>,
    Json(req): Json<CreateProxyRequest>,
) -> Result<(StatusCode, Json<ProxyEndpoint>), CoreError> {
    let proxy = orch.store.create_proxy(req, orch.clock.now())?;
    Ok((StatusCode::CREATED, Json(proxy)))
}

async fn delete_proxy(
    State(orch): State<Orchestrator>,
    AxumPath(id): AxumPath<String>,
) -> Result<StatusCode, CoreError> {
    orch.store.delete_proxy(&id)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_accounts(
    State(orch): State<Orchestrator>,
) -> Result<Json<Vec<ChannelAccount>>, CoreError> {
    Ok(Json(orch.store.list_accounts()?))
}

async fn create_account(
    State(orch): State<Orchestrator>,
    Json(req): Json<CreateChannelAccountRequest>,
) -> Result<(StatusCode, Json<ChannelAccount>), CoreError> {
    let account = orch.store.create_account(req, orch.clock.now())?;
    Ok((StatusCode::CREATED, Json(account)))
}

async fn login_account(
    State(orch): State<Orchestrator>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<ChannelAccount>, CoreError> {
    let account = orch.login_account(&id).await?;
    Ok(Json(account))
}

async fn resolve_quarantine(
    State(orch): State<Orchestrator>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<ChannelAccount>, CoreError> {
    let account = orch.resolve_quarantine(&id).await?;
    Ok(Json(account))
}

async fn run_canary(
    State(orch): State<Orchestrator>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<CanaryProbeResult>, CoreError> {
    let res = orch.run_canary_probe(&id).await?;
    Ok(Json(res))
}

async fn list_briefs(State(orch): State<Orchestrator>) -> Result<Json<Vec<Brief>>, CoreError> {
    Ok(Json(orch.store.list_briefs()?))
}

async fn create_brief(
    State(orch): State<Orchestrator>,
    Json(req): Json<CreateBriefRequest>,
) -> Result<(StatusCode, Json<Brief>), CoreError> {
    let brief = orch.submit_brief(req).await?;
    Ok((StatusCode::CREATED, Json(brief)))
}

async fn get_brief_detail(
    State(orch): State<Orchestrator>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<BriefDetailResponse>, CoreError> {
    Ok(Json(orch.get_brief_detail(&id)?))
}

async fn approve_canonical(
    State(orch): State<Orchestrator>,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<ApproveCanonicalRequest>>,
) -> Result<Json<BriefDetailResponse>, CoreError> {
    let req = body.map(|b| b.0).unwrap_or_default();
    Ok(Json(orch.approve_canonical(&id, req).await?))
}

async fn list_review_queue(
    State(orch): State<Orchestrator>,
) -> Result<Json<Vec<AccountVariant>>, CoreError> {
    Ok(Json(orch.store.list_review_queue()?))
}

async fn update_variant(
    State(orch): State<Orchestrator>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<UpdateVariantRequest>,
) -> Result<Json<AccountVariant>, CoreError> {
    Ok(Json(orch.update_variant_inline(&id, req).await?))
}

async fn approve_variant(
    State(orch): State<Orchestrator>,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<ApproveVariantRequest>>,
) -> Result<Json<DraftDelivery>, CoreError> {
    let req = body.map(|b| b.0).unwrap_or_default();
    Ok(Json(orch.approve_variant(&id, req)?))
}

async fn reject_variant(
    State(orch): State<Orchestrator>,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<RejectVariantRequest>>,
) -> Result<Json<AccountVariant>, CoreError> {
    let req = body.map(|b| b.0).unwrap_or_default();
    Ok(Json(orch.reject_variant(&id, req)?))
}

async fn list_deliveries(
    State(orch): State<Orchestrator>,
) -> Result<Json<Vec<DraftDelivery>>, CoreError> {
    Ok(Json(orch.store.list_deliveries()?))
}

async fn reconcile_delivery(
    State(orch): State<Orchestrator>,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<ReconcileDeliveryRequest>>,
) -> Result<Json<DraftDelivery>, CoreError> {
    let req = body.map(|b| b.0).unwrap_or_default();
    Ok(Json(orch.manual_reconcile_delivery(&id, req).await?))
}

async fn scheduler_tick(
    State(orch): State<Orchestrator>,
) -> Result<Json<SchedulerTickReport>, CoreError> {
    Ok(Json(orch.scheduler_tick().await?))
}

async fn list_audit_events(
    State(orch): State<Orchestrator>,
) -> Result<Json<Vec<AuditEvent>>, CoreError> {
    Ok(Json(orch.store.list_audit_events()?))
}

async fn serve_media_file(
    State(orch): State<Orchestrator>,
    AxumPath((rendition_id, filename)): AxumPath<(String, String)>,
) -> Result<impl IntoResponse, CoreError> {
    if !is_safe_path_segment(&rendition_id) || !is_safe_path_segment(&filename) {
        return Err(CoreError::Validation("invalid media path segment".to_string()));
    }

    let rendition = orch.store.get_rendition(&rendition_id)?;
    let full_path = Path::new(&rendition.output_dir).join(&filename);
    if !full_path.exists() || !full_path.is_file() {
        return Err(CoreError::NotFound(format!(
            "media file '{rendition_id}/{filename}' not found"
        )));
    }

    let bytes = tokio::fs::read(&full_path).await?;
    let content_type = match full_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("jpg") | Some("jpeg") => "image/jpeg",
        _ => "image/png",
    };

    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, content_type)],
        bytes,
    ))
}

fn is_safe_path_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && !seg.contains('/')
        && !seg.contains('\\')
        && !seg.contains('\0')
}
