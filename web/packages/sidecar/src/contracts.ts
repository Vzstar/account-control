import type {
  AdapterPack,
  BrowserDraftPayload,
  BrowserOperation,
  BrowserProxyConfig,
  BrowserRunnerRequest,
  BrowserRunnerResponse,
  CanaryChecks,
  ExecutionBackend,
  ProxyScheme,
  RunnerErrorCode,
} from '@account-control/shared-types';
import { resolveAdapterPack } from './adapterPack.js';

export type ParseResult<T> =
  | { ok: true; value: T }
  | { ok: false; message: string };

export type TransportType = 'dom' | 'hybrid_fetch';

export interface NormalizedBrowserRequest extends BrowserRunnerRequest {
  execution_backend: ExecutionBackend;
  transport: TransportType;
  adapter_pack: AdapterPack;
  headless?: boolean | null;
}

const VALID_OPERATIONS: readonly BrowserOperation[] = [
  'verify_session',
  'upload_and_save_draft',
  'reconcile_draft',
  'open_interactive_session',
  'environment_preflight',
];

const VALID_BACKENDS: readonly ExecutionBackend[] = [
  'builtin_browser',
  'adspower',
  'bitbrowser',
];

const VALID_TRANSPORTS: readonly TransportType[] = ['dom', 'hybrid_fetch'];
const VALID_PROXY_SCHEMES: readonly ProxyScheme[] = ['http', 'socks5'];

const DEFAULT_BASE_URL = 'https://creator.xiaohongshu.com';

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === 'string' && value.trim().length > 0;
}

function parseHttpUrl(value: unknown, fieldName: string): ParseResult<string> {
  if (!isNonEmptyString(value)) {
    return { ok: false, message: `${fieldName} must be a non-empty http/https URL` };
  }
  const trimmed = value.trim();
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
      return { ok: false, message: `${fieldName} must use http or https scheme` };
    }
    if (!parsed.host) {
      return { ok: false, message: `${fieldName} must include a valid host` };
    }
    return { ok: true, value: trimmed };
  } catch {
    return { ok: false, message: `${fieldName} must be a valid http or https URL` };
  }
}

function parseOptionalString(value: unknown, fieldName: string): ParseResult<string | null> {
  if (value === undefined || value === null) {
    return { ok: true, value: null };
  }
  if (typeof value !== 'string') {
    return { ok: false, message: `${fieldName} must be a string or null` };
  }
  const trimmed = value.trim();
  return { ok: true, value: trimmed.length > 0 ? trimmed : null };
}

function parseProxy(raw: unknown): ParseResult<BrowserProxyConfig | null> {
  if (raw === undefined || raw === null) {
    return { ok: true, value: null };
  }
  if (!isRecord(raw)) {
    return { ok: false, message: 'proxy must be an object or null' };
  }
  if (
    typeof raw.scheme !== 'string' ||
    !(VALID_PROXY_SCHEMES as readonly string[]).includes(raw.scheme)
  ) {
    return { ok: false, message: 'proxy.scheme must be "http" or "socks5"' };
  }
  if (!isNonEmptyString(raw.host)) {
    return { ok: false, message: 'proxy.host must be non-empty' };
  }
  if (
    typeof raw.port !== 'number' ||
    !Number.isInteger(raw.port) ||
    raw.port < 1 ||
    raw.port > 65535
  ) {
    return { ok: false, message: 'proxy.port must be an integer between 1 and 65535' };
  }
  const username = parseOptionalString(raw.username, 'proxy.username');
  if (!username.ok) return username;
  const password = parseOptionalString(raw.password, 'proxy.password');
  if (!password.ok) return password;

  return {
    ok: true,
    value: {
      scheme: raw.scheme as ProxyScheme,
      host: raw.host.trim(),
      port: raw.port,
      username: username.value,
      password: password.value,
    },
  };
}

function parseDraftPayload(raw: unknown): ParseResult<BrowserDraftPayload | null> {
  if (raw === undefined || raw === null) {
    return { ok: true, value: null };
  }
  if (!isRecord(raw)) {
    return { ok: false, message: 'payload must be an object or null' };
  }
  if (!isNonEmptyString(raw.idempotency_key)) {
    return { ok: false, message: 'payload.idempotency_key must be non-empty' };
  }
  if (!isNonEmptyString(raw.title)) {
    return { ok: false, message: 'payload.title must be non-empty' };
  }
  const bodyRaw = raw.body ?? '';
  if (typeof bodyRaw !== 'string') {
    return { ok: false, message: 'payload.body must be a string' };
  }
  const hashtagsRaw = raw.hashtags ?? [];
  if (!Array.isArray(hashtagsRaw) || !hashtagsRaw.every((t) => typeof t === 'string')) {
    return { ok: false, message: 'payload.hashtags must be an array of strings' };
  }
  const imagePathsRaw = raw.image_paths ?? [];
  if (!Array.isArray(imagePathsRaw) || !imagePathsRaw.every((p) => typeof p === 'string')) {
    return { ok: false, message: 'payload.image_paths must be an array of strings' };
  }
  const aiDisclosureRaw = raw.ai_disclosure_enabled ?? true;
  if (typeof aiDisclosureRaw !== 'boolean') {
    return { ok: false, message: 'payload.ai_disclosure_enabled must be a boolean' };
  }

  return {
    ok: true,
    value: {
      idempotency_key: raw.idempotency_key.trim(),
      title: raw.title.trim(),
      body: bodyRaw,
      hashtags: hashtagsRaw,
      image_paths: imagePathsRaw,
      ai_disclosure_enabled: aiDisclosureRaw,
    },
  };
}

export function parseBrowserRunnerRequest(raw: unknown): ParseResult<NormalizedBrowserRequest> {
  if (!isRecord(raw)) {
    return { ok: false, message: 'Request payload must be a JSON object' };
  }

  if (
    typeof raw.operation !== 'string' ||
    !(VALID_OPERATIONS as readonly string[]).includes(raw.operation)
  ) {
    return {
      ok: false,
      message: `operation must be one of: ${VALID_OPERATIONS.join(', ')}`,
    };
  }
  const operation = raw.operation as BrowserOperation;

  if (!isNonEmptyString(raw.account_id)) {
    return { ok: false, message: 'account_id must be a non-empty string' };
  }

  const platform = raw.platform ?? 'xiaohongshu';
  if (platform !== 'xiaohongshu') {
    return {
      ok: false,
      message: `Unsupported platform "${String(platform)}"; expected "xiaohongshu"`,
    };
  }

  const backendRaw = raw.execution_backend ?? 'builtin_browser';
  if (
    typeof backendRaw !== 'string' ||
    !(VALID_BACKENDS as readonly string[]).includes(backendRaw)
  ) {
    return {
      ok: false,
      message: `execution_backend must be one of: ${VALID_BACKENDS.join(', ')}`,
    };
  }
  const executionBackend = backendRaw as ExecutionBackend;

  const externalProfileId = parseOptionalString(raw.external_profile_id, 'external_profile_id');
  if (!externalProfileId.ok) return externalProfileId;

  let backendApiUrl: string | null = null;
  if (raw.backend_api_url !== undefined && raw.backend_api_url !== null && raw.backend_api_url !== '') {
    const parsedApiUrl = parseHttpUrl(raw.backend_api_url, 'backend_api_url');
    if (!parsedApiUrl.ok) return parsedApiUrl;
    backendApiUrl = parsedApiUrl.value.replace(/\/+$/, '');
  }

  const browserExecutablePath = parseOptionalString(
    raw.browser_executable_path,
    'browser_executable_path'
  );
  if (!browserExecutablePath.ok) return browserExecutablePath;

  const engineRaw = raw.engine ?? 'playwright';
  if (typeof engineRaw !== 'string' || engineRaw.trim().length === 0) {
    return { ok: false, message: 'engine must be a non-empty string' };
  }

  const transportRaw = raw.transport ?? 'dom';
  if (
    typeof transportRaw !== 'string' ||
    !(VALID_TRANSPORTS as readonly string[]).includes(transportRaw)
  ) {
    return {
      ok: false,
      message: `transport must be one of: ${VALID_TRANSPORTS.join(', ')}`,
    };
  }
  const transport = transportRaw as TransportType;

  const baseUrlRaw = raw.base_url ?? DEFAULT_BASE_URL;
  const parsedBaseUrl = parseHttpUrl(baseUrlRaw, 'base_url');
  if (!parsedBaseUrl.ok) return parsedBaseUrl;
  const baseUrl = parsedBaseUrl.value.replace(/\/+$/, '');

  const proxy = parseProxy(raw.proxy);
  if (!proxy.ok) return proxy;

  let storageState: Record<string, unknown> | null = null;
  if (raw.storage_state !== undefined && raw.storage_state !== null) {
    if (!isRecord(raw.storage_state)) {
      return { ok: false, message: 'storage_state must be an object or null' };
    }
    storageState = raw.storage_state;
  }

  const payload = parseDraftPayload(raw.payload);
  if (!payload.ok) return payload;

  if (operation === 'upload_and_save_draft') {
    if (!payload.value) {
      return { ok: false, message: 'payload is required for upload_and_save_draft' };
    }
    if (payload.value.image_paths.length === 0) {
      return { ok: false, message: 'payload.image_paths must contain at least one image' };
    }
  } else if (operation === 'reconcile_draft') {
    if (!payload.value) {
      return { ok: false, message: 'payload is required for reconcile_draft' };
    }
  }

  let egressProbeUrl: string | null = null;
  if (
    raw.egress_probe_url !== undefined &&
    raw.egress_probe_url !== null &&
    raw.egress_probe_url !== ''
  ) {
    const parsedProbe = parseHttpUrl(raw.egress_probe_url, 'egress_probe_url');
    if (!parsedProbe.ok) return parsedProbe;
    egressProbeUrl = parsedProbe.value;
  }

  let timeoutMs: number | null = null;
  if (raw.timeout_ms !== undefined && raw.timeout_ms !== null) {
    if (
      typeof raw.timeout_ms !== 'number' ||
      !Number.isInteger(raw.timeout_ms) ||
      raw.timeout_ms < 500 ||
      raw.timeout_ms > 600_000
    ) {
      return { ok: false, message: 'timeout_ms must be an integer between 500 and 600000' };
    }
    timeoutMs = raw.timeout_ms;
  }

  let headless: boolean | null = null;
  if (raw.headless !== undefined && raw.headless !== null) {
    if (typeof raw.headless !== 'boolean') {
      return { ok: false, message: 'headless must be a boolean or null' };
    }
    headless = raw.headless;
  }

  let adapterPackRaw: Partial<AdapterPack> | null = null;
  if (raw.adapter_pack !== undefined && raw.adapter_pack !== null) {
    if (!isRecord(raw.adapter_pack)) {
      return { ok: false, message: 'adapter_pack must be an object or null' };
    }
    adapterPackRaw = raw.adapter_pack as Partial<AdapterPack>;
  }

  return {
    ok: true,
    value: {
      operation,
      account_id: raw.account_id.trim(),
      platform: 'xiaohongshu',
      execution_backend: executionBackend,
      external_profile_id: externalProfileId.value,
      backend_api_url: backendApiUrl,
      browser_executable_path: browserExecutablePath.value,
      engine: engineRaw.trim(),
      transport,
      base_url: baseUrl,
      proxy: proxy.value,
      storage_state: storageState,
      payload: payload.value,
      adapter_pack: resolveAdapterPack(adapterPackRaw),
      egress_probe_url: egressProbeUrl,
      timeout_ms: timeoutMs,
      headless,
    },
  };
}

export function makeFailureResponse(
  code: RunnerErrorCode,
  message: string,
  options?: {
    screenshot_path?: string | null;
    canary_checks?: CanaryChecks | null;
    updated_storage_state?: Record<string, unknown> | null;
  }
): BrowserRunnerResponse {
  return {
    ok: false,
    updated_storage_state: options?.updated_storage_state ?? null,
    remote_draft_id: null,
    reconcile_status: null,
    canary_checks: options?.canary_checks ?? null,
    preflight_probe: null,
    error: {
      code,
      message,
      screenshot_path: options?.screenshot_path ?? null,
    },
  };
}
