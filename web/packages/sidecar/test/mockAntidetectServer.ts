import { spawn, type ChildProcess } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { chromium } from 'playwright-core';
import { discoverBuiltinBrowserExecutable } from '../src/backends.js';

export class MockAntidetectServer {
  private httpServer: Server;
  private browserProc: ChildProcess | null = null;
  private userDataDir = '';

  public apiBaseUrl = '';
  public cdpWsEndpoint = '';
  public adspowerStarts: string[] = [];
  public adspowerStops: string[] = [];
  public bitbrowserOpens: string[] = [];
  public bitbrowserCloses: string[] = [];

  constructor() {
    this.httpServer = createServer((req, res) => {
      void this.handleRequest(req, res);
    });
  }

  public async start(): Promise<{ apiBaseUrl: string; cdpWsEndpoint: string }> {
    const target = discoverBuiltinBrowserExecutable();
    this.userDataDir = mkdtempSync(join(tmpdir(), 'xhs-antidetect-cdp-'));

    const args = [
      '--headless=new',
      '--remote-debugging-port=0',
      `--user-data-dir=${this.userDataDir}`,
      '--no-first-run',
      '--no-default-browser-check',
      '--disable-gpu',
      '--disable-background-networking',
      '--password-store=basic',
      '--use-mock-keychain',
      '--disable-blink-features=AutomationControlled',
      'about:blank',
    ];
    if (process.env.XHS_RUNNER_NO_SANDBOX === '1') {
      args.push('--no-sandbox', '--disable-dev-shm-usage');
    }

    const childEnv = { ...process.env };
    delete childEnv.DBUS_SESSION_BUS_ADDRESS;

    const proc = spawn(target.executablePath, args, {
      stdio: ['ignore', 'pipe', 'pipe'],
      env: childEnv,
    });
    this.browserProc = proc;

    const activePortPath = join(this.userDataDir, 'DevToolsActivePort');
    const stderrWsUrl = await new Promise<string>((resolve, reject) => {
      let buffer = '';
      let settled = false;
      const finish = (wsUrl: string): void => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        clearInterval(portPoller);
        proc.stderr?.off('data', onData);
        resolve(wsUrl);
      };
      const fail = (err: Error): void => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        clearInterval(portPoller);
        proc.stderr?.off('data', onData);
        reject(err);
      };

      const timer = setTimeout(() => {
        fail(new Error(`Timed out waiting for CDP DevTools URL. stderr=${buffer}`));
      }, 30_000);

      const portPoller = setInterval(() => {
        if (!existsSync(activePortPath)) return;
        try {
          const lines = readFileSync(activePortPath, 'utf8')
            .split(/\r?\n/)
            .map((line) => line.trim())
            .filter(Boolean);
          if (lines.length >= 2 && /^\d+$/.test(lines[0])) {
            finish(`ws://127.0.0.1:${lines[0]}${lines[1]}`);
          }
        } catch {
          // Wait for Chrome to finish writing DevToolsActivePort
        }
      }, 150);

      const onData = (chunk: Buffer): void => {
        buffer += chunk.toString('utf8');
        const match = buffer.match(/DevTools listening on (ws:\/\/\S+)/);
        if (match && match[1]) {
          finish(match[1]);
        }
      };

      proc.stderr?.on('data', onData);
      proc.once('exit', (code) => {
        fail(new Error(`Mock CDP Chrome exited early with code ${String(code)}: ${buffer}`));
      });
    });

    const parsedWs = new URL(stderrWsUrl);
    const versionResp = await fetch(`http://127.0.0.1:${parsedWs.port}/json/version`, {
      signal: AbortSignal.timeout(5_000),
    });
    const versionJson = (await versionResp.json()) as { webSocketDebuggerUrl?: string };
    this.cdpWsEndpoint = versionJson.webSocketDebuggerUrl ?? stderrWsUrl;

    await new Promise<void>((resolve) => {
      this.httpServer.listen(0, '127.0.0.1', () => resolve());
    });
    const addr = this.httpServer.address() as AddressInfo;
    this.apiBaseUrl = `http://127.0.0.1:${addr.port}`;

    return {
      apiBaseUrl: this.apiBaseUrl,
      cdpWsEndpoint: this.cdpWsEndpoint,
    };
  }

  public async seedSessionCookie(baseUrl: string, token: string): Promise<void> {
    const parsed = new URL(baseUrl);
    const browser = await chromium.connectOverCDP(this.cdpWsEndpoint, { timeout: 10_000 });
    try {
      const ctx = browser.contexts()[0] ?? (await browser.newContext());
      await ctx.addCookies([
        {
          name: 'xhs_session',
          value: token,
          domain: parsed.hostname || '127.0.0.1',
          path: '/',
          httpOnly: false,
          secure: false,
          sameSite: 'Lax',
        },
      ]);
    } finally {
      await browser.close();
    }
  }

  public async stop(): Promise<void> {
    await new Promise<void>((resolve) => {
      this.httpServer.close(() => resolve());
    });

    if (this.browserProc && !this.browserProc.killed) {
      this.browserProc.kill();
      await new Promise<void>((resolve) => {
        const timer = setTimeout(resolve, 3_000);
        this.browserProc?.once('exit', () => {
          clearTimeout(timer);
          resolve();
        });
      });
    }
    this.browserProc = null;

    if (this.userDataDir && existsSync(this.userDataDir)) {
      try {
        rmSync(this.userDataDir, { recursive: true, force: true });
      } catch {
        // Windows may briefly hold lock files after browser exit
      }
    }
  }

  private readJson(req: IncomingMessage): Promise<Record<string, unknown>> {
    return new Promise((resolve) => {
      const chunks: Buffer[] = [];
      req.on('data', (chunk: Buffer) => chunks.push(chunk));
      req.on('end', () => {
        const raw = Buffer.concat(chunks).toString('utf8');
        if (!raw) {
          resolve({});
          return;
        }
        try {
          resolve(JSON.parse(raw) as Record<string, unknown>);
        } catch {
          resolve({});
        }
      });
    });
  }

  private sendJson(res: ServerResponse, status: number, payload: Record<string, unknown>): void {
    const buf = Buffer.from(JSON.stringify(payload), 'utf8');
    res.writeHead(status, {
      'Content-Type': 'application/json; charset=utf-8',
      'Content-Length': String(buf.length),
    });
    res.end(buf);
  }

  private async handleRequest(req: IncomingMessage, res: ServerResponse): Promise<void> {
    const url = new URL(req.url ?? '/', 'http://127.0.0.1');
    const method = (req.method ?? 'GET').toUpperCase();

    if (method === 'GET' && url.pathname === '/api/v1/browser/start') {
      const userId = url.searchParams.get('user_id') ?? '';
      this.adspowerStarts.push(userId);
      this.sendJson(res, 200, {
        code: 0,
        msg: 'success',
        data: {
          ws: {
            puppeteer: this.cdpWsEndpoint,
          },
        },
      });
      return;
    }

    if (method === 'GET' && url.pathname === '/api/v1/browser/stop') {
      const userId = url.searchParams.get('user_id') ?? '';
      this.adspowerStops.push(userId);
      this.sendJson(res, 200, { code: 0, msg: 'success' });
      return;
    }

    if (method === 'POST' && url.pathname === '/browser/open') {
      const body = await this.readJson(req);
      const id = String(body.id ?? '');
      this.bitbrowserOpens.push(id);
      this.sendJson(res, 200, {
        success: true,
        data: {
          http: new URL(this.cdpWsEndpoint).host,
        },
      });
      return;
    }

    if (method === 'POST' && url.pathname === '/browser/close') {
      const body = await this.readJson(req);
      const id = String(body.id ?? '');
      this.bitbrowserCloses.push(id);
      this.sendJson(res, 200, { success: true });
      return;
    }

    this.sendJson(res, 404, { code: 404, msg: 'not found' });
  }
}
