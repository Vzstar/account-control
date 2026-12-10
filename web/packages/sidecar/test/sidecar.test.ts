import { spawn } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import type {
  AdapterPack,
  BrowserRunnerResponse,
  CardRenderRequest,
  CardRenderResponse,
} from '@account-control/shared-types';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';
import {
  DEFAULT_XHS_ADAPTER_PACK,
  classifyApiPayload,
  classifyPageSignals,
  connectOverCdpSession,
  executeBrowserRequest,
  parseBrowserRunnerRequest,
  resolveAdapterPack,
} from '../src/index.js';
import { MockAntidetectServer } from './mockAntidetectServer.js';
import {
  MockXhsCreatorServer,
  VALID_SESSION_TOKEN,
  makeValidStorageState,
} from './mockXhsServer.js';

const PACKAGE_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const BUNDLE_CLI_PATH = join(PACKAGE_ROOT, 'dist', 'sidecar.cjs');

const TINY_PNG_B64 =
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=';

let tempRoot = '';
let sampleImages: string[] = [];
let mockXhs: MockXhsCreatorServer;
let mockAntidetect: MockAntidetectServer;

async function invokeSidecarCli<T>(
  subcommand: 'card-render' | 'browser',
  input: string | object,
  options?: { prependBom?: boolean; env?: NodeJS.ProcessEnv }
): Promise<T> {
  const payload = typeof input === 'string' ? input : JSON.stringify(input);
  const stdinText = options?.prependBom ? `\uFEFF${payload}` : payload;

  const { status, stdout, stderr } = await new Promise<{
    status: number | null;
    stdout: string;
    stderr: string;
  }>((resolvePromise, rejectPromise) => {
    const child = spawn(process.execPath, [BUNDLE_CLI_PATH, subcommand], {
      stdio: ['pipe', 'pipe', 'pipe'],
      env: options?.env ? { ...process.env, ...options.env } : process.env,
    });
    const outChunks: Buffer[] = [];
    const errChunks: Buffer[] = [];
    const timer = setTimeout(() => {
      child.kill();
      rejectPromise(new Error(`sidecar CLI timed out after 45s`));
    }, 45_000);

    child.stdout.on('data', (chunk: Buffer) => outChunks.push(chunk));
    child.stderr.on('data', (chunk: Buffer) => errChunks.push(chunk));
    child.once('error', (err) => {
      clearTimeout(timer);
      rejectPromise(err);
    });
    child.once('close', (code) => {
      clearTimeout(timer);
      resolvePromise({
        status: code,
        stdout: Buffer.concat(outChunks).toString('utf8'),
        stderr: Buffer.concat(errChunks).toString('utf8'),
      });
    });

    child.stdin.write(stdinText, 'utf8');
    child.stdin.end();
  });

  expect(status, `stderr=${stderr}`).toBe(0);
  const trimmed = stdout.trim();
  expect(trimmed.length, `empty stdout; stderr=${stderr}`).toBeGreaterThan(0);
  return JSON.parse(trimmed) as T;
}

async function runBrowser(raw: Record<string, unknown>): Promise<BrowserRunnerResponse> {
  const parsed = parseBrowserRunnerRequest(raw);
  if (!parsed.ok) {
    throw new Error(`Invalid test request: ${parsed.message}`);
  }
  return executeBrowserRequest(parsed.value);
}

beforeAll(async () => {
  tempRoot = mkdtempSync(join(tmpdir(), 'xhs-sidecar-test-'));
  sampleImages = [1, 2].map((idx) => {
    const filePath = join(tempRoot, `card-0${idx}.png`);
    writeFileSync(filePath, Buffer.from(TINY_PNG_B64, 'base64'));
    return filePath;
  });

  mockXhs = new MockXhsCreatorServer();
  await mockXhs.start();

  mockAntidetect = new MockAntidetectServer();
  await mockAntidetect.start();
  await mockAntidetect.seedSessionCookie(mockXhs.baseUrl, VALID_SESSION_TOKEN);
});

afterAll(async () => {
  if (mockAntidetect) {
    await mockAntidetect.stop();
  }
  if (mockXhs) {
    await mockXhs.stop();
  }
  if (tempRoot && existsSync(tempRoot)) {
    rmSync(tempRoot, { recursive: true, force: true });
  }
});

beforeEach(() => {
  mockXhs.reset();
});

describe('declarative AdapterPack runtime and request parsing', () => {
  it('merges declarative overrides and classifies API/page error signatures', () => {
    const pack = resolveAdapterPack({
      version: '2026.05.1',
      error_signatures: {
        ...DEFAULT_XHS_ADAPTER_PACK.error_signatures,
        captcha_api_codes: [999461],
      },
    });
    expect(pack.version).toBe('2026.05.1');
    expect(classifyApiPayload(200, { code: 999461, msg: 'ok' }, pack)).toBe('captcha_required');
    expect(classifyApiPayload(401, { code: -100, msg: '登录已过期' }, pack)).toBe('auth_expired');
    expect(classifyApiPayload(403, { code: 300012, msg: '账号异常' }, pack)).toBe('account_risk');
    expect(
      classifyPageSignals(
        {
          url: 'https://creator.xiaohongshu.com/publish',
          httpStatus: 200,
          bodyText: '请完成安全验证后继续操作',
          matchedChallengeCode: null,
        },
        pack
      )
    ).toBe('captcha_required');
  });

  it('rejects malformed requests with structured validation errors', () => {
    const bad = parseBrowserRunnerRequest({
      operation: 'upload_and_save_draft',
      account_id: randomUUID(),
      platform: 'xiaohongshu',
      engine: 'playwright',
      transport: 'dom',
      base_url: 'http://127.0.0.1:8080',
      proxy: null,
      storage_state: null,
      payload: {
        idempotency_key: 'k1',
        title: 't1',
        body: '',
        hashtags: [],
        image_paths: [],
        ai_disclosure_enabled: true,
      },
    });
    expect(bad.ok).toBe(false);
  });
});

describe('migrated Xiaohongshu browser operations (builtin_browser)', () => {
  it('verifies session, detects selector_broken, and recovers via declarative fallback & custom AdapterPack', async () => {
    const storageState = makeValidStorageState(mockXhs.baseUrl);

    const passing = await runBrowser({
      operation: 'verify_session',
      account_id: randomUUID(),
      platform: 'xiaohongshu',
      execution_backend: 'builtin_browser',
      engine: 'playwright',
      transport: 'dom',
      base_url: mockXhs.baseUrl,
      proxy: null,
      storage_state: storageState,
    });
    expect(passing.ok).toBe(true);
    expect(passing.error).toBeNull();
    expect(passing.canary_checks?.session_valid).toBe(true);
    expect(passing.canary_checks?.dom_selectors_ok).toBe(true);
    expect(passing.canary_checks?.api_reachable).toBe(true);
    const cookies = (passing.updated_storage_state?.cookies ?? []) as Array<{ name: string }>;
    expect(cookies.some((c) => c.name === 'xhs_session_refreshed')).toBe(true);

    mockXhs.reset({ mode: 'selector_broken' });
    const broken = await runBrowser({
      operation: 'verify_session',
      account_id: randomUUID(),
      platform: 'xiaohongshu',
      execution_backend: 'builtin_browser',
      engine: 'playwright',
      transport: 'dom',
      base_url: mockXhs.baseUrl,
      proxy: null,
      storage_state: storageState,
    });
    expect(broken.ok).toBe(false);
    expect(broken.error?.code).toBe('selector_broken');
    expect(broken.canary_checks?.session_valid).toBe(true);
    expect(broken.canary_checks?.dom_selectors_ok).toBe(false);

    // Fallback selectors from DEFAULT_XHS_ADAPTER_PACK recover without primary data-testid
    mockXhs.reset({ mode: 'alternate_selectors' });
    const fallbackOk = await runBrowser({
      operation: 'verify_session',
      account_id: randomUUID(),
      platform: 'xiaohongshu',
      execution_backend: 'builtin_browser',
      engine: 'playwright',
      transport: 'dom',
      base_url: mockXhs.baseUrl,
      proxy: null,
      storage_state: storageState,
    });
    expect(fallbackOk.ok).toBe(true);
    expect(fallbackOk.canary_checks?.dom_selectors_ok).toBe(true);

    // Custom AdapterPack recovers new V2 DOM without code changes
    mockXhs.reset({ mode: 'custom_adapter_selectors' });
    const v2FailWithDefault = await runBrowser({
      operation: 'verify_session',
      account_id: randomUUID(),
      platform: 'xiaohongshu',
      execution_backend: 'builtin_browser',
      engine: 'playwright',
      transport: 'dom',
      base_url: mockXhs.baseUrl,
      proxy: null,
      storage_state: storageState,
    });
    expect(v2FailWithDefault.ok).toBe(false);
    expect(v2FailWithDefault.error?.code).toBe('selector_broken');

    const v2Pack: AdapterPack = {
      ...DEFAULT_XHS_ADAPTER_PACK,
      version: '2026.06.0-v2',
      required_selectors: {
        upload_input: ["input[data-v2='upload']"],
        title_input: ["input[data-v2='title']"],
        body_editor: ["textarea[data-v2='body']"],
        ai_disclosure: ["input[data-v2='ai']"],
        save_draft_button: ["button[data-v2='save']"],
      },
      optional_selectors: {
        ...DEFAULT_XHS_ADAPTER_PACK.optional_selectors,
        uploaded_image_item: ["[data-v2='uploaded']"],
      },
    };
    const v2Recover = await runBrowser({
      operation: 'verify_session',
      account_id: randomUUID(),
      platform: 'xiaohongshu',
      execution_backend: 'builtin_browser',
      engine: 'playwright',
      transport: 'dom',
      base_url: mockXhs.baseUrl,
      proxy: null,
      storage_state: storageState,
      adapter_pack: v2Pack,
    });
    expect(v2Recover.ok).toBe(true);
    expect(v2Recover.canary_checks?.dom_selectors_ok).toBe(true);
  });

  it.each(['dom', 'hybrid_fetch'] as const)(
    'uploads and saves draft cleanly via %s transport',
    async (transport) => {
      const storageState = makeValidStorageState(mockXhs.baseUrl);
      const idemKey = `acct_1:rend_${transport}:v1`;
      const title = `小红书效率清单-${transport}`;

      const resp = await runBrowser({
        operation: 'upload_and_save_draft',
        account_id: randomUUID(),
        platform: 'xiaohongshu',
        execution_backend: 'builtin_browser',
        engine: 'playwright',
        transport,
        base_url: mockXhs.baseUrl,
        proxy: null,
        storage_state: storageState,
        payload: {
          idempotency_key: idemKey,
          title,
          body: '这是一条真实浏览器提交的草稿正文。',
          hashtags: ['效率工具', 'AI工作流'],
          image_paths: sampleImages,
          ai_disclosure_enabled: true,
        },
      });

      expect(resp.ok).toBe(true);
      expect(resp.error).toBeNull();
      expect(resp.remote_draft_id).toMatch(/^xhs_draft_/);
      expect(resp.updated_storage_state).not.toBeNull();

      expect(mockXhs.drafts).toHaveLength(1);
      const saved = mockXhs.drafts[0]!;
      expect(saved.draft_id).toBe(resp.remote_draft_id);
      expect(saved.idempotency_key).toBe(idemKey);
      expect(saved.title).toBe(title);
      expect(saved.ai_disclosure_enabled).toBe(true);
      expect(saved.save_as_draft).toBe(true);
      expect(saved.image_file_ids).toHaveLength(sampleImages.length);
    }
  );

  it('saves draft via fallback selectors when primary data-testid selectors are absent', async () => {
    mockXhs.reset({ mode: 'alternate_selectors' });
    const resp = await runBrowser({
      operation: 'upload_and_save_draft',
      account_id: randomUUID(),
      platform: 'xiaohongshu',
      execution_backend: 'builtin_browser',
      engine: 'playwright',
      transport: 'dom',
      base_url: mockXhs.baseUrl,
      proxy: null,
      storage_state: makeValidStorageState(mockXhs.baseUrl),
      payload: {
        idempotency_key: 'acct_alt:rend_1:v1',
        title: '备选选择器草稿测试',
        body: '通过备选选择器写入正文。',
        hashtags: ['备选恢复'],
        image_paths: sampleImages,
        ai_disclosure_enabled: true,
      },
    });
    expect(resp.ok).toBe(true);
    expect(resp.remote_draft_id).toMatch(/^xhs_draft_/);
    expect(mockXhs.drafts).toHaveLength(1);
    expect(mockXhs.drafts[0]?.idempotency_key).toBe('acct_alt:rend_1:v1');
    expect(mockXhs.drafts[0]?.body).toContain('#备选恢复');
  });

  it('classifies auth_expired, captcha_required, account_risk, and selector_broken accurately', async () => {
    const storageState = makeValidStorageState(mockXhs.baseUrl);
    for (const mode of [
      'auth_expired',
      'captcha_required',
      'account_risk',
      'selector_broken',
    ] as const) {
      mockXhs.reset({ mode });
      const resp = await runBrowser({
        operation: 'upload_and_save_draft',
        account_id: randomUUID(),
        platform: 'xiaohongshu',
        execution_backend: 'builtin_browser',
        engine: 'playwright',
        transport: 'dom',
        base_url: mockXhs.baseUrl,
        proxy: null,
        storage_state: storageState,
        payload: {
          idempotency_key: `acct_err:${mode}:v1`,
          title: '错误分类测试',
          body: '正文',
          hashtags: ['测试'],
          image_paths: sampleImages,
          ai_disclosure_enabled: true,
        },
      });
      expect(resp.ok, `mode=${mode}`).toBe(false);
      expect(resp.error?.code, `mode=${mode}`).toBe(mode);
    }
  });

  it.each(['dom', 'hybrid_fetch'] as const)(
    'returns submit_ambiguous on mid-submit drop (%s) and reconciles found afterwards',
    async (transport) => {
      const storageState = makeValidStorageState(mockXhs.baseUrl);
      const idemKey = `acct_1:rend_drop_${transport}:v1`;
      const title = `断连对账测试-${transport}`;

      mockXhs.reset({ mode: 'submit_drop', saveBeforeDrop: true });
      const uploadResp = await runBrowser({
        operation: 'upload_and_save_draft',
        account_id: randomUUID(),
        platform: 'xiaohongshu',
        execution_backend: 'builtin_browser',
        engine: 'playwright',
        transport,
        base_url: mockXhs.baseUrl,
        proxy: null,
        storage_state: storageState,
        payload: {
          idempotency_key: idemKey,
          title,
          body: '断连后应通过远端对账恢复，严禁盲重试',
          hashtags: ['对账'],
          image_paths: sampleImages,
          ai_disclosure_enabled: true,
        },
      });
      expect(uploadResp.ok).toBe(false);
      expect(uploadResp.error?.code).toBe('submit_ambiguous');

      mockXhs.config = { mode: 'normal' };
      const reconcileResp = await runBrowser({
        operation: 'reconcile_draft',
        account_id: randomUUID(),
        platform: 'xiaohongshu',
        execution_backend: 'builtin_browser',
        engine: 'playwright',
        transport,
        base_url: mockXhs.baseUrl,
        proxy: null,
        storage_state: storageState,
        payload: {
          idempotency_key: idemKey,
          title,
        },
      });
      expect(reconcileResp.ok).toBe(true);
      expect(reconcileResp.reconcile_status).toBe('found');
      expect(reconcileResp.remote_draft_id).toBe(mockXhs.drafts[0]?.draft_id);
    }
  );

  it('returns submit_ambiguous on submit timeout and handles absent, 500 indeterminate, and 404 DOM fallback', async () => {
    const storageState = makeValidStorageState(mockXhs.baseUrl);
    mockXhs.reset({ mode: 'submit_timeout', saveBeforeDrop: true, submitDelayMs: 3_000 });

    const timeoutResp = await runBrowser({
      operation: 'upload_and_save_draft',
      account_id: randomUUID(),
      platform: 'xiaohongshu',
      execution_backend: 'builtin_browser',
      engine: 'playwright',
      transport: 'hybrid_fetch',
      base_url: mockXhs.baseUrl,
      proxy: null,
      storage_state: storageState,
      timeout_ms: 1_200,
      payload: {
        idempotency_key: 'acct_1:rend_timeout:v1',
        title: '超时测试',
        body: '正文',
        hashtags: ['超时'],
        image_paths: sampleImages,
        ai_disclosure_enabled: true,
      },
    });
    expect(timeoutResp.ok).toBe(false);
    expect(timeoutResp.error?.code).toBe('submit_ambiguous');

    // 404 DOM fallback finds the saved draft from /new/note-manager DOM
    mockXhs.config = { mode: 'reconcile_404_dom' };
    const domFallbackResp = await runBrowser({
      operation: 'reconcile_draft',
      account_id: randomUUID(),
      platform: 'xiaohongshu',
      execution_backend: 'builtin_browser',
      engine: 'playwright',
      transport: 'dom',
      base_url: mockXhs.baseUrl,
      proxy: null,
      storage_state: storageState,
      payload: {
        idempotency_key: 'acct_1:rend_timeout:v1',
        title: '超时测试',
      },
    });
    expect(domFallbackResp.ok).toBe(true);
    expect(domFallbackResp.reconcile_status).toBe('found');
    expect(domFallbackResp.remote_draft_id).toBe(mockXhs.drafts[0]?.draft_id);

    // Absent
    mockXhs.reset({ mode: 'normal' });
    const absentResp = await runBrowser({
      operation: 'reconcile_draft',
      account_id: randomUUID(),
      platform: 'xiaohongshu',
      execution_backend: 'builtin_browser',
      engine: 'playwright',
      transport: 'dom',
      base_url: mockXhs.baseUrl,
      proxy: null,
      storage_state: storageState,
      payload: {
        idempotency_key: 'acct_1:missing:v1',
        title: '不存在的草稿',
      },
    });
    expect(absentResp.ok).toBe(true);
    expect(absentResp.reconcile_status).toBe('absent');
    expect(absentResp.remote_draft_id).toBeNull();

    // HTTP 500 -> indeterminate
    mockXhs.reset({ mode: 'reconcile_500' });
    const indetResp = await runBrowser({
      operation: 'reconcile_draft',
      account_id: randomUUID(),
      platform: 'xiaohongshu',
      execution_backend: 'builtin_browser',
      engine: 'playwright',
      transport: 'dom',
      base_url: mockXhs.baseUrl,
      proxy: null,
      storage_state: storageState,
      payload: {
        idempotency_key: 'acct_1:missing:v1',
        title: '不存在的草稿',
      },
    });
    expect(indetResp.ok).toBe(true);
    expect(indetResp.reconcile_status).toBe('indeterminate');
    expect(indetResp.remote_draft_id).toBeNull();
  });

  it('captures storage_state during open_interactive_session and enforces proxy', async () => {
    mockXhs.reset({ mode: 'normal', interactiveAutoLoginMs: 250 });
    const interactiveResp = await runBrowser({
      operation: 'open_interactive_session',
      account_id: randomUUID(),
      platform: 'xiaohongshu',
      execution_backend: 'builtin_browser',
      engine: 'playwright',
      transport: 'dom',
      base_url: mockXhs.baseUrl,
      proxy: null,
      storage_state: null,
      timeout_ms: 8_000,
      headless: true,
    });
    expect(interactiveResp.ok).toBe(true);
    const cookies = (interactiveResp.updated_storage_state?.cookies ?? []) as Array<{
      name: string;
      value: string;
    }>;
    expect(cookies.find((c) => c.name === 'xhs_session')?.value).toBe(VALID_SESSION_TOKEN);

    const proxyFail = await runBrowser({
      operation: 'verify_session',
      account_id: randomUUID(),
      platform: 'xiaohongshu',
      execution_backend: 'builtin_browser',
      engine: 'playwright',
      transport: 'dom',
      base_url: mockXhs.baseUrl,
      proxy: { scheme: 'http', host: '127.0.0.1', port: 1 },
      storage_state: makeValidStorageState(mockXhs.baseUrl),
      timeout_ms: 4_000,
    });
    expect(proxyFail.ok).toBe(false);
    expect(proxyFail.error?.code).toBe('transient_network');
  });
});

describe('environment_preflight probe', () => {
  function runEgressProbe(): Promise<BrowserRunnerResponse> {
    return runBrowser({
      operation: 'environment_preflight',
      account_id: randomUUID(),
      platform: 'xiaohongshu',
      execution_backend: 'builtin_browser',
      engine: 'playwright',
      transport: 'dom',
      base_url: mockXhs.baseUrl,
      egress_probe_url: `${mockXhs.baseUrl}/egress-probe`,
      proxy: null,
      storage_state: null,
    });
  }

  it('collects egress IP, latency, timezone, locale, webdriver, WebRTC IPs, and fingerprint hash', async () => {
    const resp = await runEgressProbe();

    expect(resp.ok).toBe(true);
    expect(resp.error).toBeNull();
    expect(resp.updated_storage_state).toBeNull();
    const probe = resp.preflight_probe;
    expect(probe).toBeDefined();
    expect(probe?.proxy_reachable).toBe(true);
    expect(probe?.proxy_error).toBeNull();
    expect(probe?.observed_egress_ip).toBe('203.0.113.42');
    expect(probe?.observed_geo_country).toBe('JP');
    expect(probe?.observed_geo_timezone).toBe('Asia/Tokyo');
    expect(probe?.datacenter_ip).toBe(false);
    expect(probe?.proxy_latency_ms).toBeGreaterThanOrEqual(1);
    expect(Number.isInteger(probe?.proxy_latency_ms)).toBe(true);
    expect(typeof probe?.browser_timezone).toBe('string');
    expect(probe?.browser_timezone?.length).toBeGreaterThan(0);
    expect(typeof probe?.browser_locale).toBe('string');
    expect(probe?.browser_locale?.length).toBeGreaterThan(0);
    expect(typeof probe?.webdriver_detected).toBe('boolean');
    expect(Array.isArray(probe?.webrtc_ips)).toBe(true);
    expect(probe?.fingerprint_hash).toMatch(/^[a-f0-9]{64}$/);
  });

  it.each([
    { name: 'empty response', payload: '', status: 200 },
    { name: 'HTML instead of an address', payload: '<html>Unavailable</html>', status: 200 },
    { name: 'missing address', payload: { countryCode: 'JP' }, status: 200 },
    { name: 'whitespace address', payload: { ip: ' \t ' }, status: 200 },
    { name: 'malformed IPv4', payload: { ip: '999.0.0.1' }, status: 200 },
    { name: 'malformed IPv6', payload: 'deadbeef', status: 200 },
    { name: 'scoped IPv6', payload: { ip: 'fe80::1%eth0' }, status: 200 },
    {
      name: 'failed response with query echo',
      payload: { status: 'fail', query: '203.0.113.42' },
      status: 200,
    },
    {
      name: 'false success flag with IP',
      payload: { success: false, ip: '203.0.113.42' },
      status: 200,
    },
    {
      name: 'false ok flag with IP',
      payload: { ok: false, ip: '203.0.113.42' },
      status: 200,
    },
    {
      name: 'error response with IP',
      payload: { error: { title: 'Unavailable' }, ip: '203.0.113.42' },
      status: 200,
    },
    {
      name: 'business error status with IP',
      payload: { status: 429, ip: '203.0.113.42' },
      status: 200,
    },
    { name: 'non-success HTTP status', payload: { ip: '203.0.113.42' }, status: 300 },
  ])('rejects $name from the configured probe', async ({ payload, status }) => {
    mockXhs.reset({ egressProbeStatus: status, egressProbePayload: payload });
    const resp = await runEgressProbe();

    expect(resp.ok).toBe(true);
    expect(resp.preflight_probe?.proxy_reachable).toBe(false);
    expect(resp.preflight_probe?.proxy_error).toBeTruthy();
    if (status !== 200) {
      expect(resp.preflight_probe?.proxy_error).toContain(`HTTP ${status}`);
    }
    expect(resp.preflight_probe?.observed_egress_ip).toBeNull();
    expect(resp.preflight_probe?.observed_geo_country).toBeNull();
    expect(resp.preflight_probe?.observed_geo_timezone).toBeNull();
    expect(resp.preflight_probe?.datacenter_ip).toBeNull();
  });

  it.each([
    { payload: ' 203.0.113.42 ', ip: '203.0.113.42' },
    { payload: ' 2001:DB8::42 ', ip: '2001:DB8::42' },
    { payload: { status: 'success', query: '2001:DB8::42' }, ip: '2001:DB8::42' },
  ])('accepts a valid probe address $ip', async ({ payload, ip }) => {
    mockXhs.reset({ egressProbePayload: payload });
    const resp = await runEgressProbe();

    expect(resp.preflight_probe?.proxy_reachable).toBe(true);
    expect(resp.preflight_probe?.proxy_error).toBeNull();
    expect(resp.preflight_probe?.observed_egress_ip).toBe(ip);
  });

  it('reports proxy_reachable=false with proxy_error when proxy or probe is unreachable', async () => {
    const resp = await runBrowser({
      operation: 'environment_preflight',
      account_id: randomUUID(),
      platform: 'xiaohongshu',
      execution_backend: 'builtin_browser',
      engine: 'playwright',
      transport: 'dom',
      base_url: mockXhs.baseUrl,
      egress_probe_url: `${mockXhs.baseUrl}/egress-probe`,
      proxy: { scheme: 'http', host: '127.0.0.1', port: 1 },
      storage_state: null,
      timeout_ms: 4_000,
    });

    expect(resp.ok).toBe(true);
    expect(resp.preflight_probe?.proxy_reachable).toBe(false);
    expect(resp.preflight_probe?.proxy_error).toBeTruthy();
    expect(resp.preflight_probe?.fingerprint_hash).toMatch(/^[a-f0-9]{64}$/);
  });
});

describe('external antidetect backends over real CDP (adspower & bitbrowser)', () => {
  it('discovers the browser WebSocket via an HTTP CDP endpoint', async () => {
    const host = new URL(mockAntidetect.cdpWsEndpoint).host;
    const session = await connectOverCdpSession(`http://${host}`, {
      backend: 'bitbrowser',
      timeoutMs: 10_000,
    });
    try {
      await session.page.goto(mockXhs.baseUrl);
      expect(session.page.url()).toBe(`${mockXhs.baseUrl}/`);
    } finally {
      await session.close();
    }
  });

  it('connects via AdsPower API + connectOverCDP, verifies session, saves draft, and keeps updated_storage_state null', async () => {
    const verifyResp = await runBrowser({
      operation: 'verify_session',
      account_id: randomUUID(),
      platform: 'xiaohongshu',
      execution_backend: 'adspower',
      external_profile_id: 'adspower-prof-01',
      backend_api_url: mockAntidetect.apiBaseUrl,
      engine: 'playwright',
      transport: 'dom',
      base_url: mockXhs.baseUrl,
      proxy: null,
      storage_state: null,
    });

    expect(verifyResp.ok).toBe(true);
    expect(verifyResp.canary_checks?.session_valid).toBe(true);
    expect(verifyResp.canary_checks?.dom_selectors_ok).toBe(true);
    expect(verifyResp.updated_storage_state).toBeNull();
    expect(mockAntidetect.adspowerStarts).toContain('adspower-prof-01');
    expect(mockAntidetect.adspowerStops).toContain('adspower-prof-01');

    const draftResp = await runBrowser({
      operation: 'upload_and_save_draft',
      account_id: randomUUID(),
      platform: 'xiaohongshu',
      execution_backend: 'adspower',
      external_profile_id: 'adspower-prof-01',
      backend_api_url: mockAntidetect.apiBaseUrl,
      engine: 'playwright',
      transport: 'dom',
      base_url: mockXhs.baseUrl,
      proxy: null,
      storage_state: null,
      payload: {
        idempotency_key: 'acct_adspower:rend_1:v1',
        title: 'AdsPower CDP 草稿测试',
        body: '外部指纹浏览器真实 CDP 投递正文',
        hashtags: ['AdsPower'],
        image_paths: sampleImages,
        ai_disclosure_enabled: true,
      },
    });
    expect(draftResp.ok).toBe(true);
    expect(draftResp.remote_draft_id).toMatch(/^xhs_draft_/);
    expect(draftResp.updated_storage_state).toBeNull();
    expect(mockXhs.drafts).toHaveLength(1);
    expect(mockXhs.drafts[0]?.title).toBe('AdsPower CDP 草稿测试');
  });

  it('discovers CDP from the BitBrowser API bare address, verifies session, and saves a draft', async () => {
    const verifyResp = await runBrowser({
      operation: 'verify_session',
      account_id: randomUUID(),
      platform: 'xiaohongshu',
      execution_backend: 'bitbrowser',
      external_profile_id: 'bit-win-02',
      backend_api_url: mockAntidetect.apiBaseUrl,
      engine: 'playwright',
      transport: 'hybrid_fetch',
      base_url: mockXhs.baseUrl,
      proxy: null,
      storage_state: null,
    });

    expect(verifyResp.ok).toBe(true);
    expect(verifyResp.canary_checks?.session_valid).toBe(true);
    expect(verifyResp.updated_storage_state).toBeNull();
    expect(mockAntidetect.bitbrowserOpens).toContain('bit-win-02');
    expect(mockAntidetect.bitbrowserCloses).toContain('bit-win-02');

    const draftResp = await runBrowser({
      operation: 'upload_and_save_draft',
      account_id: randomUUID(),
      platform: 'xiaohongshu',
      execution_backend: 'bitbrowser',
      external_profile_id: 'bit-win-02',
      backend_api_url: mockAntidetect.apiBaseUrl,
      engine: 'playwright',
      transport: 'hybrid_fetch',
      base_url: mockXhs.baseUrl,
      proxy: null,
      storage_state: null,
      payload: {
        idempotency_key: 'acct_bitbrowser:rend_1:v1',
        title: 'BitBrowser CDP 草稿测试',
        body: '比特浏览器共享 CDP 会话层投递正文',
        hashtags: ['BitBrowser'],
        image_paths: sampleImages,
        ai_disclosure_enabled: true,
      },
    });
    expect(draftResp.ok).toBe(true);
    expect(draftResp.remote_draft_id).toMatch(/^xhs_draft_/);
    expect(draftResp.updated_storage_state).toBeNull();
    expect(mockXhs.drafts).toHaveLength(1);
    expect(mockXhs.drafts[0]?.title).toBe('BitBrowser CDP 草稿测试');
  });
});

describe('browser_unavailable error handling', () => {
  it('returns browser_unavailable when browser_executable_path does not exist', async () => {
    const resp = await runBrowser({
      operation: 'verify_session',
      account_id: randomUUID(),
      platform: 'xiaohongshu',
      execution_backend: 'builtin_browser',
      browser_executable_path: join(tempRoot, 'missing-chrome.exe'),
      engine: 'playwright',
      transport: 'dom',
      base_url: mockXhs.baseUrl,
      proxy: null,
      storage_state: null,
    });
    expect(resp.ok).toBe(false);
    expect(resp.error?.code).toBe('browser_unavailable');
    expect(resp.error?.message).toContain('不存在');
  });

  it('returns browser_unavailable when AdsPower or BitBrowser local API port is closed', async () => {
    const adsFail = await runBrowser({
      operation: 'verify_session',
      account_id: randomUUID(),
      platform: 'xiaohongshu',
      execution_backend: 'adspower',
      external_profile_id: 'p1',
      backend_api_url: 'http://127.0.0.1:1',
      engine: 'playwright',
      transport: 'dom',
      base_url: mockXhs.baseUrl,
      proxy: null,
      storage_state: null,
      timeout_ms: 2_000,
    });
    expect(adsFail.ok).toBe(false);
    expect(adsFail.error?.code).toBe('browser_unavailable');
    expect(adsFail.error?.message).toContain('AdsPower');

    const bitFail = await runBrowser({
      operation: 'verify_session',
      account_id: randomUUID(),
      platform: 'xiaohongshu',
      execution_backend: 'bitbrowser',
      external_profile_id: 'b1',
      backend_api_url: 'http://127.0.0.1:1',
      engine: 'playwright',
      transport: 'dom',
      base_url: mockXhs.baseUrl,
      proxy: null,
      storage_state: null,
      timeout_ms: 2_000,
    });
    expect(bitFail.ok).toBe(false);
    expect(bitFail.error?.code).toBe('browser_unavailable');
    expect(bitFail.error?.message).toContain('BitBrowser');
  });
});

describe('compiled esbuild bundle CLI (dist/sidecar.cjs)', () => {
  it('executes card-render over stdin/stdout JSON (with UTF-8 BOM) and writes 1080x1440 PNGs', async () => {
    expect(existsSync(BUNDLE_CLI_PATH)).toBe(true);
    const outputDir = join(tempRoot, 'bundle-card-render');
    const req: CardRenderRequest = {
      rendition_id: 'rend-sidecar-001',
      platform: 'xiaohongshu',
      template_id: 'checklist',
      persona_style: {
        primary_color: '#1F2937',
        accent_color: '#E11D48',
        background_color: '#FFFDF9',
        badge_text: '统一 Sidecar',
      },
      cards: [
        {
          kind: 'cover',
          heading: '统一 Node Sidecar 卡片渲染验证',
          body: '验证 esbuild CJS 打包后 CJK 字体加载与 1080x1440 PNG 生成。',
          bullets: ['无系统字体扫描', '支持 UTF-8 BOM 输入'],
          footer: 'Account Control Sidecar',
        },
      ],
      output_dir: outputDir,
    };

    const resp = await invokeSidecarCli<CardRenderResponse>('card-render', req, {
      prependBom: true,
    });
    expect(resp.ok).toBe(true);
    expect(resp.error).toBeNull();
    expect(resp.rendered_files).toHaveLength(1);
    const card0 = resp.rendered_files[0]!;
    expect(card0.width).toBe(1080);
    expect(card0.height).toBe(1440);
    expect(card0.safe_zone_ok).toBe(true);
    expect(card0.overflow_detected).toBe(false);
    expect(existsSync(card0.path)).toBe(true);
    expect(readFileSync(card0.path).length).toBe(card0.bytes);
  });

  it('executes browser subcommand over stdin/stdout JSON and handles malformed JSON gracefully', async () => {
    expect(existsSync(BUNDLE_CLI_PATH)).toBe(true);

    const okResp = await invokeSidecarCli<BrowserRunnerResponse>(
      'browser',
      {
        operation: 'verify_session',
        account_id: randomUUID(),
        platform: 'xiaohongshu',
        execution_backend: 'builtin_browser',
        engine: 'playwright',
        transport: 'dom',
        base_url: mockXhs.baseUrl,
        proxy: null,
        storage_state: makeValidStorageState(mockXhs.baseUrl),
      },
      { prependBom: true }
    );
    expect(okResp.ok).toBe(true);
    expect(okResp.canary_checks?.session_valid).toBe(true);
    expect(okResp.canary_checks?.dom_selectors_ok).toBe(true);

    const badJsonResp = await invokeSidecarCli<BrowserRunnerResponse>('browser', '{not valid json');
    expect(badJsonResp.ok).toBe(false);
    expect(badJsonResp.error?.code).toBe('invalid_input');
  });
});
