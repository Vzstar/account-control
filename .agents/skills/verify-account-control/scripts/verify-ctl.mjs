#!/usr/bin/env node
/**
 * Isolated verification harness for Account Control.
 *
 * Subcommands:
 *   launch   [--run-id <id>] [--evidence-dir <dir>] [--mock-embedding <ok|404>] [--no-mock-ai]
 *   doctor   --state <instance.json>
 *   api      --state <instance.json> --method <GET|POST|PUT|PATCH|DELETE> --path </api/v1/...> [--body <json>]
 *   browser  --state <instance.json> --script <steps.json> [--feature <id>] [--entry <name>]
 *   cleanup  --state <instance.json>
 */

import { spawn, spawnSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import {
  closeSync,
  existsSync,
  mkdirSync,
  openSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { createServer, request as httpRequest } from 'node:http';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { dirname, extname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = dirname(__filename);
const REPO_ROOT = resolve(__dirname, '..', '..', '..', '..');
const CONSOLE_DIST = join(REPO_ROOT, 'web', 'packages', 'console', 'dist');
const SIDECAR_BUNDLE = join(REPO_ROOT, 'web', 'packages', 'sidecar', 'dist', 'sidecar.cjs');

function parseArgs(argv) {
  const args = { _: [] };
  for (let i = 0; i < argv.length; i += 1) {
    const token = argv[i];
    if (token.startsWith('--')) {
      const key = token.slice(2);
      const next = argv[i + 1];
      if (!next || next.startsWith('--')) {
        args[key] = true;
      } else {
        args[key] = next;
        i += 1;
      }
    } else {
      args._.push(token);
    }
  }
  return args;
}

function getFreePort() {
  return new Promise((resolvePort, reject) => {
    const srv = createServer();
    srv.unref();
    srv.on('error', reject);
    srv.listen(0, '127.0.0.1', () => {
      const addr = srv.address();
      const port = typeof addr === 'object' && addr ? addr.port : 0;
      srv.close(() => resolvePort(port));
    });
  });
}

function isPidAlive(pid) {
  if (!Number.isInteger(pid) || pid <= 0) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

function killPidTree(pid) {
  if (!Number.isInteger(pid) || pid <= 0) return;
  if (!isPidAlive(pid)) return;
  if (process.platform === 'win32') {
    spawnSync('taskkill', ['/PID', String(pid), '/T', '/F'], { stdio: 'ignore' });
  } else {
    try {
      process.kill(pid, 'SIGTERM');
    } catch {
      // already exited
    }
  }
}

function findServerBinary() {
  const exeName = process.platform === 'win32' ? 'account-control-server.exe' : 'account-control-server';
  const debugBin = join(REPO_ROOT, 'target', 'debug', exeName);
  const releaseBin = join(REPO_ROOT, 'target', 'release', exeName);
  if (existsSync(debugBin)) return debugBin;
  if (existsSync(releaseBin)) return releaseBin;
  return null;
}

function buildMissingArtifacts() {
  const env = { ...process.env };
  if (process.platform === 'win32') {
    const cargoBin = join(process.env.USERPROFILE || '', '.cargo', 'bin');
    const wingetPkgs = join(process.env.LOCALAPPDATA || '', 'Microsoft', 'WinGet', 'Packages');
    let mingwBin = '';
    if (existsSync(wingetPkgs)) {
      const winlibs = readdirSync(wingetPkgs).find((d) => d.startsWith('BrechtSanders.WinLibs'));
      if (winlibs) {
        const candidate = join(wingetPkgs, winlibs, 'mingw64', 'bin');
        if (existsSync(candidate)) mingwBin = candidate;
      }
    }
    const prefix = [cargoBin, mingwBin].filter(Boolean).join(';');
    env.PATH = `${prefix};${env.PATH || ''}`;
  }
  if (!findServerBinary()) {
    const res = spawnSync(
      'cargo',
      ['build', '-p', 'account-control-core', '--bin', 'account-control-server'],
      { cwd: REPO_ROOT, env, stdio: 'inherit' }
    );
    if (res.status !== 0) {
      throw new Error('Failed to build account-control-server binary.');
    }
  }
  if (!existsSync(SIDECAR_BUNDLE) || !existsSync(join(CONSOLE_DIST, 'index.html'))) {
    const res = spawnSync('pnpm', ['--dir', 'web', 'build'], {
      cwd: REPO_ROOT,
      env,
      shell: process.platform === 'win32',
      stdio: 'inherit',
    });
    if (res.status !== 0) {
      throw new Error('Failed to build web packages (console + sidecar).');
    }
  }
}

function httpGetText(url, timeoutMs = 2_000) {
  return new Promise((resolveReq, rejectReq) => {
    const req = httpRequest(url, { method: 'GET', agent: false, timeout: timeoutMs }, (res) => {
      const chunks = [];
      res.on('data', (chunk) => chunks.push(chunk));
      res.on('end', () => {
        resolveReq({ status: res.statusCode || 0, text: Buffer.concat(chunks).toString('utf8') });
      });
    });
    req.on('timeout', () => {
      req.destroy(new Error('request timeout'));
    });
    req.on('error', rejectReq);
    req.end();
  });
}

async function waitForReady(url, checkFn, timeoutMs = 20_000) {
  const deadline = Date.now() + timeoutMs;
  let lastError = 'timeout';
  while (Date.now() < deadline) {
    try {
      const { status, text } = await httpGetText(url, 2_000);
      if (checkFn(status, text)) return;
      lastError = `HTTP ${status}: ${text.slice(0, 160)}`;
    } catch (err) {
      lastError = err instanceof Error ? err.message : String(err);
    }
    await new Promise((r) => setTimeout(r, 250));
  }
  throw new Error(`Timed out waiting for ${url}: ${lastError}`);
}

const MIME_TYPES = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'application/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.ico': 'image/x-icon',
  '.map': 'application/json; charset=utf-8',
};

function startProxyDaemon(port, apiPort) {
  const server = createServer((req, res) => {
    const urlPath = (req.url || '/').split('?')[0];
    if (urlPath.startsWith('/api/')) {
      const upstream = httpRequest(
        {
          hostname: '127.0.0.1',
          port: apiPort,
          path: req.url,
          method: req.method,
          headers: { ...req.headers, host: `127.0.0.1:${apiPort}` },
        },
        (upRes) => {
          res.writeHead(upRes.statusCode || 502, upRes.headers);
          upRes.pipe(res);
        }
      );
      upstream.on('error', (err) => {
        res.writeHead(502, { 'Content-Type': 'application/json; charset=utf-8' });
        res.end(JSON.stringify({ code: 'proxy_error', message: err.message }));
      });
      req.pipe(upstream);
      return;
    }

    const rel = urlPath === '/' ? 'index.html' : urlPath.replace(/^\/+/, '');
    let target = resolve(CONSOLE_DIST, rel);
    if (!target.startsWith(CONSOLE_DIST) || !existsSync(target) || statSync(target).isDirectory()) {
      target = join(CONSOLE_DIST, 'index.html');
    }
    const ext = extname(target).toLowerCase();
    res.writeHead(200, { 'Content-Type': MIME_TYPES[ext] || 'application/octet-stream' });
    res.end(readFileSync(target));
  });
  server.listen(port, '127.0.0.1');
}

function startMockAiDaemon(port, embeddingMode) {
  let variantCounter = 0;
  const server = createServer((req, res) => {
    const chunks = [];
    req.on('data', (c) => chunks.push(c));
    req.on('end', () => {
      const urlPath = (req.url || '/').split('?')[0];
      const raw = Buffer.concat(chunks).toString('utf8');
      let body = {};
      try {
        body = raw ? JSON.parse(raw) : {};
      } catch {
        body = {};
      }

      if (urlPath === '/v1/embeddings') {
        if (embeddingMode === '404') {
          res.writeHead(404, { 'Content-Type': 'application/json; charset=utf-8' });
          res.end(
            JSON.stringify({
              error: {
                message: 'Not Found (verify-mock-ai)',
                type: 'not_found_error',
                param: null,
                code: 'not_found_error',
              },
            })
          );
          return;
        }
        const input = String(body.input || '');
        const vec = new Array(64).fill(0).map((_, idx) => {
          const code = input.charCodeAt(idx % Math.max(1, input.length)) || 1;
          return Number((((code * (idx + 7)) % 97) / 97).toFixed(4));
        });
        res.writeHead(200, { 'Content-Type': 'application/json; charset=utf-8' });
        res.end(JSON.stringify({ object: 'list', data: [{ object: 'embedding', index: 0, embedding: vec }] }));
        return;
      }

      if (urlPath === '/v1/chat/completions') {
        const messages = Array.isArray(body.messages) ? body.messages : [];
        const sysPrompt = String(messages[0]?.content || '');
        const userPrompt = String(messages[messages.length - 1]?.content || '');

        let content = 'pong';
        if (sysPrompt.includes('AccountVariantPayload')) {
          variantCounter += 1;
          content = JSON.stringify({
            title: `冬季通勤提效清单${variantCounter}`,
            body: `结合真实冬季早高峰测试（变体 #${variantCounter}），按距离与天气拆解通勤工具选择，少走弯路、准点到工位。`,
            hashtags: ['冬季通勤', '效率清单', '时间管理'],
            template_id: 'checklist',
            cards: [
              {
                kind: 'cover',
                heading: `冬季通勤提效清单${variantCounter}`,
                bullets: ['门到门总耗时实测', '分场景备选路线'],
                body: '用确定性流程对抗冬季早高峰波动',
                footer: '效率实测笔记',
              },
              {
                kind: 'body',
                heading: '算清门到门隐性耗时',
                bullets: ['步行进站与候车时间', '防寒穿戴与停车找位'],
                body: '不要只看地图行驶时长，把两端衔接计入总预算。',
                footer: 'STEP 01',
              },
              {
                kind: 'body',
                heading: '按距离锁定主力方案',
                bullets: ['5公里内轻骑或步行组合', '5-15公里优先轨道交通'],
                body: '固定主力路径，雨雪预警日直接切换预案。',
                footer: 'STEP 02',
              },
              {
                kind: 'body',
                heading: '前夜五分钟准备清单',
                bullets: ['核对次日气温与降水', '提前准备防滑与充电设备'],
                body: '把早晨的临场决策压缩到零。',
                footer: 'STEP 03',
              },
            ],
          });
        } else if (sysPrompt.includes('CanonicalAsset')) {
          content = JSON.stringify({
            core_angle: '以门到门通勤耗时与稳定性对比拆解冬季效率工具选择策略',
            headline: '冬季通勤效率实测清单',
            key_points: [
              '以门到门总时长与准点率评估通勤方案',
              '3-5公里短途优先轻量化装备与防风路线',
              '雨雪天气提前切换轨道交通与备选方案',
              '用一页检查清单降低早晨决策消耗',
            ],
            body_outline:
              '卡片1提出冬季通勤痛点；卡片2拆解门到门耗时构成；卡片3给出分距离选择矩阵；卡片4提供晨间出发检查清单。',
            suggested_hashtags: ['冬季通勤', '效率工具', '职场清单', '时间管理'],
            target_card_count: 4,
          });
        } else if (userPrompt === 'ping') {
          content = 'pong';
        }

        res.writeHead(200, { 'Content-Type': 'application/json; charset=utf-8' });
        res.end(
          JSON.stringify({
            id: `chatcmpl-verify-${Date.now()}`,
            object: 'chat.completion',
            choices: [{ index: 0, message: { role: 'assistant', content }, finish_reason: 'stop' }],
          })
        );
        return;
      }

      res.writeHead(404, { 'Content-Type': 'application/json; charset=utf-8' });
      res.end(JSON.stringify({ error: { message: `Unhandled mock path ${urlPath}` } }));
    });
  });
  server.listen(port, '127.0.0.1');
}

function discoverBrowserExecutable() {
  const envOverride = process.env.BROWSER_EXECUTABLE_PATH || process.env.CHROME_PATH;
  if (envOverride && existsSync(envOverride)) return envOverride;
  const candidates =
    process.platform === 'win32'
      ? [
          join(process.env['ProgramFiles'] || 'C:\\Program Files', 'Google', 'Chrome', 'Application', 'chrome.exe'),
          join(
            process.env['ProgramFiles(x86)'] || 'C:\\Program Files (x86)',
            'Google',
            'Chrome',
            'Application',
            'chrome.exe'
          ),
          join(process.env.LOCALAPPDATA || '', 'Google', 'Chrome', 'Application', 'chrome.exe'),
          join(process.env['ProgramFiles(x86)'] || 'C:\\Program Files (x86)', 'Microsoft', 'Edge', 'Application', 'msedge.exe'),
          join(process.env['ProgramFiles'] || 'C:\\Program Files', 'Microsoft', 'Edge', 'Application', 'msedge.exe'),
        ]
      : [
          '/usr/bin/google-chrome',
          '/usr/bin/google-chrome-stable',
          '/usr/bin/chromium',
          '/usr/bin/chromium-browser',
        ];
  for (const candidate of candidates) {
    if (candidate && existsSync(candidate)) return candidate;
  }
  throw new Error('No system Chrome/Edge executable found. Set BROWSER_EXECUTABLE_PATH.');
}

function loadPlaywright() {
  const requireFromSidecar = createRequire(join(REPO_ROOT, 'web', 'packages', 'sidecar', 'package.json'));
  return requireFromSidecar('playwright-core');
}

async function cmdLaunch(args) {
  buildMissingArtifacts();
  const serverBin = findServerBinary();
  if (!serverBin) throw new Error('account-control-server binary missing after build.');

  const runId = typeof args['run-id'] === 'string' ? args['run-id'] : `run-${Date.now()}-${randomBytes(2).toString('hex')}`;
  const runDir = join(tmpdir(), `ac-verify-${runId}`);
  const dataDir = join(runDir, 'data');
  const logsDir = join(runDir, 'logs');
  const evidenceDir =
    typeof args['evidence-dir'] === 'string'
      ? resolve(args['evidence-dir'])
      : join(tmpdir(), 'ac-verify-evidence', runId);

  mkdirSync(dataDir, { recursive: true });
  mkdirSync(logsDir, { recursive: true });
  mkdirSync(evidenceDir, { recursive: true });

  const apiPort = await getFreePort();
  const consolePort = await getFreePort();
  const withMockAi = !args['no-mock-ai'];
  const embeddingMode = typeof args['mock-embedding'] === 'string' ? args['mock-embedding'] : '404';
  const mockAiPort = withMockAi ? await getFreePort() : null;

  const masterKey = randomBytes(32).toString('base64');
  const serverLogPath = join(logsDir, 'server.log');

  const serverEnv = {
    ...process.env,
    ACCOUNT_CONTROL_MASTER_KEY: masterKey,
    ACCOUNT_CONTROL_BIND: `127.0.0.1:${apiPort}`,
    ACCOUNT_CONTROL_DATA_DIR: dataDir,
    ACCOUNT_CONTROL_SIDECAR_CMD: `node ${SIDECAR_BUNDLE}`,
    XHS_BROWSER_RUNNER_CMD: `node ${SIDECAR_BUNDLE} browser`,
    CARD_RENDERER_CMD: `node ${SIDECAR_BUNDLE} card-render`,
    RUST_LOG: 'account_control_core=info,account_control_server=info',
  };
  for (const key of Object.keys(serverEnv)) {
    if (key.startsWith('AI_')) {
      delete serverEnv[key];
    }
  }

  const serverLogFd = openSync(serverLogPath, 'a');
  const serverProc = spawn(serverBin, [], {
    cwd: runDir,
    env: serverEnv,
    detached: true,
    windowsHide: true,
    stdio: ['ignore', serverLogFd, serverLogFd],
  });
  closeSync(serverLogFd);
  serverProc.unref();

  const proxyProc = spawn(
    process.execPath,
    [__filename, '_proxy-daemon', '--port', String(consolePort), '--api-port', String(apiPort)],
    {
      cwd: REPO_ROOT,
      detached: true,
      windowsHide: true,
      stdio: 'ignore',
    }
  );
  proxyProc.unref();

  let mockAiProc = null;
  if (withMockAi && mockAiPort) {
    mockAiProc = spawn(
      process.execPath,
      [__filename, '_mock-ai-daemon', '--port', String(mockAiPort), '--embedding-mode', embeddingMode],
      {
        cwd: REPO_ROOT,
        detached: true,
        windowsHide: true,
        stdio: 'ignore',
      }
    );
    mockAiProc.unref();
  }

  const state = {
    run_id: runId,
    repo_root: REPO_ROOT,
    run_dir: runDir,
    data_dir: dataDir,
    evidence_dir: evidenceDir,
    server_log: serverLogPath,
    console_url: `http://127.0.0.1:${consolePort}`,
    api_base_url: `http://127.0.0.1:${apiPort}/api/v1`,
    mock_ai_base_url: mockAiPort ? `http://127.0.0.1:${mockAiPort}/v1` : null,
    mock_embedding_mode: withMockAi ? embeddingMode : null,
    pids: {
      server: serverProc.pid,
      proxy: proxyProc.pid,
      mock_ai: mockAiProc ? mockAiProc.pid : null,
    },
    started_at: new Date().toISOString(),
  };

  const statePath = join(runDir, 'instance.json');
  writeFileSync(statePath, JSON.stringify(state, null, 2), 'utf8');

  try {
    await waitForReady(`${state.api_base_url}/health`, (status, text) => {
      if (status !== 200) return false;
      const body = JSON.parse(text);
      return body.status === 'ok' && body.recovery_required === false;
    });
    await waitForReady(`${state.api_base_url}/adapter-packs`, (status, text) => {
      if (status !== 200) return false;
      const body = JSON.parse(text);
      return typeof body.active_version === 'string' && body.active_version.length > 0;
    });
    await waitForReady(state.console_url, (status, text) => status === 200 && text.includes('root'));
  } catch (err) {
    killPidTree(state.pids.server);
    killPidTree(state.pids.proxy);
    killPidTree(state.pids.mock_ai);
    throw err;
  }

  console.log(JSON.stringify({ ok: true, state_path: statePath, ...state }, null, 2));
}

async function cmdDoctor(args) {
  const statePath = resolve(String(args.state || ''));
  const state = JSON.parse(readFileSync(statePath, 'utf8'));

  const checks = {
    server_pid_alive: isPidAlive(state.pids.server),
    proxy_pid_alive: isPidAlive(state.pids.proxy),
    mock_ai_pid_alive: state.pids.mock_ai ? isPidAlive(state.pids.mock_ai) : true,
    isolated_data_dir: state.data_dir.startsWith(tmpdir()),
    health_ok: false,
    version: null,
    recovery_required: null,
    adapter_pack_version: null,
    console_reachable: false,
  };

  try {
    const hResp = await fetch(`${state.api_base_url}/health`, { signal: AbortSignal.timeout(3_000) });
    if (hResp.ok) {
      const h = await hResp.json();
      checks.health_ok = h.status === 'ok';
      checks.version = h.version;
      checks.recovery_required = h.recovery_required;
    }
    const pResp = await fetch(`${state.api_base_url}/adapter-packs`, { signal: AbortSignal.timeout(3_000) });
    if (pResp.ok) {
      const p = await pResp.json();
      checks.adapter_pack_version = p.active_version;
    }
    const cResp = await fetch(state.console_url, { signal: AbortSignal.timeout(3_000) });
    const html = await cResp.text();
    checks.console_reachable = cResp.ok && html.includes('<div id="root">');
  } catch (err) {
    checks.error = err instanceof Error ? err.message : String(err);
  }

  const ok =
    checks.server_pid_alive &&
    checks.proxy_pid_alive &&
    checks.mock_ai_pid_alive &&
    checks.isolated_data_dir &&
    checks.health_ok &&
    checks.recovery_required === false &&
    Boolean(checks.adapter_pack_version) &&
    checks.console_reachable;

  console.log(
    JSON.stringify(
      {
        ok,
        run_id: state.run_id,
        console_url: state.console_url,
        api_base_url: state.api_base_url,
        data_dir: state.data_dir,
        evidence_dir: state.evidence_dir,
        checks,
      },
      null,
      2
    )
  );
  if (!ok) process.exit(1);
}

function resolveApiUrl(state, rawPath) {
  const normalized = rawPath.startsWith('/') ? rawPath : `/${rawPath}`;
  if (normalized.startsWith('/api/v1')) {
    return `${state.console_url}${normalized}`;
  }
  return `${state.api_base_url}${normalized}`;
}

async function cmdApi(args) {
  const statePath = resolve(String(args.state || ''));
  const state = JSON.parse(readFileSync(statePath, 'utf8'));
  const method = String(args.method || 'GET').toUpperCase();
  const path = String(args.path || '/health');
  const url = resolveApiUrl(state, path);

  const init = { method, headers: { Accept: 'application/json' } };
  if (typeof args.body === 'string') {
    init.headers['Content-Type'] = 'application/json';
    init.body = args.body;
  }
  const resp = await fetch(url, init);
  const text = await resp.text();
  let json = null;
  try {
    json = JSON.parse(text);
  } catch {
    json = text;
  }
  console.log(JSON.stringify({ status: resp.status, ok: resp.ok, url, body: json }, null, 2));
  if (!resp.ok) process.exit(1);
}

function interpolateTemplates(value, vars) {
  if (typeof value === 'string') {
    return value.replace(/\{\{([a-zA-Z0-9_]+)\}\}/g, (_, k) => (k in vars ? String(vars[k]) : `{{${k}}}`));
  }
  if (Array.isArray(value)) return value.map((item) => interpolateTemplates(item, vars));
  if (value && typeof value === 'object') {
    const out = {};
    for (const [k, v] of Object.entries(value)) {
      out[k] = interpolateTemplates(v, vars);
    }
    return out;
  }
  return value;
}

async function cmdBrowser(args) {
  const statePath = resolve(String(args.state || ''));
  const state = JSON.parse(readFileSync(statePath, 'utf8'));
  const scriptPath = resolve(String(args.script || ''));
  const featureId = typeof args.feature === 'string' ? args.feature : 'ad-hoc';
  const entryPoint = typeof args.entry === 'string' ? args.entry : 'console-ui';

  const rawScript = JSON.parse(readFileSync(scriptPath, 'utf8'));
  const vars = {
    CONSOLE_URL: state.console_url,
    API_BASE_URL: state.api_base_url,
    MOCK_AI_BASE_URL: state.mock_ai_base_url || '',
    EVIDENCE_DIR: state.evidence_dir,
  };
  const steps = interpolateTemplates(Array.isArray(rawScript) ? rawScript : rawScript.steps || [], vars);

  const featureDir = join(state.evidence_dir, featureId);
  mkdirSync(featureDir, { recursive: true });

  const { chromium } = loadPlaywright();
  const executablePath = discoverBrowserExecutable();
  const browser = await chromium.launch({
    executablePath,
    headless: true,
    args: ['--no-sandbox', '--disable-dev-shm-usage', '--disable-gpu'],
  });

  const consoleErrors = [];
  const failedResponses = [];
  const stepResults = [];
  let page = null;

  try {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    page = await context.newPage();
    page.on('console', (msg) => {
      if (msg.type() === 'error') consoleErrors.push(msg.text());
    });
    page.on('pageerror', (err) => {
      consoleErrors.push(err.message);
    });
    page.on('response', (resp) => {
      if (resp.url().includes('/api/v1/') && resp.status() >= 400) {
        failedResponses.push({ url: resp.url(), status: resp.status() });
      }
    });

    await page.goto(state.console_url, { waitUntil: 'networkidle' });
    await page.getByText('Rust 核心在线').waitFor({ timeout: 15_000 });

    for (let i = 0; i < steps.length; i += 1) {
      const step = steps[i];
      const timeout = step.timeout_ms || 30_000;
      const locate = () => {
        if (step.role) {
          return page.getByRole(step.role, step.name ? { name: step.name, exact: Boolean(step.exact) } : undefined);
        }
        if (step.label) return page.getByLabel(step.label, { exact: Boolean(step.exact) });
        if (step.placeholder) return page.getByPlaceholder(step.placeholder);
        if (step.text) return page.getByText(step.text, { exact: Boolean(step.exact) });
        if (step.selector) return page.locator(step.selector);
        throw new Error(`Step ${i} (${step.action}) requires role, label, placeholder, text, or selector.`);
      };

      const target = ['goto', 'wait_text', 'screenshot', 'aria_snapshot', 'api_assert', 'reload'].includes(step.action)
        ? null
        : typeof step.index === 'number'
          ? locate().nth(step.index)
          : locate().first();

      switch (step.action) {
        case 'click':
          await target.click({ timeout });
          break;
        case 'fill':
          await target.fill(String(step.value ?? ''), { timeout });
          break;
        case 'select':
          await target.selectOption(String(step.value ?? ''), { timeout });
          break;
        case 'check':
          await target.check({ timeout });
          break;
        case 'wait_text':
          await page.getByText(String(step.text), { exact: Boolean(step.exact) }).first().waitFor({ timeout });
          break;
        case 'reload':
          await page.reload({ waitUntil: 'networkidle' });
          await page.getByText('Rust 核心在线').waitFor({ timeout: 15_000 });
          break;
        case 'screenshot': {
          const outPath = join(featureDir, step.filename || `step-${i + 1}.png`);
          await page.screenshot({ path: outPath, fullPage: step.full_page !== false });
          stepResults.push({ step: i + 1, action: 'screenshot', path: outPath });
          continue;
        }
        case 'aria_snapshot': {
          const outPath = join(featureDir, step.filename || `step-${i + 1}.aria.txt`);
          const snapshot = await page.locator('body').ariaSnapshot();
          writeFileSync(outPath, snapshot, 'utf8');
          stepResults.push({ step: i + 1, action: 'aria_snapshot', path: outPath });
          continue;
        }
        case 'api_assert': {
          const url = resolveApiUrl(state, String(step.path || '/health'));
          const resp = await fetch(url);
          const text = await resp.text();
          let body = text;
          try {
            body = text ? JSON.parse(text) : null;
          } catch {
            body = text;
          }
          const outPath = join(featureDir, step.filename || `api-assert-${i + 1}.json`);
          writeFileSync(outPath, JSON.stringify({ url, status: resp.status, body }, null, 2), 'utf8');
          if (step.expected_status && resp.status !== step.expected_status) {
            throw new Error(`api_assert ${url} expected status ${step.expected_status}, got ${resp.status}`);
          }
          if (step.contains_text && !JSON.stringify(body).includes(step.contains_text)) {
            throw new Error(`api_assert ${url} body missing substring "${step.contains_text}"`);
          }
          stepResults.push({ step: i + 1, action: 'api_assert', url, status: resp.status, path: outPath });
          continue;
        }
        default:
          throw new Error(`Unsupported step action: ${step.action}`);
      }

      stepResults.push({ step: i + 1, action: step.action, ok: true });
    }

    if (existsSync(state.server_log)) {
      const logDest = join(featureDir, 'server.log');
      writeFileSync(logDest, readFileSync(state.server_log, 'utf8'), 'utf8');
    }

    const proof = {
      ok: consoleErrors.length === 0 && failedResponses.length === 0,
      feature_id: featureId,
      entry_point: entryPoint,
      run_id: state.run_id,
      console_url: state.console_url,
      evidence_dir: featureDir,
      console_errors: consoleErrors,
      failed_api_responses: failedResponses,
      steps: stepResults,
      verified_at: new Date().toISOString(),
    };
    const proofPath = join(featureDir, 'proof.json');
    writeFileSync(proofPath, JSON.stringify(proof, null, 2), 'utf8');
    console.log(JSON.stringify(proof, null, 2));
    if (!proof.ok) process.exit(1);
  } catch (err) {
    try {
      const failPng = join(featureDir, 'failure.png');
      if (page) {
        await page.screenshot({ path: failPng, fullPage: true });
      }
      const bodyText = page ? (await page.locator('body').innerText()).slice(0, 1200) : '';
      const serverTail = existsSync(state.server_log)
        ? readFileSync(state.server_log, 'utf8').slice(-1500)
        : '';
      console.error(
        JSON.stringify(
          {
            ok: false,
            feature_id: featureId,
            error: err instanceof Error ? err.message : String(err),
            failure_screenshot: failPng,
            console_errors: consoleErrors,
            failed_api_responses: failedResponses,
            visible_text_preview: bodyText,
            server_log_tail: serverTail,
          },
          null,
          2
        )
      );
    } catch {
      // ignore secondary diagnostic failure
    }
    throw err;
  } finally {
    await browser.close();
  }
}

async function cmdCleanup(args) {
  const statePath = resolve(String(args.state || ''));
  if (!existsSync(statePath)) {
    console.log(JSON.stringify({ ok: true, already_cleaned: true, state_path: statePath }));
    return;
  }
  const state = JSON.parse(readFileSync(statePath, 'utf8'));
  killPidTree(state.pids.server);
  killPidTree(state.pids.proxy);
  killPidTree(state.pids.mock_ai);

  await new Promise((r) => setTimeout(r, 500));

  let runDirRemoved = false;
  if (state.run_dir && state.run_dir.startsWith(tmpdir()) && existsSync(state.run_dir)) {
    rmSync(state.run_dir, { recursive: true, force: true });
    runDirRemoved = !existsSync(state.run_dir);
  }

  const evidenceSurvives = Boolean(state.evidence_dir && existsSync(state.evidence_dir));
  console.log(
    JSON.stringify(
      {
        ok: true,
        run_id: state.run_id,
        killed_pids: state.pids,
        run_dir_removed: runDirRemoved,
        evidence_dir: state.evidence_dir,
        evidence_survives: evidenceSurvives,
      },
      null,
      2
    )
  );
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  const cmd = args._[0];

  if (cmd === '_proxy-daemon') {
    startProxyDaemon(Number(args.port), Number(args['api-port']));
    return;
  }
  if (cmd === '_mock-ai-daemon') {
    startMockAiDaemon(Number(args.port), String(args['embedding-mode'] || '404'));
    return;
  }

  switch (cmd) {
    case 'launch':
      await cmdLaunch(args);
      break;
    case 'doctor':
      await cmdDoctor(args);
      break;
    case 'api':
      await cmdApi(args);
      break;
    case 'browser':
      await cmdBrowser(args);
      break;
    case 'cleanup':
      await cmdCleanup(args);
      break;
    default:
      console.error('Usage: verify-ctl.mjs <launch|doctor|api|browser|cleanup> [options]');
      process.exit(2);
  }
}

main().catch((err) => {
  console.error(err instanceof Error ? err.stack || err.message : String(err));
  process.exit(1);
});
