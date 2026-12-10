import { existsSync, readdirSync, statSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';
import type {
  BrowserOperation,
  BrowserProxyConfig,
  ExecutionBackend,
} from '@account-control/shared-types';
import {
  chromium,
  type Browser,
  type BrowserContext,
  type BrowserContextOptions,
  type LaunchOptions,
  type Page,
} from 'playwright-core';

const DEFAULT_ADSPOWER_API_URL = 'http://127.0.0.1:50325';
const DEFAULT_BITBROWSER_API_URL = 'http://127.0.0.1:54345';

const BROWSER_NOT_FOUND_MESSAGE =
  '未检测到本机 Chrome 或 Edge 浏览器，请安装 Chrome/Edge、在系统设置中指定浏览器路径，或切换至 AdsPower/BitBrowser 外部指纹浏览器';

export class BrowserUnavailableError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'BrowserUnavailableError';
  }
}

export interface BuiltinBrowserTarget {
  executablePath: string;
  source: string;
}

export interface BrowserSession {
  backend: ExecutionBackend;
  browser: Browser;
  context: BrowserContext;
  page: Page;
  isExternalAntidetect: boolean;
  close(): Promise<void>;
}

export interface OpenBackendSessionOptions {
  backend: ExecutionBackend;
  operation: BrowserOperation;
  headless: boolean;
  proxy: BrowserProxyConfig | null;
  storageState: Record<string, unknown> | null;
  browserExecutablePath?: string | null;
  externalProfileId?: string | null;
  backendApiUrl?: string | null;
  timeoutMs: number;
}

const activeSessionClosers = new Set<() => Promise<void>>();

export async function closeAllActiveSessions(): Promise<void> {
  const closers = Array.from(activeSessionClosers);
  activeSessionClosers.clear();
  await Promise.allSettled(closers.map((fn) => fn()));
}

function registerSessionCloser(closer: () => Promise<void>): () => Promise<void> {
  let closed = false;
  const wrapped = async (): Promise<void> => {
    if (closed) {
      return;
    }
    closed = true;
    activeSessionClosers.delete(wrapped);
    await closer();
  };
  activeSessionClosers.add(wrapped);
  return wrapped;
}

function isRegularFile(filePath: string): boolean {
  try {
    return existsSync(filePath) && statSync(filePath).isFile();
  } catch {
    return false;
  }
}

function findCachedPlaywrightChromium(): string | null {
  const roots: string[] = [];
  if (process.env.LOCALAPPDATA) {
    roots.push(join(process.env.LOCALAPPDATA, 'ms-playwright'));
  }
  const home = homedir();
  if (home) {
    roots.push(join(home, '.cache', 'ms-playwright'));
    roots.push(join(home, 'Library', 'Caches', 'ms-playwright'));
  }

  for (const root of roots) {
    if (!existsSync(root)) {
      continue;
    }
    let entries: string[];
    try {
      entries = readdirSync(root)
        .filter((name) => name.startsWith('chromium-'))
        .sort((a, b) => b.localeCompare(a, undefined, { numeric: true }));
    } catch {
      continue;
    }

    for (const dir of entries) {
      const candidates = [
        join(root, dir, 'chrome-win64', 'chrome.exe'),
        join(root, dir, 'chrome-win', 'chrome.exe'),
        join(root, dir, 'chrome-linux', 'chrome'),
        join(root, dir, 'chrome-mac', 'Chromium.app', 'Contents', 'MacOS', 'Chromium'),
      ];
      for (const candidate of candidates) {
        if (isRegularFile(candidate)) {
          return candidate;
        }
      }
    }
  }
  return null;
}

export function discoverBuiltinBrowserExecutable(
  explicitPath?: string | null
): BuiltinBrowserTarget {
  if (explicitPath && explicitPath.trim().length > 0) {
    const resolved = resolve(explicitPath.trim());
    if (!isRegularFile(resolved)) {
      throw new BrowserUnavailableError(
        `指定的浏览器可执行文件不存在：${resolved}。请在系统设置中检查 Chrome/Edge 路径，或切换至 AdsPower/BitBrowser`
      );
    }
    return { executablePath: resolved, source: 'request.browser_executable_path' };
  }

  const envPath = process.env.XHS_RUNNER_CHROMIUM_PATH;
  if (envPath && envPath.trim().length > 0) {
    const resolved = resolve(envPath.trim());
    if (isRegularFile(resolved)) {
      return { executablePath: resolved, source: 'env.XHS_RUNNER_CHROMIUM_PATH' };
    }
  }

  const systemCandidates: Array<{ path: string; source: string }> = [
    { path: 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe', source: 'system:chrome' },
    {
      path: 'C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe',
      source: 'system:chrome-x86',
    },
    { path: 'C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe', source: 'system:edge' },
    {
      path: 'C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe',
      source: 'system:edge-x86',
    },
    {
      path: '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
      source: 'system:macos-chrome',
    },
    {
      path: '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
      source: 'system:macos-edge',
    },
    { path: '/usr/bin/chromium', source: 'system:linux-chromium' },
    { path: '/usr/bin/chromium-browser', source: 'system:linux-chromium-browser' },
    { path: '/usr/bin/google-chrome', source: 'system:linux-google-chrome' },
  ];

  for (const candidate of systemCandidates) {
    if (isRegularFile(candidate.path)) {
      return { executablePath: candidate.path, source: candidate.source };
    }
  }

  const cached = findCachedPlaywrightChromium();
  if (cached) {
    return { executablePath: cached, source: 'cache:ms-playwright' };
  }

  throw new BrowserUnavailableError(BROWSER_NOT_FOUND_MESSAGE);
}

function toPlaywrightProxy(
  proxy: BrowserProxyConfig | null
): LaunchOptions['proxy'] | undefined {
  if (!proxy) {
    return undefined;
  }
  const result: NonNullable<LaunchOptions['proxy']> = {
    server: `${proxy.scheme}://${proxy.host}:${proxy.port}`,
  };
  if (proxy.username) {
    result.username = proxy.username;
  }
  if (proxy.password) {
    result.password = proxy.password;
  }
  return result;
}

function normalizeCdpEndpoint(raw: string): string {
  const trimmed = raw.trim();
  const url = new URL(trimmed.includes('://') ? trimmed : `http://${trimmed}`);
  switch (url.protocol) {
    case 'http:':
    case 'https:':
    case 'ws:':
    case 'wss:':
      return url.href;
    default:
      throw new Error('CDP 地址须使用 HTTP、HTTPS、WS 或 WSS 协议');
  }
}

export async function connectOverCdpSession(
  cdpEndpoint: string,
  options: {
    backend: ExecutionBackend;
    timeoutMs: number;
    onCleanup?: () => Promise<void>;
  }
): Promise<BrowserSession> {
  let browser: Browser;
  try {
    browser = await chromium.connectOverCDP(normalizeCdpEndpoint(cdpEndpoint), {
      timeout: Math.min(options.timeoutMs, 15_000),
    });
  } catch (err: unknown) {
    const detail = err instanceof Error ? err.message : String(err);
    throw new BrowserUnavailableError(
      `通过 CDP 连接外部指纹浏览器失败 (${cdpEndpoint.trim()})：${detail}`
    );
  }

  const existingContexts = browser.contexts();
  const createdContext = existingContexts.length === 0;
  let context: BrowserContext;
  let page: Page;

  try {
    context = createdContext
      ? await browser.newContext({
          viewport: { width: 1280, height: 840 },
          locale: 'zh-CN',
        })
      : existingContexts[0]!;
    page = await context.newPage();
  } catch (err: unknown) {
    try {
      await browser.close();
    } catch {
      // ignore disconnect error during startup rollback
    }
    const detail = err instanceof Error ? err.message : String(err);
    throw new BrowserUnavailableError(`外部指纹浏览器已连接但无法打开工作标签页：${detail}`);
  }

  const close = registerSessionCloser(async () => {
    try {
      if (!page.isClosed()) {
        await page.close();
      }
    } catch {
      // ignore page close errors
    }
    if (createdContext) {
      try {
        await context.close();
      } catch {
        // ignore context close errors
      }
    }
    try {
      await browser.close();
    } catch {
      // ignore CDP disconnect errors
    }
    if (options.onCleanup) {
      try {
        await options.onCleanup();
      } catch {
        // best-effort external profile stop
      }
    }
  });

  return {
    backend: options.backend,
    browser,
    context,
    page,
    isExternalAntidetect: true,
    close,
  };
}

async function fetchExternalJson(
  url: string,
  init: RequestInit,
  timeoutMs: number,
  backendLabel: string
): Promise<Record<string, unknown>> {
  let resp: Response;
  try {
    resp = await fetch(url, {
      ...init,
      signal: AbortSignal.timeout(Math.min(timeoutMs, 15_000)),
    });
  } catch (err: unknown) {
    const detail = err instanceof Error ? err.message : String(err);
    throw new BrowserUnavailableError(
      `无法连接 ${backendLabel} 本地接口 (${url})，请确认客户端已启动并开启本地 API：${detail}`
    );
  }

  const text = await resp.text();
  let parsed: unknown = null;
  try {
    parsed = text ? JSON.parse(text) : null;
  } catch {
    parsed = null;
  }

  if (!resp.ok) {
    throw new BrowserUnavailableError(
      `${backendLabel} 本地接口返回异常状态 HTTP ${resp.status}：${text.slice(0, 200)}`
    );
  }

  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
    throw new BrowserUnavailableError(
      `${backendLabel} 本地接口返回非 JSON 响应：${text.slice(0, 200)}`
    );
  }

  return parsed as Record<string, unknown>;
}

async function openBuiltinBrowserSession(
  options: OpenBackendSessionOptions
): Promise<BrowserSession> {
  const target = discoverBuiltinBrowserExecutable(options.browserExecutablePath);
  const launchArgs = ['--disable-blink-features=AutomationControlled'];
  if (process.env.XHS_RUNNER_NO_SANDBOX === '1') {
    launchArgs.push('--no-sandbox', '--disable-dev-shm-usage');
  }

  const launchOptions: LaunchOptions = {
    executablePath: target.executablePath,
    headless: options.headless,
    args: launchArgs,
    timeout: Math.min(options.timeoutMs, 20_000),
  };
  const proxy = toPlaywrightProxy(options.proxy);
  if (proxy) {
    launchOptions.proxy = proxy;
  }

  let browser: Browser;
  try {
    browser = await chromium.launch(launchOptions);
  } catch (err: unknown) {
    const detail = err instanceof Error ? err.message : String(err);
    throw new BrowserUnavailableError(
      `启动内置浏览器失败 (${target.executablePath})：${detail}`
    );
  }

  let context: BrowserContext;
  let page: Page;
  try {
    const contextOptions: BrowserContextOptions = {
      viewport: { width: 1280, height: 840 },
      locale: 'zh-CN',
    };
    if (options.storageState) {
      contextOptions.storageState = options.storageState as BrowserContextOptions['storageState'];
    }
    context = await browser.newContext(contextOptions);
    page = await context.newPage();
  } catch (err: unknown) {
    try {
      await browser.close();
    } catch {
      // ignore close error
    }
    const detail = err instanceof Error ? err.message : String(err);
    throw new BrowserUnavailableError(`创建浏览器上下文失败：${detail}`);
  }

  const close = registerSessionCloser(async () => {
    try {
      await context.close();
    } catch {
      // ignore
    }
    try {
      await browser.close();
    } catch {
      // ignore
    }
  });

  return {
    backend: 'builtin_browser',
    browser,
    context,
    page,
    isExternalAntidetect: false,
    close,
  };
}

async function openAdsPowerSession(
  options: OpenBackendSessionOptions
): Promise<BrowserSession> {
  const profileId = options.externalProfileId?.trim();
  if (!profileId) {
    throw new BrowserUnavailableError(
      'AdsPower 执行后端缺少 external_profile_id，请在账号设置中填写 AdsPower 环境 ID'
    );
  }

  const apiBase = (options.backendApiUrl || DEFAULT_ADSPOWER_API_URL).replace(/\/+$/, '');
  const startUrl = `${apiBase}/api/v1/browser/start?user_id=${encodeURIComponent(profileId)}`;
  const payload = await fetchExternalJson(
    startUrl,
    { method: 'GET' },
    options.timeoutMs,
    'AdsPower'
  );

  if (payload.code !== 0) {
    const msg = typeof payload.msg === 'string' ? payload.msg : JSON.stringify(payload);
    throw new BrowserUnavailableError(`AdsPower 启动环境 "${profileId}" 失败：${msg}`);
  }

  const data =
    payload.data && typeof payload.data === 'object'
      ? (payload.data as Record<string, unknown>)
      : null;
  const ws =
    data?.ws && typeof data.ws === 'object' ? (data.ws as Record<string, unknown>) : null;
  const cdpEndpoint =
    (typeof ws?.puppeteer === 'string' && ws.puppeteer.trim()) ||
    (typeof ws?.selenium === 'string' && ws.selenium.trim()) ||
    '';

  if (!cdpEndpoint) {
    throw new BrowserUnavailableError(
      `AdsPower 启动环境 "${profileId}" 成功但未返回有效 CDP 地址`
    );
  }

  const shouldStopOnClose = options.operation !== 'open_interactive_session';
  return connectOverCdpSession(cdpEndpoint, {
    backend: 'adspower',
    timeoutMs: options.timeoutMs,
    onCleanup: shouldStopOnClose
      ? async () => {
          const stopUrl = `${apiBase}/api/v1/browser/stop?user_id=${encodeURIComponent(profileId)}`;
          await fetch(stopUrl, {
            method: 'GET',
            signal: AbortSignal.timeout(5_000),
          });
        }
      : undefined,
  });
}

async function openBitBrowserSession(
  options: OpenBackendSessionOptions
): Promise<BrowserSession> {
  const profileId = options.externalProfileId?.trim();
  if (!profileId) {
    throw new BrowserUnavailableError(
      'BitBrowser 执行后端缺少 external_profile_id，请在账号设置中填写比特浏览器窗口 ID'
    );
  }

  const apiBase = (options.backendApiUrl || DEFAULT_BITBROWSER_API_URL).replace(/\/+$/, '');
  const openUrl = `${apiBase}/browser/open`;
  const payload = await fetchExternalJson(
    openUrl,
    {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ id: profileId }),
    },
    options.timeoutMs,
    'BitBrowser'
  );

  if (payload.success !== true) {
    const msg =
      typeof payload.msg === 'string'
        ? payload.msg
        : typeof payload.message === 'string'
          ? payload.message
          : JSON.stringify(payload);
    throw new BrowserUnavailableError(`BitBrowser 打开窗口 "${profileId}" 失败：${msg}`);
  }

  const data =
    payload.data && typeof payload.data === 'object'
      ? (payload.data as Record<string, unknown>)
      : null;
  const cdpEndpoint =
    (typeof data?.ws === 'string' && data.ws.trim()) ||
    (typeof data?.http === 'string' && data.http.trim()) ||
    '';

  if (!cdpEndpoint) {
    throw new BrowserUnavailableError(
      `BitBrowser 打开窗口 "${profileId}" 成功但未返回有效 CDP 地址`
    );
  }

  const shouldStopOnClose = options.operation !== 'open_interactive_session';
  return connectOverCdpSession(cdpEndpoint, {
    backend: 'bitbrowser',
    timeoutMs: options.timeoutMs,
    onCleanup: shouldStopOnClose
      ? async () => {
          const closeUrl = `${apiBase}/browser/close`;
          await fetch(closeUrl, {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ id: profileId }),
            signal: AbortSignal.timeout(5_000),
          });
        }
      : undefined,
  });
}

export async function openBackendSession(
  options: OpenBackendSessionOptions
): Promise<BrowserSession> {
  switch (options.backend) {
    case 'builtin_browser':
      return openBuiltinBrowserSession(options);
    case 'adspower':
      return openAdsPowerSession(options);
    case 'bitbrowser':
      return openBitBrowserSession(options);
  }
}
