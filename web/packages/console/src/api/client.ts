import type {
  AccountVariant,
  AdapterPackStateResponse,
  ApiErrorBody,
  AppSettingsView,
  ApproveCanonicalRequest,
  ApproveVariantRequest,
  AuditEvent,
  Brief,
  BriefDetailResponse,
  CanaryProbeResponse,
  ChannelAccount,
  ComplianceRulesResponse,
  CreateBriefRequest,
  CreateChannelAccountRequest,
  CreatePersonaRequest,
  CreateProxyRequest,
  CredentialResetRequest,
  CredentialResetResponse,
  DesktopBootstrapPayload,
  DraftDelivery,
  EnvironmentPreflightReport,
  HealthResponse,
  Persona,
  ProhibitedRule,
  ProxyEndpoint,
  ReconcileDeliveryRequest,
  RejectVariantRequest,
  SignedAdapterPackEnvelope,
  TestAiConnectionRequest,
  TestAiConnectionResponse,
  UpdateAppSettingsRequest,
  UpdateChannelAccountRequest,
  UpdatePersonaRequest,
  UpdateVariantRequest,
  VaultRecoveryStatus,
} from '@account-control/shared-types';

export class ApiClientError extends Error {
  readonly status: number;
  readonly code: string;

  constructor(status: number, code: string, message: string) {
    super(message);
    this.name = 'ApiClientError';
    this.status = status;
    this.code = code;
  }
}

export function isRecoveryRequiredError(err: unknown): boolean {
  return (
    err instanceof ApiClientError &&
    (err.status === 423 || err.code === 'credential_reset_required')
  );
}

interface TauriInternals {
  invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
}

interface RuntimeConfig {
  isDesktop: boolean;
  apiBaseUrl: string;
  sessionToken: string | null;
  mediaToken: string | null;
}

const DEFAULT_API_BASE = '/api/v1';

let runtimeConfig: RuntimeConfig = {
  isDesktop: false,
  apiBaseUrl: DEFAULT_API_BASE,
  sessionToken: null,
  mediaToken: null,
};

function normalizeApiBase(rawBase: string): string {
  const trimmed = rawBase.trim().replace(/\/+$/, '');
  return trimmed.length > 0 ? trimmed : DEFAULT_API_BASE;
}

export async function initDesktopRuntime(): Promise<DesktopBootstrapPayload | null> {
  const tauriInternals = (
    window as unknown as { __TAURI_INTERNALS__?: TauriInternals }
  ).__TAURI_INTERNALS__;

  if (!tauriInternals || typeof tauriInternals.invoke !== 'function') {
    runtimeConfig = {
      isDesktop: false,
      apiBaseUrl: DEFAULT_API_BASE,
      sessionToken: null,
      mediaToken: null,
    };
    return null;
  }

  const bootstrap = await tauriInternals.invoke<DesktopBootstrapPayload>(
    'get_desktop_bootstrap'
  );
  runtimeConfig = {
    isDesktop: true,
    apiBaseUrl: normalizeApiBase(bootstrap.api_base_url),
    sessionToken: bootstrap.session_token || null,
    mediaToken: bootstrap.media_token || null,
  };
  return bootstrap;
}

export function getRuntimeInfo(): { isDesktop: boolean; apiBaseUrl: string } {
  return {
    isDesktop: runtimeConfig.isDesktop,
    apiBaseUrl: runtimeConfig.apiBaseUrl,
  };
}

function attachMediaToken(url: string): string {
  if (!runtimeConfig.mediaToken) {
    return url;
  }
  const [withoutHash, hash] = url.split('#', 2);
  const basePart = withoutHash ?? url;
  if (/(?:^|[?&])token=/.test(basePart)) {
    return url;
  }
  const sep = basePart.includes('?') ? '&' : '?';
  const next = `${basePart}${sep}token=${encodeURIComponent(runtimeConfig.mediaToken)}`;
  return hash !== undefined ? `${next}#${hash}` : next;
}

function resolveMediaOriginUrl(rawUrl: string): string {
  const trimmed = rawUrl.trim();
  if (!trimmed) return '';
  if (trimmed.startsWith('data:') || trimmed.startsWith('blob:')) {
    return trimmed;
  }

  const apiBase = runtimeConfig.apiBaseUrl;
  if (trimmed.startsWith('/api/v1/media/')) {
    const suffix = trimmed.slice('/api/v1'.length);
    return attachMediaToken(`${apiBase}${suffix}`);
  }

  if (trimmed.startsWith('/media/')) {
    return attachMediaToken(`${apiBase}${trimmed}`);
  }

  if (/^https?:\/\//i.test(trimmed)) {
    try {
      const parsed = new URL(trimmed);
      if (parsed.pathname.startsWith('/api/v1/media/')) {
        return attachMediaToken(trimmed);
      }
    } catch {
      return trimmed;
    }
    return trimmed;
  }

  return trimmed;
}

async function requestJson<T>(
  path: string,
  init?: RequestInit
): Promise<T> {
  const headers = new Headers(init?.headers);
  if (!headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json');
  }
  if (runtimeConfig.sessionToken && !headers.has('Authorization')) {
    headers.set('Authorization', `Bearer ${runtimeConfig.sessionToken}`);
  }

  const response = await fetch(`${runtimeConfig.apiBaseUrl}${path}`, {
    ...init,
    headers,
  });

  const text = await response.text();
  let parsed: unknown = null;
  if (text.trim().length > 0) {
    try {
      parsed = JSON.parse(text);
    } catch {
      parsed = null;
    }
  }

  if (!response.ok) {
    const errBody = parsed as Partial<ApiErrorBody> | null;
    throw new ApiClientError(
      response.status,
      errBody?.code ?? `http_${response.status}`,
      errBody?.message ?? (text || `请求失败（HTTP ${response.status}）`)
    );
  }

  return parsed as T;
}

function unwrapArray<T>(raw: unknown, ...candidateKeys: string[]): T[] {
  if (Array.isArray(raw)) {
    return raw as T[];
  }
  if (typeof raw === 'object' && raw !== null) {
    const record = raw as Record<string, unknown>;
    for (const key of candidateKeys) {
      if (Array.isArray(record[key])) {
        return record[key] as T[];
      }
    }
  }
  return [];
}

export const api = {
  getHealth(): Promise<HealthResponse> {
    return requestJson<HealthResponse>('/health');
  },

  getRecoveryStatus(): Promise<VaultRecoveryStatus> {
    return requestJson<VaultRecoveryStatus>('/system/recovery-status');
  },

  resetCredentials(payload: CredentialResetRequest): Promise<CredentialResetResponse> {
    return requestJson<CredentialResetResponse>('/system/recovery/reset-credentials', {
      method: 'POST',
      body: JSON.stringify(payload),
    });
  },

  getSettings(): Promise<AppSettingsView> {
    return requestJson<AppSettingsView>('/settings');
  },

  updateSettings(payload: UpdateAppSettingsRequest): Promise<AppSettingsView> {
    return requestJson<AppSettingsView>('/settings', {
      method: 'PUT',
      body: JSON.stringify(payload),
    });
  },

  testAiConnection(
    payload?: TestAiConnectionRequest
  ): Promise<TestAiConnectionResponse> {
    return requestJson<TestAiConnectionResponse>('/settings/test-ai', {
      method: 'POST',
      body: JSON.stringify(payload ?? {}),
    });
  },

  getAdapterPacks(): Promise<AdapterPackStateResponse> {
    return requestJson<AdapterPackStateResponse>('/adapter-packs');
  },

  checkAdapterPackUpdate(manifestUrl?: string): Promise<AdapterPackStateResponse> {
    return requestJson<AdapterPackStateResponse>('/adapter-packs/check-update', {
      method: 'POST',
      body: JSON.stringify(
        manifestUrl && manifestUrl.trim().length > 0
          ? { manifest_url: manifestUrl.trim() }
          : {}
      ),
    });
  },

  importAdapterPack(
    envelope: SignedAdapterPackEnvelope
  ): Promise<AdapterPackStateResponse> {
    return requestJson<AdapterPackStateResponse>('/adapter-packs/import', {
      method: 'POST',
      body: JSON.stringify(envelope),
    });
  },

  rollbackAdapterPack(): Promise<AdapterPackStateResponse> {
    return requestJson<AdapterPackStateResponse>('/adapter-packs/rollback', {
      method: 'POST',
      body: JSON.stringify({}),
    });
  },

  async getComplianceRules(): Promise<ProhibitedRule[]> {
    const res = await requestJson<ComplianceRulesResponse | ProhibitedRule[]>('/compliance-rules');
    return unwrapArray<ProhibitedRule>(res, 'rules', 'items');
  },

  async putComplianceRules(rules: ProhibitedRule[]): Promise<ProhibitedRule[]> {
    const res = await requestJson<ComplianceRulesResponse | ProhibitedRule[]>('/compliance-rules', {
      method: 'PUT',
      body: JSON.stringify({ rules }),
    });
    return unwrapArray<ProhibitedRule>(res, 'rules', 'items');
  },

  async listPersonas(): Promise<Persona[]> {
    const res = await requestJson<unknown>('/personas');
    return unwrapArray<Persona>(res, 'personas', 'items');
  },

  createPersona(payload: CreatePersonaRequest): Promise<Persona> {
    return requestJson<Persona>('/personas', {
      method: 'POST',
      body: JSON.stringify(payload),
    });
  },

  updatePersona(id: string, payload: UpdatePersonaRequest): Promise<Persona> {
    return requestJson<Persona>(`/personas/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(payload),
    });
  },

  async listProxies(): Promise<ProxyEndpoint[]> {
    const res = await requestJson<unknown>('/proxies');
    return unwrapArray<ProxyEndpoint>(res, 'proxies', 'items');
  },

  createProxy(payload: CreateProxyRequest): Promise<ProxyEndpoint> {
    return requestJson<ProxyEndpoint>('/proxies', {
      method: 'POST',
      body: JSON.stringify(payload),
    });
  },

  deleteProxy(id: string): Promise<void> {
    return requestJson<void>(`/proxies/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    });
  },

  async listAccounts(): Promise<ChannelAccount[]> {
    const res = await requestJson<unknown>('/accounts');
    return unwrapArray<ChannelAccount>(res, 'accounts', 'items');
  },

  createAccount(payload: CreateChannelAccountRequest): Promise<ChannelAccount> {
    return requestJson<ChannelAccount>('/accounts', {
      method: 'POST',
      body: JSON.stringify(payload),
    });
  },

  updateAccount(
    id: string,
    payload: UpdateChannelAccountRequest
  ): Promise<ChannelAccount> {
    return requestJson<ChannelAccount>(`/accounts/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(payload),
    });
  },

  getAccountPreflight(id: string): Promise<EnvironmentPreflightReport | null> {
    return requestJson<EnvironmentPreflightReport | null>(
      `/accounts/${encodeURIComponent(id)}/preflight`
    );
  },

  runAccountPreflight(id: string): Promise<EnvironmentPreflightReport> {
    return requestJson<EnvironmentPreflightReport>(
      `/accounts/${encodeURIComponent(id)}/preflight`,
      {
        method: 'POST',
        body: JSON.stringify({}),
      }
    );
  },

  triggerAccountLogin(id: string): Promise<ChannelAccount | Record<string, unknown>> {
    return requestJson(`/accounts/${encodeURIComponent(id)}/session/login`, {
      method: 'POST',
      body: JSON.stringify({}),
    });
  },

  resolveAccountQuarantine(id: string): Promise<ChannelAccount | Record<string, unknown>> {
    return requestJson(`/accounts/${encodeURIComponent(id)}/quarantine/resolve`, {
      method: 'POST',
      body: JSON.stringify({}),
    });
  },

  runAccountCanary(id: string): Promise<CanaryProbeResponse> {
    return requestJson<CanaryProbeResponse>(`/accounts/${encodeURIComponent(id)}/canary`, {
      method: 'POST',
      body: JSON.stringify({}),
    });
  },

  async listBriefs(): Promise<Brief[]> {
    const res = await requestJson<unknown>('/briefs');
    return unwrapArray<Brief>(res, 'briefs', 'items');
  },

  createBrief(payload: CreateBriefRequest): Promise<Brief> {
    return requestJson<Brief>('/briefs', {
      method: 'POST',
      body: JSON.stringify(payload),
    });
  },

  async getBriefDetail(id: string): Promise<BriefDetailResponse> {
    const raw = await requestJson<Record<string, unknown>>(
      `/briefs/${encodeURIComponent(id)}`
    );
    if (raw && typeof raw === 'object' && 'brief' in raw) {
      const detail = raw as unknown as BriefDetailResponse;
      return {
        brief: detail.brief,
        canonical_asset: detail.canonical_asset ?? detail.brief.canonical_asset ?? null,
        variants: Array.isArray(detail.variants) ? detail.variants : [],
      };
    }
    const brief = raw as unknown as Brief;
    return {
      brief,
      canonical_asset: brief.canonical_asset ?? null,
      variants: unwrapArray<AccountVariant>(raw, 'variants', 'account_variants'),
    };
  },

  approveCanonical(
    id: string,
    payload: ApproveCanonicalRequest
  ): Promise<BriefDetailResponse | Brief> {
    return requestJson(`/briefs/${encodeURIComponent(id)}/canonical/approve`, {
      method: 'POST',
      body: JSON.stringify(payload),
    });
  },

  async listReviewQueue(): Promise<AccountVariant[]> {
    const res = await requestJson<unknown>('/review-queue');
    return unwrapArray<AccountVariant>(res, 'items', 'variants', 'review_queue');
  },

  updateVariant(
    id: string,
    payload: UpdateVariantRequest
  ): Promise<AccountVariant> {
    return requestJson<AccountVariant>(`/variants/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(payload),
    });
  },

  approveVariant(
    id: string,
    payload?: ApproveVariantRequest
  ): Promise<DraftDelivery | Record<string, unknown>> {
    return requestJson(`/variants/${encodeURIComponent(id)}/approve`, {
      method: 'POST',
      body: JSON.stringify(payload ?? {}),
    });
  },

  rejectVariant(
    id: string,
    payload?: RejectVariantRequest
  ): Promise<AccountVariant | Record<string, unknown>> {
    return requestJson(`/variants/${encodeURIComponent(id)}/reject`, {
      method: 'POST',
      body: JSON.stringify(payload ?? {}),
    });
  },

  async listDeliveries(): Promise<DraftDelivery[]> {
    const res = await requestJson<unknown>('/deliveries');
    return unwrapArray<DraftDelivery>(res, 'deliveries', 'items');
  },

  reconcileDelivery(
    id: string,
    payload?: ReconcileDeliveryRequest
  ): Promise<DraftDelivery | Record<string, unknown>> {
    return requestJson(`/deliveries/${encodeURIComponent(id)}/reconcile`, {
      method: 'POST',
      body: JSON.stringify(payload ?? {}),
    });
  },

  triggerSchedulerTick(): Promise<Record<string, unknown>> {
    return requestJson('/scheduler/tick', {
      method: 'POST',
      body: JSON.stringify({}),
    });
  },

  async listAuditEvents(): Promise<AuditEvent[]> {
    const res = await requestJson<unknown>('/audit-events');
    return unwrapArray<AuditEvent>(res, 'events', 'audit_events', 'items');
  },

  mediaUrl(renditionId: string, filename: string): string {
    const rawPath = `/api/v1/media/${encodeURIComponent(renditionId)}/${encodeURIComponent(filename)}`;
    return resolveMediaOriginUrl(rawPath);
  },

  resolveImageUrl(rawUrl: string): string {
    return resolveMediaOriginUrl(rawUrl);
  },
};

export function formatError(err: unknown): string {
  if (err instanceof ApiClientError) {
    return `[${err.code}] ${err.message}`;
  }
  if (err instanceof Error) {
    return err.message;
  }
  return String(err);
}
