import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, statSync } from 'node:fs';
import { isIP } from 'node:net';
import { tmpdir } from 'node:os';
import { basename, extname, join } from 'node:path';
import { performance } from 'node:perf_hooks';
import type {
  AdapterPack,
  BrowserDraftPayload,
  BrowserRunnerResponse,
  EnvironmentPreflightProbeOutput,
  RunnerErrorCode,
} from '@account-control/shared-types';
import type { Page, Request, Response, Route } from 'playwright-core';
import {
  classifyApiPayload,
  classifyPageSignals,
  findFirstMatchingLocator,
  findFirstMatchingLocatorGroup,
  resolveCreatorEndpoints,
  type CreatorEndpoints,
} from './adapterPack.js';
import {
  BrowserUnavailableError,
  openBackendSession,
  type BrowserSession,
} from './backends.js';
import { makeFailureResponse, type NormalizedBrowserRequest } from './contracts.js';

const DEFAULT_OPERATION_TIMEOUT_MS = 15_000;
const DEFAULT_INTERACTIVE_TIMEOUT_MS = 180_000;
const WEBRTC_GATHER_TIMEOUT_MS = 1_200;

interface BrowserFetchResult {
  ok: boolean;
  status: number;
  data: Record<string, unknown> | null;
  text: string;
  networkError: string | null;
  aborted: boolean;
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function resolveTimeoutMs(request: NormalizedBrowserRequest, defaultMs: number): number {
  if (request.timeout_ms !== null && request.timeout_ms !== undefined) {
    return request.timeout_ms;
  }
  const envKey =
    request.operation === 'open_interactive_session'
      ? 'XHS_RUNNER_INTERACTIVE_TIMEOUT_MS'
      : 'XHS_RUNNER_TIMEOUT_MS';
  const raw = process.env[envKey];
  if (raw) {
    const parsed = Number.parseInt(raw, 10);
    if (Number.isFinite(parsed) && parsed >= 500) {
      return parsed;
    }
  }
  return defaultMs;
}

function guessMimeType(filePath: string): string {
  switch (extname(filePath).toLowerCase()) {
    case '.jpg':
    case '.jpeg':
      return 'image/jpeg';
    case '.webp':
      return 'image/webp';
    case '.gif':
      return 'image/gif';
    case '.png':
    default:
      return 'image/png';
  }
}

async function captureErrorScreenshot(
  page: Page,
  request: NormalizedBrowserRequest,
  tag: string
): Promise<string | null> {
  try {
    const diagDir = join(tmpdir(), 'xhs_browser_runner_diagnostics');
    mkdirSync(diagDir, { recursive: true });
    const filename = `${request.account_id}_${request.operation}_${tag}_${Date.now()}.png`;
    const screenshotPath = join(diagDir, filename);
    await page.screenshot({ path: screenshotPath, fullPage: false });
    return screenshotPath;
  } catch {
    return null;
  }
}

async function safeStorageState(
  session: BrowserSession
): Promise<Record<string, unknown> | null> {
  if (session.isExternalAntidetect) {
    return null;
  }
  try {
    const state = await session.context.storageState();
    return state as unknown as Record<string, unknown>;
  } catch {
    return null;
  }
}

async function detectPageChallenge(
  page: Page,
  httpStatus: number | null,
  pack: AdapterPack
): Promise<RunnerErrorCode | null> {
  const checks: Array<[RunnerErrorCode, readonly string[]]> = [
    ['captcha_required', pack.challenge_selectors.captcha_required],
    ['account_risk', pack.challenge_selectors.account_risk],
    ['auth_expired', pack.challenge_selectors.auth_expired],
  ];

  let matchedCode: RunnerErrorCode | null = null;
  for (const [code, selectors] of checks) {
    const found = await findFirstMatchingLocator(page, selectors);
    if (found) {
      matchedCode = code;
      break;
    }
  }

  let bodyText = '';
  try {
    bodyText = await page.innerText('body', { timeout: 2_000 });
  } catch {
    bodyText = '';
  }

  return classifyPageSignals(
    {
      url: page.url(),
      httpStatus,
      bodyText,
      matchedChallengeCode: matchedCode,
    },
    pack
  );
}

async function browserFetchJson(
  page: Page,
  params: {
    url: string;
    method?: string;
    headers?: Record<string, string>;
    body?: Record<string, unknown> | null;
    timeoutMs?: number;
  }
): Promise<BrowserFetchResult> {
  const result = await page.evaluate(
    async (args: {
      url: string;
      method: string;
      headers: Record<string, string>;
      body: Record<string, unknown> | null;
      timeoutMs: number;
    }) => {
      const controller = new AbortController();
      const timer = setTimeout(() => controller.abort(), args.timeoutMs);
      try {
        const headers: Record<string, string> = { ...args.headers };
        const init: RequestInit = {
          method: args.method,
          credentials: 'include',
          headers,
          signal: controller.signal,
        };
        if (args.body !== null && args.body !== undefined) {
          headers['Content-Type'] = 'application/json';
          init.body = JSON.stringify(args.body);
        }
        const resp = await fetch(args.url, init);
        const text = await resp.text();
        let data: unknown = null;
        try {
          data = text ? JSON.parse(text) : null;
        } catch {
          data = null;
        }
        return {
          ok: resp.ok,
          status: resp.status,
          data,
          text,
          networkError: null as string | null,
          aborted: false,
        };
      } catch (err: unknown) {
        const message =
          err && typeof err === 'object' && 'message' in err
            ? String((err as { message?: unknown }).message)
            : String(err);
        const isAbort =
          err && typeof err === 'object' && 'name' in err
            ? (err as { name?: unknown }).name === 'AbortError'
            : false;
        return {
          ok: false,
          status: 0,
          data: null,
          text: '',
          networkError: message,
          aborted: isAbort,
        };
      } finally {
        clearTimeout(timer);
      }
    },
    {
      url: params.url,
      method: params.method ?? 'GET',
      headers: params.headers ?? {},
      body: params.body ?? null,
      timeoutMs: params.timeoutMs ?? 10_000,
    }
  );

  return {
    ok: result.ok,
    status: result.status,
    data: isRecord(result.data) ? result.data : null,
    text: result.text,
    networkError: result.networkError,
    aborted: result.aborted,
  };
}

async function checkRequiredPublishSelectors(
  page: Page,
  pack: AdapterPack,
  requireAiDisclosure: boolean
): Promise<string[]> {
  const requiredEntries: Array<[string, readonly string[]]> = [
    ['upload_input', pack.required_selectors.upload_input],
    ['title_input', pack.required_selectors.title_input],
    ['body_editor', pack.required_selectors.body_editor],
    ['ai_disclosure', pack.required_selectors.ai_disclosure],
    ['save_draft_button', pack.required_selectors.save_draft_button],
  ];

  const missing: string[] = [];
  for (const [name, selectors] of requiredEntries) {
    if (name === 'ai_disclosure' && !requireAiDisclosure) {
      continue;
    }
    const matched = await findFirstMatchingLocator(page, selectors);
    if (!matched) {
      missing.push(name);
    }
  }
  return missing;
}

async function navigateWithStatus(
  page: Page,
  url: string,
  timeoutMs: number
): Promise<{ status: number | null; errorCode: RunnerErrorCode | null; errorMessage: string | null }> {
  try {
    const response = await page.goto(url, { waitUntil: 'domcontentloaded', timeout: timeoutMs });
    return {
      status: response ? response.status() : null,
      errorCode: null,
      errorMessage: null,
    };
  } catch (err: unknown) {
    const detail = err instanceof Error ? err.message : String(err);
    return {
      status: null,
      errorCode: 'transient_network',
      errorMessage: `Navigation failed for ${url}: ${detail}`,
    };
  }
}

function isTimeoutError(err: unknown): boolean {
  if (!(err instanceof Error)) {
    return false;
  }
  return err.name === 'TimeoutError' || /timeout/i.test(err.message);
}

function formatBodyWithHashtags(payload: BrowserDraftPayload, hasHashtagInput: boolean): string {
  if (hasHashtagInput || payload.hashtags.length === 0) {
    return payload.body;
  }
  const tags = payload.hashtags
    .map((tag) => tag.trim())
    .filter((tag) => tag.length > 0)
    .map((tag) => (tag.startsWith('#') ? tag : `#${tag}`))
    .join(' ');
  if (!tags) {
    return payload.body;
  }
  return `${payload.body}\n\n${tags}`.trim();
}

function extractDraftIdFromPayload(data: Record<string, unknown> | null): string | null {
  if (!data) {
    return null;
  }
  const keys = ['draft_id', 'remote_draft_id', 'note_id', 'id'] as const;
  if (isRecord(data.data)) {
    for (const key of keys) {
      const val = data.data[key];
      if (typeof val === 'string' && val.trim().length > 0) {
        return val.trim();
      }
    }
  }
  for (const key of keys) {
    const val = data[key];
    if (typeof val === 'string' && val.trim().length > 0) {
      return val.trim();
    }
  }
  return null;
}

function matchDraftEntry(
  drafts: Array<Record<string, unknown>>,
  idempotencyKey: string,
  title: string
): string | null {
  for (const item of drafts) {
    const draftId = String(item.draft_id ?? item.id ?? '').trim();
    if (!draftId) {
      continue;
    }
    if (String(item.idempotency_key ?? '').trim() === idempotencyKey) {
      return draftId;
    }
  }
  for (const item of drafts) {
    const draftId = String(item.draft_id ?? item.id ?? '').trim();
    if (!draftId) {
      continue;
    }
    if (String(item.title ?? '').trim() === title) {
      return draftId;
    }
  }
  return null;
}

async function handleVerifySession(
  session: BrowserSession,
  request: NormalizedBrowserRequest,
  endpoints: CreatorEndpoints,
  timeoutMs: number
): Promise<BrowserRunnerResponse> {
  const { page } = session;
  const pack = request.adapter_pack;

  const nav = await navigateWithStatus(page, endpoints.publish_image_url, timeoutMs);
  if (nav.errorCode) {
    return makeFailureResponse(
      nav.errorCode,
      nav.errorMessage ?? 'Failed to load creator publish page',
      {
        canary_checks: {
          session_valid: false,
          dom_selectors_ok: false,
          api_reachable: false,
          details: nav.errorMessage ?? 'navigation error',
        },
      }
    );
  }

  const pageChallenge = await detectPageChallenge(page, nav.status, pack);
  if (pageChallenge) {
    const shot = await captureErrorScreenshot(page, request, pageChallenge);
    return makeFailureResponse(
      pageChallenge,
      `Creator backend reported ${pageChallenge} at ${page.url()}`,
      {
        screenshot_path: shot,
        canary_checks: {
          session_valid: false,
          dom_selectors_ok: false,
          api_reachable: nav.status !== null && nav.status < 500,
          details: `Page blocked with ${pageChallenge}`,
        },
      }
    );
  }

  const apiRes = await browserFetchJson(page, {
    url: endpoints.user_info_api,
    timeoutMs: Math.min(timeoutMs, 10_000),
  });
  if (apiRes.networkError) {
    return makeFailureResponse(
      'transient_network',
      `User info API unreachable: ${apiRes.networkError}`,
      {
        canary_checks: {
          session_valid: false,
          dom_selectors_ok: false,
          api_reachable: false,
          details: `API network error: ${apiRes.networkError}`,
        },
      }
    );
  }

  const apiChallenge = classifyApiPayload(apiRes.status, apiRes.data, pack);
  if (apiChallenge) {
    const shot = await captureErrorScreenshot(page, request, apiChallenge);
    return makeFailureResponse(
      apiChallenge,
      `Session verification rejected with ${apiChallenge} (HTTP ${apiRes.status})`,
      {
        screenshot_path: shot,
        canary_checks: {
          session_valid: false,
          dom_selectors_ok: false,
          api_reachable: true,
          details: `API returned ${apiChallenge} (HTTP ${apiRes.status})`,
        },
      }
    );
  }

  const apiOk =
    apiRes.status === 200 &&
    apiRes.data !== null &&
    (apiRes.data.code === 0 || apiRes.data.success === true);
  if (!apiOk) {
    return makeFailureResponse(
      'transient_network',
      `Unexpected user info API response (HTTP ${apiRes.status})`,
      {
        canary_checks: {
          session_valid: false,
          dom_selectors_ok: false,
          api_reachable: false,
          details: `Unexpected HTTP ${apiRes.status} from user info API`,
        },
      }
    );
  }

  const missingSelectors = await checkRequiredPublishSelectors(page, pack, true);
  if (missingSelectors.length > 0) {
    const shot = await captureErrorScreenshot(page, request, 'selector_broken');
    const detail = `Missing required creator DOM selectors: ${missingSelectors.join(', ')}`;
    return makeFailureResponse('selector_broken', detail, {
      screenshot_path: shot,
      canary_checks: {
        session_valid: true,
        dom_selectors_ok: false,
        api_reachable: true,
        details: detail,
      },
      updated_storage_state: await safeStorageState(session),
    });
  }

  return {
    ok: true,
    updated_storage_state: await safeStorageState(session),
    remote_draft_id: null,
    reconcile_status: null,
    canary_checks: {
      session_valid: true,
      dom_selectors_ok: true,
      api_reachable: true,
      details: 'Session, creator API, and publish DOM selectors verified',
    },
    preflight_probe: null,
    error: null,
  };
}

async function uploadAndSaveViaDom(
  session: BrowserSession,
  request: NormalizedBrowserRequest,
  payload: BrowserDraftPayload,
  endpoints: CreatorEndpoints,
  timeoutMs: number
): Promise<BrowserRunnerResponse> {
  const { page } = session;
  const pack = request.adapter_pack;

  const missing = await checkRequiredPublishSelectors(page, pack, payload.ai_disclosure_enabled);
  if (missing.length > 0) {
    const shot = await captureErrorScreenshot(page, request, 'selector_broken');
    return makeFailureResponse(
      'selector_broken',
      `Missing required publish DOM selectors: ${missing.join(', ')}`,
      { screenshot_path: shot }
    );
  }

  try {
    const uploadInput = await findFirstMatchingLocator(page, pack.required_selectors.upload_input);
    if (!uploadInput) {
      const shot = await captureErrorScreenshot(page, request, 'selector_broken');
      return makeFailureResponse('selector_broken', 'Missing upload_input selector', {
        screenshot_path: shot,
      });
    }
    await uploadInput.locator.setInputFiles(payload.image_paths, { timeout: timeoutMs });

    const uploadDeadline = performance.now() + timeoutMs;
    while (performance.now() < uploadDeadline) {
      const uploadedGroup = await findFirstMatchingLocatorGroup(
        page,
        pack.optional_selectors.uploaded_image_item
      );
      if (uploadedGroup && uploadedGroup.count >= payload.image_paths.length) {
        break;
      }
      await sleep(50);
    }

    const titleInput = await findFirstMatchingLocator(page, pack.required_selectors.title_input);
    if (!titleInput) {
      const shot = await captureErrorScreenshot(page, request, 'selector_broken');
      return makeFailureResponse('selector_broken', 'Missing title_input selector', {
        screenshot_path: shot,
      });
    }
    await titleInput.locator.fill(payload.title, { timeout: timeoutMs });

    const hashtagInput = await findFirstMatchingLocator(
      page,
      pack.optional_selectors.hashtag_input
    );
    const hasHashtagInput = hashtagInput !== null;
    if (hashtagInput && payload.hashtags.length > 0) {
      await hashtagInput.locator.fill(payload.hashtags.join(' '), { timeout: timeoutMs });
    }

    const bodyText = formatBodyWithHashtags(payload, hasHashtagInput);
    const bodyEditor = await findFirstMatchingLocator(page, pack.required_selectors.body_editor);
    if (!bodyEditor) {
      const shot = await captureErrorScreenshot(page, request, 'selector_broken');
      return makeFailureResponse('selector_broken', 'Missing body_editor selector', {
        screenshot_path: shot,
      });
    }
    const tagName = await bodyEditor.locator.evaluate((el) => el.tagName.toLowerCase());
    if (tagName === 'textarea' || tagName === 'input') {
      await bodyEditor.locator.fill(bodyText, { timeout: timeoutMs });
    } else {
      await bodyEditor.locator.click({ timeout: timeoutMs });
      await bodyEditor.locator.fill(bodyText, { timeout: timeoutMs });
    }

    const aiToggle = await findFirstMatchingLocator(page, pack.required_selectors.ai_disclosure);
    if (aiToggle) {
      const isChecked = await aiToggle.locator.isChecked();
      if (payload.ai_disclosure_enabled !== isChecked) {
        await aiToggle.locator.setChecked(payload.ai_disclosure_enabled, { timeout: timeoutMs });
      }
    }

    const idemInput = await findFirstMatchingLocator(
      page,
      pack.optional_selectors.idempotency_input
    );
    if (idemInput) {
      const inputType = await idemInput.locator.getAttribute('type');
      if (inputType === 'hidden') {
        await idemInput.locator.evaluate((el, val) => {
          const input = el as HTMLInputElement;
          input.value = val;
          input.dispatchEvent(new Event('input', { bubbles: true }));
        }, payload.idempotency_key);
      } else {
        await idemInput.locator.fill(payload.idempotency_key, { timeout: timeoutMs });
      }
    }
  } catch (err: unknown) {
    const code: RunnerErrorCode = isTimeoutError(err) ? 'selector_broken' : 'transient_network';
    const shot = await captureErrorScreenshot(page, request, code);
    const detail = err instanceof Error ? err.message : String(err);
    return makeFailureResponse(
      code,
      code === 'selector_broken'
        ? `Timed out interacting with publish form before submit: ${detail}`
        : `Pre-submit form interaction failed: ${detail}`,
      { screenshot_path: shot }
    );
  }

  const saveBtn = await findFirstMatchingLocator(page, pack.required_selectors.save_draft_button);
  if (!saveBtn) {
    const shot = await captureErrorScreenshot(page, request, 'selector_broken');
    return makeFailureResponse('selector_broken', 'Missing save_draft_button selector', {
      screenshot_path: shot,
    });
  }

  const routePattern = `**${endpoints.save_draft_api_path}*`;
  const injectIdempotencyHeader = async (route: Route): Promise<void> => {
    const headers: Record<string, string> = { ...route.request().headers() };
    const hasKey = Object.keys(headers).some((k) => k.toLowerCase() === 'x-idempotency-key');
    if (!hasKey) {
      headers['x-idempotency-key'] = payload.idempotency_key;
    }
    await route.continue({ headers });
  };

  await page.route(routePattern, injectIdempotencyHeader);

  type SubmitOutcome =
    | { kind: 'response'; status: number; data: Record<string, unknown> | null }
    | { kind: 'failed'; reason: string }
    | { kind: 'timeout' };

  let resolveOutcome!: (outcome: SubmitOutcome) => void;
  let settled = false;
  const outcomePromise = new Promise<SubmitOutcome>((resolve) => {
    resolveOutcome = (outcome: SubmitOutcome) => {
      if (!settled) {
        settled = true;
        resolve(outcome);
      }
    };
  });

  const onResponse = (resp: Response): void => {
    if (
      resp.url().includes(endpoints.save_draft_api_path) &&
      resp.request().method().toUpperCase() === 'POST'
    ) {
      void (async () => {
        let parsed: Record<string, unknown> | null = null;
        try {
          const json: unknown = await resp.json();
          if (isRecord(json)) {
            parsed = json;
          }
        } catch {
          parsed = null;
        }
        resolveOutcome({ kind: 'response', status: resp.status(), data: parsed });
      })();
    }
  };

  const onRequestFailed = (req: Request): void => {
    if (
      req.url().includes(endpoints.save_draft_api_path) &&
      req.method().toUpperCase() === 'POST'
    ) {
      const failure = req.failure();
      resolveOutcome({
        kind: 'failed',
        reason: failure?.errorText ?? 'request failed',
      });
    }
  };

  page.on('response', onResponse);
  page.on('requestfailed', onRequestFailed);

  let timer: ReturnType<typeof setTimeout> | null = null;
  try {
    await saveBtn.locator.click({ timeout: timeoutMs });

    timer = setTimeout(() => {
      resolveOutcome({ kind: 'timeout' });
    }, timeoutMs);

    const outcome = await outcomePromise;
    if (outcome.kind === 'timeout') {
      const shot = await captureErrorScreenshot(page, request, 'submit_ambiguous');
      return makeFailureResponse(
        'submit_ambiguous',
        'Timed out waiting for draft save confirmation after submit started',
        { screenshot_path: shot }
      );
    }

    if (outcome.kind === 'failed') {
      const shot = await captureErrorScreenshot(page, request, 'submit_ambiguous');
      return makeFailureResponse(
        'submit_ambiguous',
        `Draft submit connection interrupted: ${outcome.reason}`,
        { screenshot_path: shot }
      );
    }

    const challenge = classifyApiPayload(outcome.status, outcome.data, pack);
    if (challenge) {
      const shot = await captureErrorScreenshot(page, request, challenge);
      return makeFailureResponse(
        challenge,
        `Draft save blocked by ${challenge} (HTTP ${outcome.status})`,
        { screenshot_path: shot }
      );
    }

    if (outcome.status >= 500 || outcome.status === 0) {
      const shot = await captureErrorScreenshot(page, request, 'submit_ambiguous');
      return makeFailureResponse(
        'submit_ambiguous',
        `Draft save returned ambiguous server status HTTP ${outcome.status}`,
        { screenshot_path: shot }
      );
    }

    let remoteDraftId = extractDraftIdFromPayload(outcome.data);
    if (!remoteDraftId) {
      const domIdLocator = await findFirstMatchingLocator(
        page,
        pack.optional_selectors.draft_saved_id
      );
      if (domIdLocator) {
        const text = (await domIdLocator.locator.innerText()).trim();
        if (text.length > 0) {
          remoteDraftId = text;
        }
      }
    }

    if (!remoteDraftId) {
      const shot = await captureErrorScreenshot(page, request, 'submit_ambiguous');
      return makeFailureResponse(
        'submit_ambiguous',
        'Draft save completed without a parseable remote_draft_id',
        { screenshot_path: shot }
      );
    }

    return {
      ok: true,
      updated_storage_state: await safeStorageState(session),
      remote_draft_id: remoteDraftId,
      reconcile_status: null,
      canary_checks: null,
      preflight_probe: null,
      error: null,
    };
  } catch (err: unknown) {
    const shot = await captureErrorScreenshot(page, request, 'submit_ambiguous');
    const detail = err instanceof Error ? err.message : String(err);
    return makeFailureResponse('submit_ambiguous', `Interrupted during draft submission: ${detail}`, {
      screenshot_path: shot,
    });
  } finally {
    if (timer) {
      clearTimeout(timer);
    }
    page.off('response', onResponse);
    page.off('requestfailed', onRequestFailed);
    try {
      await page.unroute(routePattern, injectIdempotencyHeader);
    } catch {
      // ignore unroute failure on closed page
    }
  }
}

async function uploadAndSaveViaHybridFetch(
  session: BrowserSession,
  request: NormalizedBrowserRequest,
  payload: BrowserDraftPayload,
  endpoints: CreatorEndpoints,
  timeoutMs: number
): Promise<BrowserRunnerResponse> {
  const { page } = session;
  const pack = request.adapter_pack;
  const uploadedFileIds: string[] = [];

  for (const imagePath of payload.image_paths) {
    const rawBytes = readFileSync(imagePath);
    const encoded = rawBytes.toString('base64');
    const mimeType = guessMimeType(imagePath);

    const uploadRes = await browserFetchJson(page, {
      url: endpoints.media_upload_api,
      method: 'POST',
      headers: { 'X-Idempotency-Key': payload.idempotency_key },
      body: {
        filename: basename(imagePath),
        mime_type: mimeType,
        content_base64: encoded,
      },
      timeoutMs,
    });

    if (uploadRes.networkError) {
      return makeFailureResponse(
        'transient_network',
        `Media upload failed before submit: ${uploadRes.networkError}`
      );
    }

    const challenge = classifyApiPayload(uploadRes.status, uploadRes.data, pack);
    if (challenge) {
      return makeFailureResponse(
        challenge,
        `Media upload rejected with ${challenge} (HTTP ${uploadRes.status})`
      );
    }

    if (uploadRes.status !== 200 || !uploadRes.data) {
      return makeFailureResponse(
        'transient_network',
        `Media upload failed with HTTP ${uploadRes.status}`
      );
    }

    const nested = isRecord(uploadRes.data.data) ? uploadRes.data.data : {};
    const fileId = nested.file_id ?? uploadRes.data.file_id;
    if (typeof fileId !== 'string' || fileId.length === 0) {
      return makeFailureResponse('transient_network', 'Media upload response missing file_id');
    }
    uploadedFileIds.push(fileId);
  }

  const saveRes = await browserFetchJson(page, {
    url: endpoints.save_draft_api,
    method: 'POST',
    headers: { 'X-Idempotency-Key': payload.idempotency_key },
    body: {
      idempotency_key: payload.idempotency_key,
      title: payload.title,
      body: payload.body,
      hashtags: payload.hashtags,
      image_file_ids: uploadedFileIds,
      ai_disclosure_enabled: payload.ai_disclosure_enabled,
      save_as_draft: true,
    },
    timeoutMs,
  });

  if (saveRes.networkError || saveRes.aborted) {
    return makeFailureResponse(
      'submit_ambiguous',
      `Hybrid fetch draft submit interrupted: ${saveRes.networkError ?? 'timeout'}`
    );
  }

  const challenge = classifyApiPayload(saveRes.status, saveRes.data, pack);
  if (challenge) {
    return makeFailureResponse(
      challenge,
      `Hybrid fetch draft submit rejected with ${challenge} (HTTP ${saveRes.status})`
    );
  }

  if (saveRes.status >= 500 || saveRes.status === 0) {
    return makeFailureResponse(
      'submit_ambiguous',
      `Hybrid fetch draft submit returned HTTP ${saveRes.status}`
    );
  }

  const remoteDraftId = extractDraftIdFromPayload(saveRes.data);
  if (!remoteDraftId) {
    return makeFailureResponse(
      'submit_ambiguous',
      'Hybrid fetch draft submit response missing remote_draft_id'
    );
  }

  return {
    ok: true,
    updated_storage_state: await safeStorageState(session),
    remote_draft_id: remoteDraftId,
    reconcile_status: null,
    canary_checks: null,
    preflight_probe: null,
    error: null,
  };
}

async function handleUploadAndSaveDraft(
  session: BrowserSession,
  request: NormalizedBrowserRequest,
  endpoints: CreatorEndpoints,
  timeoutMs: number
): Promise<BrowserRunnerResponse> {
  const payload = request.payload!;
  const { page } = session;
  const pack = request.adapter_pack;

  const nav = await navigateWithStatus(page, endpoints.publish_image_url, timeoutMs);
  if (nav.errorCode) {
    return makeFailureResponse(nav.errorCode, nav.errorMessage ?? 'Failed to load publish page');
  }

  const challenge = await detectPageChallenge(page, nav.status, pack);
  if (challenge) {
    const shot = await captureErrorScreenshot(page, request, challenge);
    return makeFailureResponse(
      challenge,
      `Publish page blocked by ${challenge} at ${page.url()}`,
      { screenshot_path: shot }
    );
  }

  if (request.transport === 'hybrid_fetch') {
    return uploadAndSaveViaHybridFetch(session, request, payload, endpoints, timeoutMs);
  }
  return uploadAndSaveViaDom(session, request, payload, endpoints, timeoutMs);
}

async function handleReconcileDraft(
  session: BrowserSession,
  request: NormalizedBrowserRequest,
  endpoints: CreatorEndpoints,
  timeoutMs: number
): Promise<BrowserRunnerResponse> {
  const payload = request.payload!;
  const { page } = session;
  const pack = request.adapter_pack;

  const nav = await navigateWithStatus(page, endpoints.draft_box_url, timeoutMs);
  if (nav.errorCode) {
    return {
      ok: true,
      updated_storage_state: await safeStorageState(session),
      remote_draft_id: null,
      reconcile_status: 'indeterminate',
      canary_checks: null,
      preflight_probe: null,
      error: null,
    };
  }

  const challenge = await detectPageChallenge(page, nav.status, pack);
  if (challenge) {
    const shot = await captureErrorScreenshot(page, request, challenge);
    return makeFailureResponse(
      challenge,
      `Draft reconciliation blocked by ${challenge} at ${page.url()}`,
      { screenshot_path: shot }
    );
  }

  const apiRes = await browserFetchJson(page, {
    url: endpoints.list_drafts_api,
    timeoutMs,
  });
  const storageState = await safeStorageState(session);

  if (apiRes.networkError || apiRes.aborted) {
    return {
      ok: true,
      updated_storage_state: storageState,
      remote_draft_id: null,
      reconcile_status: 'indeterminate',
      canary_checks: null,
      preflight_probe: null,
      error: null,
    };
  }

  const apiChallenge = classifyApiPayload(apiRes.status, apiRes.data, pack);
  if (apiChallenge) {
    const shot = await captureErrorScreenshot(page, request, apiChallenge);
    return makeFailureResponse(
      apiChallenge,
      `Draft list API returned ${apiChallenge} (HTTP ${apiRes.status})`,
      { screenshot_path: shot }
    );
  }

  if (apiRes.status === 200 && apiRes.data) {
    const nested = isRecord(apiRes.data.data) ? apiRes.data.data : null;
    const rawDrafts =
      nested && Array.isArray(nested.drafts) ? nested.drafts : apiRes.data.drafts;
    if (!Array.isArray(rawDrafts)) {
      return {
        ok: true,
        updated_storage_state: storageState,
        remote_draft_id: null,
        reconcile_status: 'indeterminate',
        canary_checks: null,
        preflight_probe: null,
        error: null,
      };
    }

    const matchedId = matchDraftEntry(
      rawDrafts.filter(isRecord),
      payload.idempotency_key,
      payload.title
    );
    if (matchedId) {
      return {
        ok: true,
        updated_storage_state: storageState,
        remote_draft_id: matchedId,
        reconcile_status: 'found',
        canary_checks: null,
        preflight_probe: null,
        error: null,
      };
    }
    return {
      ok: true,
      updated_storage_state: storageState,
      remote_draft_id: null,
      reconcile_status: 'absent',
      canary_checks: null,
      preflight_probe: null,
      error: null,
    };
  }

  if (apiRes.status === 404) {
    const domDrafts: Array<Record<string, unknown>> = [];
    const itemsGroup = await findFirstMatchingLocatorGroup(page, pack.optional_selectors.draft_item);
    if (itemsGroup) {
      for (let idx = 0; idx < itemsGroup.count; idx += 1) {
        const el = itemsGroup.locator.nth(idx);
        domDrafts.push({
          draft_id: (await el.getAttribute('data-draft-id')) ?? '',
          idempotency_key: (await el.getAttribute('data-idempotency-key')) ?? '',
          title: (await el.innerText()).trim(),
        });
      }
    }
    const matchedId = matchDraftEntry(domDrafts, payload.idempotency_key, payload.title);
    if (matchedId) {
      return {
        ok: true,
        updated_storage_state: storageState,
        remote_draft_id: matchedId,
        reconcile_status: 'found',
        canary_checks: null,
        preflight_probe: null,
        error: null,
      };
    }
    return {
      ok: true,
      updated_storage_state: storageState,
      remote_draft_id: null,
      reconcile_status: 'absent',
      canary_checks: null,
      preflight_probe: null,
      error: null,
    };
  }

  return {
    ok: true,
    updated_storage_state: storageState,
    remote_draft_id: null,
    reconcile_status: 'indeterminate',
    canary_checks: null,
    preflight_probe: null,
    error: null,
  };
}

async function handleOpenInteractiveSession(
  session: BrowserSession,
  request: NormalizedBrowserRequest,
  endpoints: CreatorEndpoints,
  timeoutMs: number
): Promise<BrowserRunnerResponse> {
  const { page } = session;
  const pack = request.adapter_pack;
  const targetUrl =
    request.storage_state || session.isExternalAntidetect
      ? endpoints.home_url
      : endpoints.login_url;

  const nav = await navigateWithStatus(page, targetUrl, Math.min(timeoutMs, 15_000));
  if (nav.errorCode) {
    return makeFailureResponse(
      nav.errorCode,
      nav.errorMessage ?? 'Failed to open interactive login page'
    );
  }

  const deadline = performance.now() + timeoutMs;
  let lastVerifiedState: Record<string, unknown> | null = null;
  let everVerified = false;

  while (performance.now() < deadline) {
    if (page.isClosed()) {
      if (everVerified) {
        return {
          ok: true,
          updated_storage_state: lastVerifiedState,
          remote_draft_id: null,
          reconcile_status: null,
          canary_checks: null,
          preflight_probe: null,
          error: null,
        };
      }
      return makeFailureResponse(
        'auth_expired',
        'Interactive browser window was closed before login completed'
      );
    }

    try {
      const apiRes = await browserFetchJson(page, {
        url: endpoints.user_info_api,
        timeoutMs: 3_000,
      });
      if (
        apiRes.status === 200 &&
        apiRes.data !== null &&
        (apiRes.data.code === 0 || apiRes.data.success === true)
      ) {
        const challenge = await detectPageChallenge(page, 200, pack);
        if (!challenge) {
          const state = await safeStorageState(session);
          if (session.isExternalAntidetect || state !== null) {
            lastVerifiedState = state;
            everVerified = true;
            return {
              ok: true,
              updated_storage_state: state,
              remote_draft_id: null,
              reconcile_status: null,
              canary_checks: null,
              preflight_probe: null,
              error: null,
            };
          }
        }
      }
    } catch {
      // continue polling until deadline
    }

    await sleep(250);
  }

  return makeFailureResponse(
    'auth_expired',
    `Interactive login session timed out after ${timeoutMs}ms without authentication confirmation`
  );
}

interface ParsedEgressData {
  ip: string;
  country: string | null;
  timezone: string | null;
  datacenter: boolean | null;
}

function firstStringField(obj: Record<string, unknown>, keys: readonly string[]): string | null {
  for (const key of keys) {
    const val = obj[key];
    if (typeof val === 'string' && val.trim().length > 0) {
      return val.trim();
    }
  }
  return null;
}

function firstBooleanField(obj: Record<string, unknown>, keys: readonly string[]): boolean | null {
  for (const key of keys) {
    const val = obj[key];
    if (typeof val === 'boolean') {
      return val;
    }
  }
  return null;
}

function isEgressIp(ip: string): boolean {
  return !ip.includes('%') && isIP(ip) !== 0;
}

function parseEgressProbeBody(rawText: string): ParsedEgressData | { error: string } {
  const trimmed = rawText.trim();
  if (isEgressIp(trimmed)) {
    return { ip: trimmed, country: null, timezone: null, datacenter: null };
  }

  const invalidAddress = { error: '出口探测接口未返回有效的 IPv4 或 IPv6 地址' };
  let parsed: unknown;
  try {
    parsed = JSON.parse(trimmed);
  } catch {
    return invalidAddress;
  }
  if (!isRecord(parsed)) {
    return invalidAddress;
  }

  const status = parsed.status;
  if (
    parsed.success === false ||
    parsed.ok === false ||
    parsed.error ||
    (typeof status === 'number' && status >= 400) ||
    (typeof status === 'string' && /^(?:fail(?:ed|ure)?|error)$/i.test(status.trim()))
  ) {
    return { error: '出口探测接口返回业务错误' };
  }

  const ip = firstStringField(parsed, ['ip', 'query', 'ip_address', 'origin']);
  if (ip === null || !isEgressIp(ip)) {
    return invalidAddress;
  }

  const country = firstStringField(parsed, [
    'country',
    'countryCode',
    'country_code',
    'country_name',
  ]);
  let timezone = firstStringField(parsed, ['timezone', 'time_zone', 'geo_timezone']);
  if (!timezone && isRecord(parsed.timezone)) {
    timezone = firstStringField(parsed.timezone, ['id', 'name', 'timezone']);
  }

  let datacenter = firstBooleanField(parsed, ['datacenter', 'hosting', 'is_datacenter']);
  if (datacenter === null && isRecord(parsed.security)) {
    datacenter = firstBooleanField(parsed.security, ['datacenter', 'hosting', 'is_datacenter']);
  }
  if (datacenter === null && isRecord(parsed.connection)) {
    const connType = firstStringField(parsed.connection, ['type']);
    if (connType?.toLowerCase() === 'hosting') {
      datacenter = true;
    }
  }

  return { ip, country, timezone, datacenter };
}

interface BrowserEnvironmentSnapshot {
  webdriverDetected: boolean;
  browserTimezone: string | null;
  browserLocale: string | null;
  webrtcIps: string[];
  fingerprintMaterial: Record<string, unknown>;
}

async function collectBrowserEnvironmentSnapshot(page: Page): Promise<BrowserEnvironmentSnapshot> {
  if (!page.url() || page.url().startsWith('chrome-error://')) {
    try {
      await page.goto('about:blank', { waitUntil: 'domcontentloaded', timeout: 3_000 });
    } catch {
      // continue on existing document
    }
  }

  return page.evaluate(async (webrtcTimeoutMs: number) => {
    const collectWebRtcIps = async (): Promise<string[]> => {
      try {
        const RTC =
          window.RTCPeerConnection ??
          (window as unknown as { webkitRTCPeerConnection?: typeof RTCPeerConnection })
            .webkitRTCPeerConnection;
        if (!RTC) {
          return [];
        }
        const ips = new Set<string>();
        const pc = new RTC({ iceServers: [] });
        return await new Promise<string[]>((resolve) => {
          let done = false;
          const finish = (): void => {
            if (done) return;
            done = true;
            clearTimeout(timer);
            try {
              pc.close();
            } catch {
              // ignore close error
            }
            resolve(Array.from(ips));
          };
          const timer = setTimeout(finish, webrtcTimeoutMs);

          const extractCandidateIps = (candidateStr: string): void => {
            const parts = candidateStr.split(' ');
            const ipCandidate = parts[4];
            if (ipCandidate && !ipCandidate.endsWith('.local')) {
              const ipv4Re = /^(?:\d{1,3}\.){3}\d{1,3}$/;
              const ipv6Re = /^[0-9a-fA-F:]+$/;
              if (ipv4Re.test(ipCandidate) || (ipCandidate.includes(':') && ipv6Re.test(ipCandidate))) {
                ips.add(ipCandidate);
              }
            }
          };

          pc.onicecandidate = (evt) => {
            if (!evt.candidate) {
              finish();
              return;
            }
            if (evt.candidate.candidate) {
              extractCandidateIps(evt.candidate.candidate);
            }
          };

          pc.onicegatheringstatechange = () => {
            if (pc.iceGatheringState === 'complete') {
              finish();
            }
          };

          try {
            pc.createDataChannel('preflight');
            void pc
              .createOffer()
              .then((offer) => pc.setLocalDescription(offer))
              .catch(() => finish());
          } catch {
            finish();
          }
        });
      } catch {
        return [];
      }
    };

    const collectWebGlInfo = (): { vendor: string | null; renderer: string | null } => {
      try {
        const canvas = document.createElement('canvas');
        const gl =
          canvas.getContext('webgl') ??
          (canvas.getContext('experimental-webgl') as WebGLRenderingContext | null);
        if (!gl) {
          return { vendor: null, renderer: null };
        }
        const debugInfo = gl.getExtension('WEBGL_debug_renderer_info');
        if (debugInfo) {
          return {
            vendor: String(gl.getParameter(debugInfo.UNMASKED_VENDOR_WEBGL) ?? ''),
            renderer: String(gl.getParameter(debugInfo.UNMASKED_RENDERER_WEBGL) ?? ''),
          };
        }
        return {
          vendor: String(gl.getParameter(gl.VENDOR) ?? ''),
          renderer: String(gl.getParameter(gl.RENDERER) ?? ''),
        };
      } catch {
        return { vendor: null, renderer: null };
      }
    };

    const collectCanvasSignature = (): string | null => {
      try {
        const canvas = document.createElement('canvas');
        canvas.width = 220;
        canvas.height = 48;
        const ctx = canvas.getContext('2d');
        if (!ctx) {
          return null;
        }
        ctx.fillStyle = '#f4f4f5';
        ctx.fillRect(0, 0, 220, 48);
        ctx.fillStyle = '#0f172a';
        ctx.font = '14px sans-serif';
        ctx.fillText('account-control-preflight-v1', 8, 28);
        return canvas.toDataURL();
      } catch {
        return null;
      }
    };

    const browserTimezone = Intl.DateTimeFormat().resolvedOptions().timeZone || null;
    const browserLocale = navigator.language || null;
    const webdriverDetected = Boolean(navigator.webdriver);
    const webrtcIps = await collectWebRtcIps();
    const webgl = collectWebGlInfo();
    const canvasSig = collectCanvasSignature();
    const deviceMemory =
      'deviceMemory' in navigator
        ? Number((navigator as Navigator & { deviceMemory?: number }).deviceMemory ?? 0) || null
        : null;

    return {
      webdriverDetected,
      browserTimezone,
      browserLocale,
      webrtcIps,
      fingerprintMaterial: {
        userAgent: navigator.userAgent,
        platform: navigator.platform,
        language: browserLocale,
        languages: Array.from(navigator.languages ?? []),
        hardwareConcurrency: navigator.hardwareConcurrency ?? null,
        deviceMemory,
        screen: {
          width: window.screen.width,
          height: window.screen.height,
          colorDepth: window.screen.colorDepth,
          pixelDepth: window.screen.pixelDepth,
        },
        timezone: browserTimezone,
        webgl,
        canvas: canvasSig,
      },
    };
  }, WEBRTC_GATHER_TIMEOUT_MS);
}

async function handleEnvironmentPreflight(
  session: BrowserSession,
  request: NormalizedBrowserRequest,
  timeoutMs: number
): Promise<BrowserRunnerResponse> {
  const { page } = session;

  const snapshot = await collectBrowserEnvironmentSnapshot(page);
  const fingerprintHash = createHash('sha256')
    .update(JSON.stringify(snapshot.fingerprintMaterial))
    .digest('hex');

  let proxyReachable = false;
  let proxyError: string | null = null;
  let proxyLatencyMs: number | null = null;
  let observedEgressIp: string | null = null;
  let observedGeoCountry: string | null = null;
  let observedGeoTimezone: string | null = null;
  let datacenterIp: boolean | null = null;

  const probeUrl = request.egress_probe_url;
  if (!probeUrl) {
    proxyReachable = false;
    proxyError = '未配置 egress_probe_url，无法探测出口网络';
  } else {
    const startMs = performance.now();
    try {
      const response = await page.goto(probeUrl, {
        waitUntil: 'domcontentloaded',
        timeout: Math.min(timeoutMs, 10_000),
      });
      proxyLatencyMs = Math.max(1, Math.round(performance.now() - startMs));
      const status = response ? response.status() : 0;

      if (status === 407) {
        proxyReachable = false;
        proxyError = '代理鉴权失败 (HTTP 407)';
      } else if (!response || !response.ok()) {
        proxyReachable = false;
        proxyError = `出口探测接口返回异常状态 HTTP ${status}`;
      } else {
        const rawText = await response.text();
        const parsed = parseEgressProbeBody(rawText);
        if ('error' in parsed) {
          proxyError = parsed.error;
        } else {
          proxyReachable = true;
          observedEgressIp = parsed.ip;
          observedGeoCountry = parsed.country;
          observedGeoTimezone = parsed.timezone;
          datacenterIp = parsed.datacenter;
        }
      }
    } catch (err: unknown) {
      proxyLatencyMs = Math.max(1, Math.round(performance.now() - startMs));
      proxyReachable = false;
      proxyError = err instanceof Error ? err.message : String(err);
    }
  }

  const preflightProbe: EnvironmentPreflightProbeOutput = {
    proxy_reachable: proxyReachable,
    proxy_error: proxyError,
    proxy_latency_ms: proxyLatencyMs,
    observed_egress_ip: observedEgressIp,
    observed_geo_country: observedGeoCountry,
    observed_geo_timezone: observedGeoTimezone,
    datacenter_ip: datacenterIp,
    webrtc_ips: snapshot.webrtcIps,
    webdriver_detected: snapshot.webdriverDetected,
    browser_timezone: snapshot.browserTimezone,
    browser_locale: snapshot.browserLocale,
    fingerprint_hash: fingerprintHash,
  };

  return {
    ok: true,
    updated_storage_state: null,
    remote_draft_id: null,
    reconcile_status: null,
    canary_checks: null,
    preflight_probe: preflightProbe,
    error: null,
  };
}

export async function executeBrowserRequest(
  request: NormalizedBrowserRequest
): Promise<BrowserRunnerResponse> {
  if (request.operation === 'upload_and_save_draft') {
    const payload = request.payload!;
    const missingFiles = payload.image_paths.filter((p) => {
      try {
        return !existsSync(p) || !statSync(p).isFile();
      } catch {
        return true;
      }
    });
    if (missingFiles.length > 0) {
      return makeFailureResponse(
        'invalid_input',
        `Image file(s) not found: ${missingFiles.join(', ')}`
      );
    }
  }

  const endpoints = resolveCreatorEndpoints(request.base_url, request.adapter_pack);
  const defaultTimeout =
    request.operation === 'open_interactive_session'
      ? DEFAULT_INTERACTIVE_TIMEOUT_MS
      : DEFAULT_OPERATION_TIMEOUT_MS;
  const timeoutMs = resolveTimeoutMs(request, defaultTimeout);
  const headless =
    request.headless !== null && request.headless !== undefined
      ? request.headless
      : request.operation !== 'open_interactive_session';

  let session: BrowserSession | null = null;
  try {
    session = await openBackendSession({
      backend: request.execution_backend,
      operation: request.operation,
      headless,
      proxy: request.proxy,
      storageState: request.storage_state,
      browserExecutablePath: request.browser_executable_path,
      externalProfileId: request.external_profile_id,
      backendApiUrl: request.backend_api_url,
      timeoutMs,
    });

    switch (request.operation) {
      case 'verify_session':
        return await handleVerifySession(session, request, endpoints, timeoutMs);
      case 'upload_and_save_draft':
        return await handleUploadAndSaveDraft(session, request, endpoints, timeoutMs);
      case 'reconcile_draft':
        return await handleReconcileDraft(session, request, endpoints, timeoutMs);
      case 'open_interactive_session':
        return await handleOpenInteractiveSession(session, request, endpoints, timeoutMs);
      case 'environment_preflight':
        return await handleEnvironmentPreflight(session, request, timeoutMs);
      default: {
        const exhaustive: never = request.operation;
        return makeFailureResponse('invalid_input', `Unsupported operation: ${String(exhaustive)}`);
      }
    }
  } catch (err: unknown) {
    if (err instanceof BrowserUnavailableError) {
      return makeFailureResponse('browser_unavailable', err.message);
    }
    const detail = err instanceof Error ? err.message : String(err);
    return makeFailureResponse('transient_network', `Unexpected browser runner error: ${detail}`);
  } finally {
    if (session) {
      await session.close();
    }
  }
}
