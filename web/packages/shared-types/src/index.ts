export type Platform = 'xiaohongshu';

export type ExecutionBackend =
  | 'builtin_browser'
  | 'adspower'
  | 'bitbrowser';

export type EnvironmentPreflightStatus = 'pass' | 'warn' | 'fail';

export type PreflightSeverity = 'pass' | 'warn' | 'fail';

export type AdapterPackStatus =
  | 'bundled_baseline'
  | 'active'
  | 'rolled_back';

export type SettingsMode = 'simple' | 'advanced';

export type ChannelAccountStatus =
  | 'pending_auth'
  | 'active'
  | 'quarantined'
  | 'archived';

export type ProxyScheme = 'http' | 'socks5';

export type BriefStatus =
  | 'submitted'
  | 'canonical_generating'
  | 'canonical_review_pending'
  | 'fanning_out'
  | 'ready_for_review'
  | 'completed'
  | 'failed';

export type VariantStatus =
  | 'generating'
  | 'rendering'
  | 'gating'
  | 'human_review_pending'
  | 'approved'
  | 'rejected';

export type DraftDeliveryStatus =
  | 'scheduled'
  | 'leased'
  | 'uploading'
  | 'submitting'
  | 'ambiguous'
  | 'delivered'
  | 'needs_manual_reconciliation'
  | 'failed_permanent';

export type TemplateId = 'checklist' | 'breakdown' | 'headline';

export const TEMPLATE_IDS: readonly TemplateId[] = [
  'checklist',
  'breakdown',
  'headline',
] as const;

export type CardKind = 'cover' | 'body';

export type BrowserOperation =
  | 'verify_session'
  | 'upload_and_save_draft'
  | 'reconcile_draft'
  | 'open_interactive_session'
  | 'environment_preflight';

export type ReconcileStatus = 'found' | 'absent' | 'indeterminate';

export type RunnerErrorCode =
  | 'auth_expired'
  | 'captcha_required'
  | 'account_risk'
  | 'transient_network'
  | 'submit_ambiguous'
  | 'selector_broken'
  | 'invalid_input'
  | 'browser_unavailable';

export const XHS_CANVAS = {
  width: 1080,
  height: 1440,
} as const;

export const XHS_SAFE_ZONE = {
  left: 64,
  top: 110,
  right: 960,
  bottom: 1220,
  width: 896,
  height: 1110,
} as const;

export interface PersonaStyleConfig {
  primary_color: string;
  accent_color: string;
  background_color: string;
  badge_text: string;
}

export interface CardSpec {
  kind: CardKind;
  heading: string;
  bullets: string[];
  body: string;
  footer: string;
  image_path?: string | null;
}

export interface CanonicalAsset {
  core_angle: string;
  headline: string;
  key_points: string[];
  body_outline: string;
  suggested_hashtags: string[];
  target_card_count: number;
}

export interface AccountVariantPayload {
  title: string;
  body: string;
  hashtags: string[];
  template_id: TemplateId;
  cards: CardSpec[];
}

export interface CardRenderRequest {
  rendition_id: string;
  platform: Platform;
  template_id: TemplateId;
  persona_style: PersonaStyleConfig;
  cards: CardSpec[];
  output_dir: string;
}

export interface RenderedCardFile {
  index: number;
  path: string;
  width: number;
  height: number;
  bytes: number;
  sha256: string;
  safe_zone_ok: boolean;
  overflow_detected: boolean;
}

export interface CardRenderError {
  code: RunnerErrorCode | string;
  message: string;
}

export interface CardRenderResponse {
  ok: boolean;
  render_duration_ms: number;
  rendered_files: RenderedCardFile[];
  error: CardRenderError | null;
}

export interface BrowserProxyConfig {
  scheme: ProxyScheme;
  host: string;
  port: number;
  username?: string | null;
  password?: string | null;
}

export interface BrowserDraftPayload {
  idempotency_key: string;
  title: string;
  body: string;
  hashtags: string[];
  image_paths: string[];
  ai_disclosure_enabled: boolean;
}

export interface AdapterPackEndpoints {
  home_path: string;
  login_path: string;
  publish_image_path: string;
  draft_box_path: string;
  user_info_api: string;
  media_upload_api: string;
  save_draft_api: string;
  list_drafts_api: string;
}

export interface AdapterPackRequiredSelectors {
  upload_input: string[];
  title_input: string[];
  body_editor: string[];
  ai_disclosure: string[];
  save_draft_button: string[];
}

export interface AdapterPackOptionalSelectors {
  hashtag_input: string[];
  idempotency_input: string[];
  uploaded_image_item: string[];
  draft_saved_id: string[];
  draft_item: string[];
}

export interface AdapterPackChallengeSelectors {
  captcha_required: string[];
  account_risk: string[];
  auth_expired: string[];
}

export interface AdapterPackErrorSignatures {
  captcha_url_markers: string[];
  captcha_text_markers: string[];
  captcha_api_codes: number[];
  risk_url_markers: string[];
  risk_text_markers: string[];
  risk_api_codes: number[];
  auth_url_markers: string[];
  auth_text_markers: string[];
  auth_api_codes: number[];
}

export interface AdapterPack {
  platform: Platform;
  version: string;
  min_core_version: string;
  published_at: string;
  endpoints: AdapterPackEndpoints;
  required_selectors: AdapterPackRequiredSelectors;
  optional_selectors: AdapterPackOptionalSelectors;
  challenge_selectors: AdapterPackChallengeSelectors;
  error_signatures: AdapterPackErrorSignatures;
}

export interface SignedAdapterPackEnvelope {
  key_id: string;
  signature_base64: string;
  payload: AdapterPack;
}

export interface AdapterPackHistoryItem {
  version: string;
  status: AdapterPackStatus;
  key_id: string;
  signature_verified: boolean;
  activated_at: string;
}

export interface AdapterPackStateResponse {
  platform: Platform;
  active_version: string;
  status: AdapterPackStatus;
  bundled_baseline_version: string;
  previous_known_good_version?: string | null;
  consecutive_selector_broken: number;
  rollback_threshold: number;
  signature_verified: boolean;
  updated_at: string;
  history: AdapterPackHistoryItem[];
}

export interface EnvironmentPreflightCheck {
  id: string;
  label: string;
  severity: PreflightSeverity;
  passed: boolean;
  message: string;
  detail?: string | null;
}

export interface EnvironmentPreflightReport {
  account_id: string;
  execution_backend: ExecutionBackend;
  status: EnvironmentPreflightStatus;
  observed_egress_ip?: string | null;
  observed_geo_country?: string | null;
  observed_geo_timezone?: string | null;
  browser_timezone?: string | null;
  browser_locale?: string | null;
  proxy_latency_ms?: number | null;
  webrtc_ips: string[];
  webdriver_detected?: boolean | null;
  fingerprint_hash?: string | null;
  datacenter_ip?: boolean | null;
  checks: EnvironmentPreflightCheck[];
  checked_at: string;
}

export interface EnvironmentPreflightProbeOutput {
  proxy_reachable: boolean;
  proxy_error?: string | null;
  proxy_latency_ms?: number | null;
  observed_egress_ip?: string | null;
  observed_geo_country?: string | null;
  observed_geo_timezone?: string | null;
  datacenter_ip?: boolean | null;
  webrtc_ips: string[];
  webdriver_detected: boolean;
  browser_timezone?: string | null;
  browser_locale?: string | null;
  fingerprint_hash?: string | null;
}

export interface BrowserRunnerRequest {
  operation: BrowserOperation;
  account_id: string;
  platform: Platform;
  execution_backend?: ExecutionBackend;
  external_profile_id?: string | null;
  backend_api_url?: string | null;
  browser_executable_path?: string | null;
  engine: string;
  transport: string;
  base_url: string;
  proxy: BrowserProxyConfig | null;
  storage_state: Record<string, unknown> | null;
  payload?: BrowserDraftPayload | null;
  adapter_pack?: AdapterPack | null;
  egress_probe_url?: string | null;
  timeout_ms?: number | null;
}

export interface BrowserRunnerError {
  code: RunnerErrorCode;
  message: string;
  screenshot_path?: string | null;
}

export interface BrowserRunnerResponse {
  ok: boolean;
  updated_storage_state?: Record<string, unknown> | null;
  remote_draft_id?: string | null;
  reconcile_status?: ReconcileStatus | null;
  canary_checks?: CanaryChecks | null;
  preflight_probe?: EnvironmentPreflightProbeOutput | null;
  error?: BrowserRunnerError | null;
}

export interface ApiErrorBody {
  code: string;
  message: string;
}

export interface HealthResponse {
  status: string;
  version: string;
  recovery_required?: boolean;
}

export interface ProhibitedRule {
  id?: string;
  pattern: string;
  is_regex: boolean;
  category?: string;
  description?: string;
  enabled?: boolean;
}

export interface ComplianceRulesResponse {
  rules: ProhibitedRule[];
}

export interface Persona {
  id: string;
  name: string;
  topic_positioning: string;
  tone_of_voice: string;
  default_template_id: TemplateId;
  style_config: PersonaStyleConfig;
  archived?: boolean;
  created_at?: string;
  updated_at?: string;
}

export interface CreatePersonaRequest {
  name: string;
  topic_positioning: string;
  tone_of_voice: string;
  default_template_id: TemplateId;
  style_config: PersonaStyleConfig;
}

export interface UpdatePersonaRequest {
  name?: string;
  topic_positioning?: string;
  tone_of_voice?: string;
  default_template_id?: TemplateId;
  style_config?: PersonaStyleConfig;
  archived?: boolean;
}

export interface ProxyEndpoint {
  id: string;
  label: string;
  scheme: ProxyScheme;
  host: string;
  port: number;
  username?: string | null;
  has_credentials: boolean;
  bound_account_id?: string | null;
  created_at?: string;
}

export interface CreateProxyRequest {
  label: string;
  scheme: ProxyScheme;
  host: string;
  port: number;
  username?: string;
  password?: string;
}

export interface CanaryChecks {
  session_valid: boolean;
  dom_selectors_ok: boolean;
  api_reachable: boolean;
  details?: string;
}

export interface ChannelAccount {
  id: string;
  persona_id: string;
  platform: Platform;
  display_name: string;
  status: ChannelAccountStatus;
  execution_backend: ExecutionBackend;
  external_profile_id?: string | null;
  proxy_endpoint_id?: string | null;
  is_dev_direct: boolean;
  quarantine_reason?: string | null;
  last_canary_at?: string | null;
  last_canary_ok?: boolean | null;
  last_canary_details?: string | null;
  last_preflight_at?: string | null;
  last_preflight_status?: EnvironmentPreflightStatus | null;
  last_preflight_report?: EnvironmentPreflightReport | null;
  created_at?: string;
  updated_at?: string;
}

export interface CreateChannelAccountRequest {
  persona_id: string;
  platform: Platform;
  display_name: string;
  execution_backend?: ExecutionBackend;
  external_profile_id?: string | null;
  proxy_endpoint_id?: string | null;
  is_dev_direct?: boolean;
}

export interface UpdateChannelAccountRequest {
  display_name?: string;
  persona_id?: string;
  execution_backend?: ExecutionBackend;
  external_profile_id?: string | null;
  proxy_endpoint_id?: string | null;
  is_dev_direct?: boolean;
}

export interface CanaryProbeResponse {
  account_id?: string;
  ok: boolean;
  status?: ChannelAccountStatus;
  canary_checks?: CanaryChecks;
  message?: string;
}

export interface Brief {
  id: string;
  title: string;
  topic_instruction: string;
  reference_text?: string | null;
  raw_image_paths?: string[];
  target_account_ids: string[];
  require_canonical_review: boolean;
  status: BriefStatus;
  canonical_asset?: CanonicalAsset | null;
  error_message?: string | null;
  created_at?: string;
  updated_at?: string;
}

export interface CreateBriefRequest {
  title: string;
  topic_instruction: string;
  reference_text?: string;
  raw_image_paths?: string[];
  target_account_ids: string[];
  require_canonical_review?: boolean;
}

export interface ComplianceViolation {
  rule?: string;
  field?: string;
  matched?: string;
  message: string;
}

export interface ComplianceGateReport {
  passed: boolean;
  ai_disclosure_enabled?: boolean;
  violations: ComplianceViolation[];
}

export interface DeduplicationMatch {
  target_id: string;
  scope: 'sibling' | 'history' | string;
  text_similarity: number;
  min_phash_distance?: number | null;
}

export interface DeduplicationGateReport {
  passed: boolean;
  max_sibling_similarity?: number;
  max_history_similarity?: number;
  min_phash_distance?: number | null;
  retry_count?: number;
  retries_exhausted?: boolean;
  matches?: DeduplicationMatch[];
  reason?: string | null;
}

export interface PlatformRendition {
  id: string;
  variant_id: string;
  version: number;
  platform: Platform;
  template_id: TemplateId;
  ai_disclosure_enabled: boolean;
  image_urls: string[];
  rendered_files?: RenderedCardFile[];
  safe_zone_ok?: boolean;
  overflow_detected?: boolean;
  created_at?: string;
}

export interface AccountVariant {
  id: string;
  brief_id: string;
  account_id: string;
  account_display_name?: string;
  persona_name?: string;
  status: VariantStatus;
  title: string;
  body: string;
  hashtags: string[];
  template_id: TemplateId;
  cards: CardSpec[];
  ai_disclosure_enabled: boolean;
  retry_count?: number;
  rendition?: PlatformRendition | null;
  image_urls?: string[];
  compliance_report?: ComplianceGateReport | null;
  deduplication_report?: DeduplicationGateReport | null;
  created_at?: string;
  updated_at?: string;
}

export interface BriefDetailResponse {
  brief: Brief;
  canonical_asset?: CanonicalAsset | null;
  variants: AccountVariant[];
}

export interface ApproveCanonicalRequest {
  canonical_asset?: CanonicalAsset;
}

export interface UpdateVariantRequest {
  title?: string;
  body?: string;
  hashtags?: string[];
  template_id?: TemplateId;
  cards?: CardSpec[];
  ai_disclosure_enabled?: boolean;
}

export interface ApproveVariantRequest {
  scheduled_after?: string;
}

export interface RejectVariantRequest {
  reason?: string;
}

export interface DraftDelivery {
  id: string;
  account_id: string;
  account_display_name?: string;
  variant_id: string;
  rendition_id: string;
  idempotency_key: string;
  status: DraftDeliveryStatus;
  remote_draft_id?: string | null;
  attempt_count: number;
  last_error?: string | null;
  scheduled_at?: string | null;
  created_at?: string;
  updated_at?: string;
}

export interface ReconcileDeliveryRequest {
  resolution?: 'probe' | 'mark_delivered' | 'mark_absent_retry' | 'mark_failed';
  remote_draft_id?: string;
  note?: string;
}

export interface AuditEvent {
  id: string;
  event_type: string;
  entity_type?: string;
  entity_id?: string;
  account_id?: string | null;
  severity?: 'info' | 'warning' | 'error' | string;
  message?: string;
  payload?: Record<string, unknown> | unknown;
  created_at: string;
}

export interface AiRoleSettingsView {
  base_url: string;
  model: string;
  has_api_key: boolean;
  api_key_masked?: string | null;
}

export interface AiRoleSettingsInput {
  base_url: string;
  model: string;
  api_key?: string | null;
  clear_api_key?: boolean;
}

export interface AppSettingsView {
  settings_mode: SettingsMode;
  simple_base_url: string;
  simple_model: string;
  simple_embedding_model: string;
  simple_has_api_key: boolean;
  simple_api_key_masked?: string | null;
  canonical_writer: AiRoleSettingsView;
  variant_adapter: AiRoleSettingsView;
  embedding: AiRoleSettingsView;
  optional_image_gen?: AiRoleSettingsView | null;
  adspower_api_url: string;
  bitbrowser_api_url: string;
  browser_executable_path?: string | null;
  adapter_pack_manifest_url?: string | null;
  preflight_egress_probe_url: string;
  env_override_active: boolean;
  env_override_fields: string[];
  ai_configured: boolean;
}

export interface UpdateAppSettingsRequest {
  settings_mode: SettingsMode;
  simple_base_url?: string;
  simple_model?: string;
  simple_embedding_model?: string;
  simple_api_key?: string | null;
  clear_simple_api_key?: boolean;
  canonical_writer?: AiRoleSettingsInput | null;
  variant_adapter?: AiRoleSettingsInput | null;
  embedding?: AiRoleSettingsInput | null;
  optional_image_gen?: AiRoleSettingsInput | null;
  adspower_api_url?: string;
  bitbrowser_api_url?: string;
  browser_executable_path?: string | null;
  adapter_pack_manifest_url?: string | null;
  preflight_egress_probe_url?: string;
}

export interface TestAiConnectionRequest {
  base_url?: string | null;
  api_key?: string | null;
  model?: string | null;
}

export interface TestAiConnectionResponse {
  ok: boolean;
  latency_ms: number;
  model: string;
  message: string;
  error_code?: string | null;
}

export interface PreservedBusinessCounts {
  personas: number;
  accounts: number;
  briefs: number;
  variants: number;
  renditions: number;
  deliveries: number;
  audit_events: number;
}

export interface VaultRecoveryStatus {
  recovery_required: boolean;
  reason?: string | null;
  preserved_counts: PreservedBusinessCounts;
}

export interface CredentialResetRequest {
  confirm: boolean;
}

export interface CredentialResetResponse {
  ok: boolean;
  message: string;
  preserved_counts: PreservedBusinessCounts;
}

export interface DesktopBootstrapPayload {
  api_base_url: string;
  session_token: string;
  media_token: string;
  recovery_required: boolean;
  recovery_reason?: string | null;
}
