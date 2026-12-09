import type {
  AccountVariant,
  ApiErrorBody,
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
  DraftDelivery,
  HealthResponse,
  Persona,
  ProhibitedRule,
  ProxyEndpoint,
  ReconcileDeliveryRequest,
  RejectVariantRequest,
  UpdatePersonaRequest,
  UpdateVariantRequest,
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

const API_BASE = '/api/v1';

async function requestJson<T>(
  path: string,
  init?: RequestInit
): Promise<T> {
  const response = await fetch(`${API_BASE}${path}`, {
    ...init,
    headers: {
      'Content-Type': 'application/json',
      ...(init?.headers ?? {}),
    },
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
      errBody?.message ?? (text || `Request failed with HTTP ${response.status}`)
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
    return `${API_BASE}/media/${encodeURIComponent(renditionId)}/${encodeURIComponent(filename)}`;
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
