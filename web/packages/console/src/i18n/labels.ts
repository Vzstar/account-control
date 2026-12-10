import type {
  AdapterPackStatus,
  BriefStatus,
  CardKind,
  ChannelAccountStatus,
  DraftDeliveryStatus,
  EnvironmentPreflightStatus,
  ExecutionBackend,
  Platform,
  PreflightSeverity,
  ProxyScheme,
  ReconcileDeliveryRequest,
  SettingsMode,
  TemplateId,
  VariantStatus,
} from '@account-control/shared-types';

export type BadgeTone = 'emerald' | 'amber' | 'rose' | 'blue' | 'slate';

export type ReconcileResolution = NonNullable<
  ReconcileDeliveryRequest['resolution']
>;

export const NOVNC_URL = 'http://127.0.0.1:6080/vnc.html';

export const EXECUTION_BACKENDS: readonly ExecutionBackend[] = [
  'builtin_browser',
  'adspower',
  'bitbrowser',
] as const;

export const EXECUTION_BACKEND_META: Record<
  ExecutionBackend,
  { label: string; shortLabel: string; tone: BadgeTone }
> = {
  builtin_browser: {
    label: '内置浏览器 (Chrome/Edge)',
    shortLabel: '内置浏览器',
    tone: 'slate',
  },
  adspower: {
    label: 'AdsPower 指纹浏览器',
    shortLabel: 'AdsPower',
    tone: 'blue',
  },
  bitbrowser: {
    label: 'BitBrowser 比特浏览器',
    shortLabel: 'BitBrowser',
    tone: 'blue',
  },
};

export const PREFLIGHT_STATUS_META: Record<
  EnvironmentPreflightStatus,
  { label: string; tone: BadgeTone }
> = {
  pass: { label: '预检通过', tone: 'emerald' },
  warn: { label: '预检告警', tone: 'amber' },
  fail: { label: '预检阻断', tone: 'rose' },
};

export const PREFLIGHT_SEVERITY_META: Record<
  PreflightSeverity,
  { label: string; badgeLabel: string; tone: BadgeTone }
> = {
  pass: { label: '预检通过', badgeLabel: '通过', tone: 'emerald' },
  warn: { label: '预检告警', badgeLabel: '软告警', tone: 'amber' },
  fail: { label: '预检阻断', badgeLabel: '硬阻断', tone: 'rose' },
};

export const ADAPTER_PACK_STATUS_META: Record<
  AdapterPackStatus,
  { label: string; tone: BadgeTone }
> = {
  bundled_baseline: { label: '内置基线', tone: 'slate' },
  active: { label: '已生效', tone: 'emerald' },
  rolled_back: { label: '已回滚', tone: 'amber' },
};

export const SETTINGS_MODE_LABELS: Record<SettingsMode, string> = {
  simple: '简易模式',
  advanced: '高级模式',
};

export const AI_TEST_ERROR_LABELS: Record<string, string> = {
  auth_failed: '鉴权失败（API Key 无效或无权限）',
  timeout: '请求超时（接口响应过慢或网络受阻）',
  model_unavailable: '模型不可用（请核对模型名称或账户配额）',
  network_error: '网络连接失败（请检查 Base URL 与本地网络）',
  config_error: '配置不完整（缺少 Base URL、API Key 或模型）',
};

export const ACCOUNT_STATUS_META: Record<
  ChannelAccountStatus,
  { label: string; tone: BadgeTone }
> = {
  pending_auth: { label: '待登录', tone: 'amber' },
  active: { label: '运行中', tone: 'emerald' },
  quarantined: { label: '已熔断', tone: 'rose' },
  archived: { label: '已归档', tone: 'slate' },
};

export const BRIEF_STATUS_META: Record<
  BriefStatus,
  { label: string; tone: BadgeTone }
> = {
  submitted: { label: '已提交', tone: 'slate' },
  canonical_generating: { label: '母稿生成中', tone: 'slate' },
  canonical_review_pending: { label: '待母稿审核', tone: 'amber' },
  fanning_out: { label: '变体派发中', tone: 'slate' },
  ready_for_review: { label: '待人工审核', tone: 'blue' },
  completed: { label: '已完成', tone: 'emerald' },
  failed: { label: '失败', tone: 'rose' },
};

export const VARIANT_STATUS_META: Record<
  VariantStatus,
  { label: string; tone: BadgeTone }
> = {
  generating: { label: '生成中', tone: 'blue' },
  rendering: { label: '渲染中', tone: 'blue' },
  gating: { label: '门禁校验中', tone: 'blue' },
  human_review_pending: { label: '待人工审核', tone: 'amber' },
  approved: { label: '已放行', tone: 'emerald' },
  rejected: { label: '已驳回', tone: 'rose' },
};

export const DELIVERY_STATUS_META: Record<
  DraftDeliveryStatus,
  { label: string; tone: BadgeTone }
> = {
  scheduled: { label: '已排期', tone: 'blue' },
  leased: { label: '执行中', tone: 'blue' },
  uploading: { label: '上传中', tone: 'blue' },
  submitting: { label: '提交保存中', tone: 'blue' },
  ambiguous: { label: '悬疑态（待对账）', tone: 'amber' },
  delivered: { label: '已存草稿', tone: 'emerald' },
  needs_manual_reconciliation: { label: '待人工核验', tone: 'rose' },
  failed_permanent: { label: '永久失败', tone: 'rose' },
};

export const TEMPLATE_LABELS: Record<TemplateId, string> = {
  checklist: '清单体',
  breakdown: '拆解卡',
  headline: '大字报',
};

export const CARD_KIND_LABELS: Record<CardKind, string> = {
  cover: '封面',
  body: '内页',
};

export const PLATFORM_LABELS: Record<Platform, string> = {
  xiaohongshu: '小红书',
};

export const PROXY_SCHEME_LABELS: Record<ProxyScheme, string> = {
  http: 'HTTP',
  socks5: 'SOCKS5',
};

export const RECONCILE_RESOLUTIONS: readonly ReconcileResolution[] = [
  'probe',
  'mark_delivered',
  'mark_absent_retry',
  'mark_failed',
] as const;

export const RECONCILE_RESOLUTION_LABELS: Record<ReconcileResolution, string> = {
  probe: '自动探测草稿箱',
  mark_delivered: '人工确认为已存草稿',
  mark_absent_retry: '确认远端不存在并重排',
  mark_failed: '标记永久失败',
};

export const SEVERITY_LABELS: Record<'info' | 'warning' | 'error', string> = {
  info: '信息',
  warning: '告警',
  error: '错误',
};

export const DEDUP_SCOPE_LABELS: Record<'sibling' | 'history', string> = {
  sibling: '同批变体',
  history: '历史内容',
};

export const RULE_CATEGORY_LABELS = {
  xiaohongshu: '小红书规范',
  advertising: '广告法',
  custom: '自定义',
  default: '默认',
} as const;

export function formatSeverity(severity?: string): string {
  if (!severity) return SEVERITY_LABELS.info;
  return (
    SEVERITY_LABELS[severity as keyof typeof SEVERITY_LABELS] ?? severity
  );
}

export function formatDedupScope(scope: string): string {
  return (
    DEDUP_SCOPE_LABELS[scope as keyof typeof DEDUP_SCOPE_LABELS] ?? scope
  );
}

export function formatRuleCategory(category?: string): string {
  if (!category) return RULE_CATEGORY_LABELS.default;
  return (
    RULE_CATEGORY_LABELS[category as keyof typeof RULE_CATEGORY_LABELS] ??
    category
  );
}

export function formatAiTestErrorCode(code?: string | null): string {
  if (!code) return '未知错误';
  return AI_TEST_ERROR_LABELS[code] ?? code;
}
