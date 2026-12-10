use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use std::str::FromStr;

use crate::error::CoreError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionBackend {
    #[default]
    BuiltinBrowser,
    Adspower,
    Bitbrowser,
}

impl ExecutionBackend {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::BuiltinBrowser => "builtin_browser",
            Self::Adspower => "adspower",
            Self::Bitbrowser => "bitbrowser",
        }
    }

    pub fn is_external_antidetect(self) -> bool {
        matches!(self, Self::Adspower | Self::Bitbrowser)
    }
}

impl FromStr for ExecutionBackend {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "builtin_browser" => Ok(Self::BuiltinBrowser),
            "adspower" => Ok(Self::Adspower),
            "bitbrowser" => Ok(Self::Bitbrowser),
            other => Err(CoreError::Validation(format!(
                "unsupported execution_backend: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentPreflightStatus {
    Pass,
    Warn,
    Fail,
}

impl EnvironmentPreflightStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Warn => "warn",
            Self::Fail => "fail",
        }
    }
}

impl FromStr for EnvironmentPreflightStatus {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "pass" => Ok(Self::Pass),
            "warn" => Ok(Self::Warn),
            "fail" => Ok(Self::Fail),
            other => Err(CoreError::Validation(format!(
                "unknown environment_preflight_status: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreflightSeverity {
    Pass,
    Warn,
    Fail,
}

impl PreflightSeverity {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Warn => "warn",
            Self::Fail => "fail",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdapterPackStatus {
    BundledBaseline,
    Active,
    RolledBack,
}

impl AdapterPackStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::BundledBaseline => "bundled_baseline",
            Self::Active => "active",
            Self::RolledBack => "rolled_back",
        }
    }
}

impl FromStr for AdapterPackStatus {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "bundled_baseline" => Ok(Self::BundledBaseline),
            "active" => Ok(Self::Active),
            "rolled_back" => Ok(Self::RolledBack),
            other => Err(CoreError::Validation(format!(
                "unknown adapter_pack_status: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SettingsMode {
    #[default]
    Simple,
    Advanced,
}

impl SettingsMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Simple => "simple",
            Self::Advanced => "advanced",
        }
    }
}

impl FromStr for SettingsMode {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "simple" => Ok(Self::Simple),
            "advanced" => Ok(Self::Advanced),
            other => Err(CoreError::Validation(format!(
                "unknown settings_mode: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Xiaohongshu,
}

impl Platform {
    pub fn as_str(&self) -> &'static str {
        match self {
            Platform::Xiaohongshu => "xiaohongshu",
        }
    }
}

impl FromStr for Platform {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "xiaohongshu" => Ok(Platform::Xiaohongshu),
            other => Err(CoreError::Validation(format!("unsupported platform: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelAccountStatus {
    PendingAuth,
    Active,
    Quarantined,
    Archived,
}

impl ChannelAccountStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::PendingAuth => "pending_auth",
            Self::Active => "active",
            Self::Quarantined => "quarantined",
            Self::Archived => "archived",
        }
    }

    pub fn transition_to(self, next: Self) -> Result<Self, CoreError> {
        let valid = matches!(
            (self, next),
            (Self::PendingAuth, Self::Active)
                | (Self::PendingAuth, Self::Archived)
                | (Self::Active, Self::Quarantined)
                | (Self::Active, Self::Archived)
                | (Self::Active, Self::Active)
                | (Self::Quarantined, Self::Active)
                | (Self::Quarantined, Self::Archived)
                | (Self::Quarantined, Self::Quarantined)
        );
        if valid {
            Ok(next)
        } else {
            Err(CoreError::InvalidTransition(format!(
                "channel account cannot transition from {} to {}",
                self.as_str(),
                next.as_str()
            )))
        }
    }
}

impl FromStr for ChannelAccountStatus {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "pending_auth" => Ok(Self::PendingAuth),
            "active" => Ok(Self::Active),
            "quarantined" => Ok(Self::Quarantined),
            "archived" => Ok(Self::Archived),
            other => Err(CoreError::Validation(format!(
                "unknown channel account status: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyScheme {
    Http,
    Socks5,
}

impl ProxyScheme {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Socks5 => "socks5",
        }
    }
}

impl FromStr for ProxyScheme {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "http" => Ok(Self::Http),
            "socks5" => Ok(Self::Socks5),
            other => Err(CoreError::Validation(format!("unknown proxy scheme: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BriefStatus {
    Submitted,
    CanonicalGenerating,
    CanonicalReviewPending,
    FanningOut,
    ReadyForReview,
    Completed,
    Failed,
}

impl BriefStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Submitted => "submitted",
            Self::CanonicalGenerating => "canonical_generating",
            Self::CanonicalReviewPending => "canonical_review_pending",
            Self::FanningOut => "fanning_out",
            Self::ReadyForReview => "ready_for_review",
            Self::Completed => "completed",
            Self::Failed => "failed",
        }
    }

    pub fn transition_to(self, next: Self) -> Result<Self, CoreError> {
        let valid = matches!(
            (self, next),
            (Self::Submitted, Self::CanonicalGenerating)
                | (Self::CanonicalGenerating, Self::CanonicalReviewPending)
                | (Self::CanonicalGenerating, Self::FanningOut)
                | (Self::CanonicalGenerating, Self::Failed)
                | (Self::CanonicalReviewPending, Self::FanningOut)
                | (Self::CanonicalReviewPending, Self::Failed)
                | (Self::FanningOut, Self::ReadyForReview)
                | (Self::FanningOut, Self::Failed)
                | (Self::ReadyForReview, Self::Completed)
                | (Self::ReadyForReview, Self::ReadyForReview)
        );
        if valid {
            Ok(next)
        } else {
            Err(CoreError::InvalidTransition(format!(
                "brief cannot transition from {} to {}",
                self.as_str(),
                next.as_str()
            )))
        }
    }
}

impl FromStr for BriefStatus {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "submitted" => Ok(Self::Submitted),
            "canonical_generating" => Ok(Self::CanonicalGenerating),
            "canonical_review_pending" => Ok(Self::CanonicalReviewPending),
            "fanning_out" => Ok(Self::FanningOut),
            "ready_for_review" => Ok(Self::ReadyForReview),
            "completed" => Ok(Self::Completed),
            "failed" => Ok(Self::Failed),
            other => Err(CoreError::Validation(format!("unknown brief status: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VariantStatus {
    Generating,
    Rendering,
    Gating,
    HumanReviewPending,
    Approved,
    Rejected,
}

impl VariantStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Generating => "generating",
            Self::Rendering => "rendering",
            Self::Gating => "gating",
            Self::HumanReviewPending => "human_review_pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
        }
    }

    pub fn transition_to(self, next: Self) -> Result<Self, CoreError> {
        let valid = matches!(
            (self, next),
            (Self::Generating, Self::Rendering)
                | (Self::Rendering, Self::Gating)
                | (Self::Gating, Self::Generating)
                | (Self::Gating, Self::HumanReviewPending)
                | (Self::HumanReviewPending, Self::Rendering)
                | (Self::HumanReviewPending, Self::Approved)
                | (Self::HumanReviewPending, Self::Rejected)
                | (Self::HumanReviewPending, Self::HumanReviewPending)
        );
        if valid {
            Ok(next)
        } else {
            Err(CoreError::InvalidTransition(format!(
                "variant cannot transition from {} to {}",
                self.as_str(),
                next.as_str()
            )))
        }
    }
}

impl FromStr for VariantStatus {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "generating" => Ok(Self::Generating),
            "rendering" => Ok(Self::Rendering),
            "gating" => Ok(Self::Gating),
            "human_review_pending" => Ok(Self::HumanReviewPending),
            "approved" => Ok(Self::Approved),
            "rejected" => Ok(Self::Rejected),
            other => Err(CoreError::Validation(format!(
                "unknown variant status: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DraftDeliveryStatus {
    Scheduled,
    Leased,
    Uploading,
    Submitting,
    Ambiguous,
    Delivered,
    NeedsManualReconciliation,
    FailedPermanent,
}

impl DraftDeliveryStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Scheduled => "scheduled",
            Self::Leased => "leased",
            Self::Uploading => "uploading",
            Self::Submitting => "submitting",
            Self::Ambiguous => "ambiguous",
            Self::Delivered => "delivered",
            Self::NeedsManualReconciliation => "needs_manual_reconciliation",
            Self::FailedPermanent => "failed_permanent",
        }
    }

    pub fn transition_to(self, next: Self) -> Result<Self, CoreError> {
        let valid = matches!(
            (self, next),
            (Self::Scheduled, Self::Leased)
                | (Self::Leased, Self::Uploading)
                | (Self::Leased, Self::Scheduled)
                | (Self::Uploading, Self::Submitting)
                | (Self::Uploading, Self::Scheduled)
                | (Self::Uploading, Self::FailedPermanent)
                | (Self::Submitting, Self::Delivered)
                | (Self::Submitting, Self::Ambiguous)
                | (Self::Submitting, Self::FailedPermanent)
                | (Self::Ambiguous, Self::Delivered)
                | (Self::Ambiguous, Self::Scheduled)
                | (Self::Ambiguous, Self::NeedsManualReconciliation)
                | (Self::Ambiguous, Self::Ambiguous)
                | (Self::NeedsManualReconciliation, Self::Delivered)
                | (Self::NeedsManualReconciliation, Self::Scheduled)
                | (Self::NeedsManualReconciliation, Self::FailedPermanent)
                | (Self::NeedsManualReconciliation, Self::Ambiguous)
        );
        if valid {
            Ok(next)
        } else {
            Err(CoreError::InvalidTransition(format!(
                "draft delivery cannot transition from {} to {}",
                self.as_str(),
                next.as_str()
            )))
        }
    }
}

impl FromStr for DraftDeliveryStatus {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "scheduled" => Ok(Self::Scheduled),
            "leased" => Ok(Self::Leased),
            "uploading" => Ok(Self::Uploading),
            "submitting" => Ok(Self::Submitting),
            "ambiguous" => Ok(Self::Ambiguous),
            "delivered" => Ok(Self::Delivered),
            "needs_manual_reconciliation" => Ok(Self::NeedsManualReconciliation),
            "failed_permanent" => Ok(Self::FailedPermanent),
            other => Err(CoreError::Validation(format!(
                "unknown draft delivery status: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TemplateId {
    Checklist,
    Breakdown,
    Headline,
}

impl TemplateId {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Checklist => "checklist",
            Self::Breakdown => "breakdown",
            Self::Headline => "headline",
        }
    }
}

impl FromStr for TemplateId {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "checklist" => Ok(Self::Checklist),
            "breakdown" => Ok(Self::Breakdown),
            "headline" => Ok(Self::Headline),
            other => Err(CoreError::Validation(format!(
                "unknown template_id: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CardKind {
    Cover,
    Body,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunnerErrorCode {
    AuthExpired,
    CaptchaRequired,
    AccountRisk,
    TransientNetwork,
    SubmitAmbiguous,
    SelectorBroken,
    InvalidInput,
    BrowserUnavailable,
}

impl RunnerErrorCode {
    pub fn triggers_quarantine(self) -> bool {
        matches!(
            self,
            Self::AuthExpired | Self::CaptchaRequired | Self::AccountRisk
        )
    }
}

impl fmt::Display for RunnerErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::AuthExpired => "auth_expired",
            Self::CaptchaRequired => "captcha_required",
            Self::AccountRisk => "account_risk",
            Self::TransientNetwork => "transient_network",
            Self::SubmitAmbiguous => "submit_ambiguous",
            Self::SelectorBroken => "selector_broken",
            Self::InvalidInput => "invalid_input",
            Self::BrowserUnavailable => "browser_unavailable",
        };
        f.write_str(s)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonaStyleConfig {
    pub primary_color: String,
    pub accent_color: String,
    pub background_color: String,
    pub badge_text: String,
}

impl Default for PersonaStyleConfig {
    fn default() -> Self {
        Self {
            primary_color: "#1F2937".to_string(),
            accent_color: "#E11D48".to_string(),
            background_color: "#FFFDF9".to_string(),
            badge_text: "笔记".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Persona {
    pub id: String,
    pub name: String,
    pub topic_positioning: String,
    pub tone_of_voice: String,
    pub default_template_id: TemplateId,
    pub style_config: PersonaStyleConfig,
    pub archived: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreatePersonaRequest {
    pub name: String,
    pub topic_positioning: String,
    pub tone_of_voice: String,
    pub default_template_id: TemplateId,
    #[serde(default)]
    pub style_config: PersonaStyleConfig,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdatePersonaRequest {
    pub name: Option<String>,
    pub topic_positioning: Option<String>,
    pub tone_of_voice: Option<String>,
    pub default_template_id: Option<TemplateId>,
    pub style_config: Option<PersonaStyleConfig>,
    pub archived: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProxyCredentials {
    pub username: Option<String>,
    pub password: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProxyEndpoint {
    pub id: String,
    pub label: String,
    pub scheme: ProxyScheme,
    pub host: String,
    pub port: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    pub has_credentials: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bound_account_id: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateProxyRequest {
    pub label: String,
    pub scheme: ProxyScheme,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentPreflightCheck {
    pub id: String,
    pub label: String,
    pub severity: PreflightSeverity,
    pub passed: bool,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentPreflightReport {
    pub account_id: String,
    pub execution_backend: ExecutionBackend,
    pub status: EnvironmentPreflightStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_egress_ip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_geo_country: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_geo_timezone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_timezone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_locale: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_latency_ms: Option<u64>,
    #[serde(default)]
    pub webrtc_ips: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webdriver_detected: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub datacenter_ip: Option<bool>,
    pub checks: Vec<EnvironmentPreflightCheck>,
    pub checked_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentPreflightProbeOutput {
    pub proxy_reachable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_latency_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_egress_ip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_geo_country: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_geo_timezone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub datacenter_ip: Option<bool>,
    #[serde(default)]
    pub webrtc_ips: Vec<String>,
    #[serde(default)]
    pub webdriver_detected: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_timezone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_locale: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint_hash: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterPackEndpoints {
    pub home_path: String,
    pub login_path: String,
    pub publish_image_path: String,
    pub draft_box_path: String,
    pub user_info_api: String,
    pub media_upload_api: String,
    pub save_draft_api: String,
    pub list_drafts_api: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterPackRequiredSelectors {
    pub upload_input: Vec<String>,
    pub title_input: Vec<String>,
    pub body_editor: Vec<String>,
    pub ai_disclosure: Vec<String>,
    pub save_draft_button: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterPackOptionalSelectors {
    pub hashtag_input: Vec<String>,
    pub idempotency_input: Vec<String>,
    pub uploaded_image_item: Vec<String>,
    pub draft_saved_id: Vec<String>,
    pub draft_item: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterPackChallengeSelectors {
    pub captcha_required: Vec<String>,
    pub account_risk: Vec<String>,
    pub auth_expired: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterPackErrorSignatures {
    pub captcha_url_markers: Vec<String>,
    pub captcha_text_markers: Vec<String>,
    pub captcha_api_codes: Vec<i64>,
    pub risk_url_markers: Vec<String>,
    pub risk_text_markers: Vec<String>,
    pub risk_api_codes: Vec<i64>,
    pub auth_url_markers: Vec<String>,
    pub auth_text_markers: Vec<String>,
    pub auth_api_codes: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterPack {
    pub platform: Platform,
    pub version: String,
    pub min_core_version: String,
    pub published_at: String,
    pub endpoints: AdapterPackEndpoints,
    pub required_selectors: AdapterPackRequiredSelectors,
    pub optional_selectors: AdapterPackOptionalSelectors,
    pub challenge_selectors: AdapterPackChallengeSelectors,
    pub error_signatures: AdapterPackErrorSignatures,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedAdapterPackEnvelope {
    pub key_id: String,
    pub signature_base64: String,
    pub payload: AdapterPack,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdapterPackHistoryItem {
    pub version: String,
    pub status: AdapterPackStatus,
    pub key_id: String,
    pub signature_verified: bool,
    pub activated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdapterPackStateResponse {
    pub platform: Platform,
    pub active_version: String,
    pub status: AdapterPackStatus,
    pub bundled_baseline_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_known_good_version: Option<String>,
    pub consecutive_selector_broken: u32,
    pub rollback_threshold: u32,
    pub signature_verified: bool,
    pub updated_at: DateTime<Utc>,
    pub history: Vec<AdapterPackHistoryItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelAccount {
    pub id: String,
    pub persona_id: String,
    pub platform: Platform,
    pub display_name: String,
    pub status: ChannelAccountStatus,
    #[serde(default)]
    pub execution_backend: ExecutionBackend,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_profile_id: Option<String>,
    pub proxy_endpoint_id: Option<String>,
    pub is_dev_direct: bool,
    #[serde(skip)]
    pub binding_revision: i64,
    pub quarantine_reason: Option<String>,
    pub last_canary_at: Option<DateTime<Utc>>,
    pub last_canary_ok: Option<bool>,
    pub last_canary_details: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_preflight_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_preflight_status: Option<EnvironmentPreflightStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_preflight_report: Option<EnvironmentPreflightReport>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateChannelAccountRequest {
    pub persona_id: String,
    pub platform: Platform,
    pub display_name: String,
    #[serde(default)]
    pub execution_backend: ExecutionBackend,
    #[serde(default)]
    pub external_profile_id: Option<String>,
    pub proxy_endpoint_id: Option<String>,
    #[serde(default)]
    pub is_dev_direct: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateChannelAccountRequest {
    pub display_name: Option<String>,
    pub persona_id: Option<String>,
    pub execution_backend: Option<ExecutionBackend>,
    #[serde(
        default,
        deserialize_with = "deserialize_nullable_patch",
        skip_serializing_if = "Option::is_none"
    )]
    pub external_profile_id: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_nullable_patch",
        skip_serializing_if = "Option::is_none"
    )]
    pub proxy_endpoint_id: Option<Option<String>>,
    pub is_dev_direct: Option<bool>,
}

fn deserialize_nullable_patch<'de, D>(deserializer: D) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonicalAsset {
    pub core_angle: String,
    pub headline: String,
    pub key_points: Vec<String>,
    pub body_outline: String,
    pub suggested_hashtags: Vec<String>,
    pub target_card_count: usize,
}

impl CanonicalAsset {
    pub fn validate(&self) -> Result<(), CoreError> {
        let angle_len = self.core_angle.chars().count();
        if !(10..=200).contains(&angle_len) {
            return Err(CoreError::Validation(format!(
                "canonical_asset.core_angle length must be 10..=200 chars, got {angle_len}"
            )));
        }
        let headline_len = self.headline.chars().count();
        if !(4..=40).contains(&headline_len) {
            return Err(CoreError::Validation(format!(
                "canonical_asset.headline length must be 4..=40 chars, got {headline_len}"
            )));
        }
        if !(3..=8).contains(&self.key_points.len()) {
            return Err(CoreError::Validation(format!(
                "canonical_asset.key_points must contain 3..=8 items, got {}",
                self.key_points.len()
            )));
        }
        if self.body_outline.trim().is_empty() {
            return Err(CoreError::Validation(
                "canonical_asset.body_outline must not be empty".to_string(),
            ));
        }
        if !(3..=10).contains(&self.suggested_hashtags.len()) {
            return Err(CoreError::Validation(format!(
                "canonical_asset.suggested_hashtags must contain 3..=10 items, got {}",
                self.suggested_hashtags.len()
            )));
        }
        if !(4..=9).contains(&self.target_card_count) {
            return Err(CoreError::Validation(format!(
                "canonical_asset.target_card_count must be 4..=9, got {}",
                self.target_card_count
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardSpec {
    pub kind: CardKind,
    pub heading: String,
    #[serde(default)]
    pub bullets: Vec<String>,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub footer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountVariantPayload {
    pub title: String,
    pub body: String,
    pub hashtags: Vec<String>,
    pub template_id: TemplateId,
    pub cards: Vec<CardSpec>,
}

impl AccountVariantPayload {
    pub fn validate_structure(&self) -> Result<(), CoreError> {
        if self.title.trim().is_empty() {
            return Err(CoreError::Validation(
                "variant.title must not be empty".to_string(),
            ));
        }
        if self.body.trim().is_empty() {
            return Err(CoreError::Validation(
                "variant.body must not be empty".to_string(),
            ));
        }
        if self.cards.is_empty() {
            return Err(CoreError::Validation(
                "variant.cards must not be empty".to_string(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Brief {
    pub id: String,
    pub title: String,
    pub topic_instruction: String,
    pub reference_text: Option<String>,
    pub raw_image_paths: Vec<String>,
    pub target_account_ids: Vec<String>,
    pub require_canonical_review: bool,
    pub status: BriefStatus,
    pub canonical_asset: Option<CanonicalAsset>,
    pub error_message: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateBriefRequest {
    pub title: String,
    pub topic_instruction: String,
    pub reference_text: Option<String>,
    #[serde(default)]
    pub raw_image_paths: Vec<String>,
    pub target_account_ids: Vec<String>,
    #[serde(default)]
    pub require_canonical_review: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ApproveCanonicalRequest {
    pub canonical_asset: Option<CanonicalAsset>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProhibitedRule {
    pub id: String,
    pub pattern: String,
    pub is_regex: bool,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComplianceRulesPayload {
    pub rules: Vec<ProhibitedRuleInput>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProhibitedRuleInput {
    pub id: Option<String>,
    pub pattern: String,
    pub is_regex: bool,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComplianceViolation {
    pub rule: String,
    pub field: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComplianceGateReport {
    pub passed: bool,
    pub ai_disclosure_enabled: bool,
    pub violations: Vec<ComplianceViolation>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeduplicationMatch {
    pub target_id: String,
    pub scope: String,
    pub text_similarity: f32,
    pub min_phash_distance: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeduplicationGateReport {
    pub passed: bool,
    pub max_sibling_similarity: f32,
    pub max_history_similarity: f32,
    pub min_phash_distance: Option<u32>,
    pub retry_count: u32,
    pub retries_exhausted: bool,
    pub matches: Vec<DeduplicationMatch>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderedCardFile {
    pub index: usize,
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub sha256: String,
    pub safe_zone_ok: bool,
    pub overflow_detected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformRendition {
    pub id: String,
    pub variant_id: String,
    pub version: u32,
    pub platform: Platform,
    pub template_id: TemplateId,
    pub ai_disclosure_enabled: bool,
    pub image_urls: Vec<String>,
    pub rendered_files: Vec<RenderedCardFile>,
    pub safe_zone_ok: bool,
    pub overflow_detected: bool,
    #[serde(default, skip_serializing)]
    pub image_phashes: Vec<u64>,
    #[serde(default, skip_serializing)]
    pub output_dir: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountVariant {
    pub id: String,
    pub brief_id: String,
    pub account_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub persona_name: Option<String>,
    pub status: VariantStatus,
    pub title: String,
    pub body: String,
    pub hashtags: Vec<String>,
    pub template_id: TemplateId,
    pub cards: Vec<CardSpec>,
    pub ai_disclosure_enabled: bool,
    pub retry_count: u32,
    pub rendition: Option<PlatformRendition>,
    pub image_urls: Vec<String>,
    pub compliance_report: Option<ComplianceGateReport>,
    pub deduplication_report: Option<DeduplicationGateReport>,
    #[serde(default, skip_serializing)]
    pub embedding: Option<Vec<f32>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BriefDetailResponse {
    pub brief: Brief,
    pub canonical_asset: Option<CanonicalAsset>,
    pub variants: Vec<AccountVariant>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateVariantRequest {
    pub title: Option<String>,
    pub body: Option<String>,
    pub hashtags: Option<Vec<String>>,
    pub template_id: Option<TemplateId>,
    pub cards: Option<Vec<CardSpec>>,
    pub ai_disclosure_enabled: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ApproveVariantRequest {
    pub scheduled_after: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RejectVariantRequest {
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DraftDelivery {
    pub id: String,
    pub account_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_display_name: Option<String>,
    pub variant_id: String,
    pub rendition_id: String,
    pub idempotency_key: String,
    pub status: DraftDeliveryStatus,
    pub remote_draft_id: Option<String>,
    pub attempt_count: u32,
    pub reconcile_attempts: u32,
    pub last_error: Option<String>,
    pub scheduled_at: DateTime<Utc>,
    pub delivered_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

pub fn build_idempotency_key(account_id: &str, rendition_id: &str, version: u32) -> String {
    format!("acct_{account_id}:rend_{rendition_id}:v{version}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReconcileResolution {
    Probe,
    MarkDelivered,
    MarkAbsentRetry,
    MarkFailed,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReconcileDeliveryRequest {
    pub resolution: Option<ReconcileResolution>,
    pub remote_draft_id: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanaryChecks {
    pub session_valid: bool,
    pub dom_selectors_ok: bool,
    pub api_reachable: bool,
    #[serde(default)]
    pub details: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanaryProbeResult {
    pub account_id: String,
    pub ok: bool,
    pub status: ChannelAccountStatus,
    pub canary_checks: Option<CanaryChecks>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditEvent {
    pub id: String,
    pub event_type: String,
    pub entity_type: String,
    pub entity_id: String,
    pub account_id: Option<String>,
    pub severity: String,
    pub message: String,
    pub payload: Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchedulerTickReport {
    pub recovered_count: usize,
    pub reconciled_count: usize,
    pub canaries_run: usize,
    pub deliveries_processed: usize,
}

// --- Unified Sidecar Wire Contracts (enforced by scripts/arch_lint.py & tests/invariants.rs) ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserOperation {
    VerifySession,
    UploadAndSaveDraft,
    ReconcileDraft,
    OpenInteractiveSession,
    EnvironmentPreflight,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserProxyConfig {
    pub scheme: ProxyScheme,
    pub host: String,
    pub port: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserDraftPayload {
    pub idempotency_key: String,
    pub title: String,
    pub body: String,
    pub hashtags: Vec<String>,
    pub image_paths: Vec<String>,
    pub ai_disclosure_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserRunnerRequest {
    pub operation: BrowserOperation,
    pub account_id: String,
    pub platform: Platform,
    #[serde(default)]
    pub execution_backend: ExecutionBackend,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_profile_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend_api_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_executable_path: Option<String>,
    pub engine: String,
    pub transport: String,
    pub base_url: String,
    pub proxy: Option<BrowserProxyConfig>,
    pub storage_state: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payload: Option<BrowserDraftPayload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter_pack: Option<AdapterPack>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub egress_probe_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReconcileStatus {
    Found,
    Absent,
    Indeterminate,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserRunnerError {
    pub code: RunnerErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screenshot_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserRunnerResponse {
    pub ok: bool,
    #[serde(default)]
    pub updated_storage_state: Option<Value>,
    #[serde(default)]
    pub remote_draft_id: Option<String>,
    #[serde(default)]
    pub reconcile_status: Option<ReconcileStatus>,
    #[serde(default)]
    pub canary_checks: Option<CanaryChecks>,
    #[serde(default)]
    pub preflight_probe: Option<EnvironmentPreflightProbeOutput>,
    #[serde(default)]
    pub error: Option<BrowserRunnerError>,
}

// --- Settings & Vault Recovery Contracts ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiRoleSettingsView {
    pub base_url: String,
    pub model: String,
    pub has_api_key: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key_masked: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AiRoleSettingsInput {
    pub base_url: String,
    pub model: String,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub clear_api_key: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettingsView {
    pub settings_mode: SettingsMode,
    pub simple_base_url: String,
    pub simple_model: String,
    pub simple_embedding_model: String,
    pub simple_has_api_key: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub simple_api_key_masked: Option<String>,
    pub canonical_writer: AiRoleSettingsView,
    pub variant_adapter: AiRoleSettingsView,
    pub embedding: AiRoleSettingsView,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub optional_image_gen: Option<AiRoleSettingsView>,
    pub adspower_api_url: String,
    pub bitbrowser_api_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub browser_executable_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub adapter_pack_manifest_url: Option<String>,
    pub preflight_egress_probe_url: String,
    pub env_override_active: bool,
    pub env_override_fields: Vec<String>,
    pub ai_configured: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateAppSettingsRequest {
    pub settings_mode: SettingsMode,
    pub simple_base_url: Option<String>,
    pub simple_model: Option<String>,
    pub simple_embedding_model: Option<String>,
    pub simple_api_key: Option<String>,
    #[serde(default)]
    pub clear_simple_api_key: bool,
    pub canonical_writer: Option<AiRoleSettingsInput>,
    pub variant_adapter: Option<AiRoleSettingsInput>,
    pub embedding: Option<AiRoleSettingsInput>,
    pub optional_image_gen: Option<AiRoleSettingsInput>,
    pub adspower_api_url: Option<String>,
    pub bitbrowser_api_url: Option<String>,
    pub browser_executable_path: Option<String>,
    pub adapter_pack_manifest_url: Option<String>,
    pub preflight_egress_probe_url: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TestAiConnectionRequest {
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub model: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestAiConnectionResponse {
    pub ok: bool,
    pub latency_ms: u64,
    pub model: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreservedBusinessCounts {
    pub personas: usize,
    pub accounts: usize,
    pub briefs: usize,
    pub variants: usize,
    pub renditions: usize,
    pub deliveries: usize,
    pub audit_events: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultRecoveryStatus {
    pub recovery_required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub preserved_counts: PreservedBusinessCounts,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CredentialResetRequest {
    pub confirm: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CredentialResetResponse {
    pub ok: bool,
    pub message: String,
    pub preserved_counts: PreservedBusinessCounts,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CardRenderRequest {
    pub rendition_id: String,
    pub platform: Platform,
    pub template_id: TemplateId,
    pub persona_style: PersonaStyleConfig,
    pub cards: Vec<CardSpec>,
    pub output_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CardRenderError {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CardRenderResponse {
    pub ok: bool,
    pub render_duration_ms: u64,
    #[serde(default)]
    pub rendered_files: Vec<RenderedCardFile>,
    #[serde(default)]
    pub error: Option<CardRenderError>,
}
