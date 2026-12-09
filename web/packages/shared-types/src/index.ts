export type Platform = 'xiaohongshu';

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

export type RunnerErrorCode =
  | 'auth_expired'
  | 'captcha_required'
  | 'account_risk'
  | 'transient_network'
  | 'submit_ambiguous'
  | 'selector_broken'
  | 'invalid_input';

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

export interface ApiErrorBody {
  code: string;
  message: string;
}

export interface HealthResponse {
  status: string;
  version: string;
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
  proxy_endpoint_id?: string | null;
  is_dev_direct: boolean;
  quarantine_reason?: string | null;
  last_canary_at?: string | null;
  last_canary_ok?: boolean | null;
  last_canary_details?: string | null;
  created_at?: string;
  updated_at?: string;
}

export interface CreateChannelAccountRequest {
  persona_id: string;
  platform: Platform;
  display_name: string;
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
