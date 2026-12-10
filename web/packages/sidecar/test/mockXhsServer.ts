import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import type { AddressInfo } from 'node:net';

export const VALID_SESSION_TOKEN = 'xhs_valid_session_token_v1';

export type MockServerMode =
  | 'normal'
  | 'auth_expired'
  | 'captcha_required'
  | 'account_risk'
  | 'selector_broken'
  | 'alternate_selectors'
  | 'custom_adapter_selectors'
  | 'submit_drop'
  | 'submit_timeout'
  | 'reconcile_500'
  | 'reconcile_404_dom';

export interface MockServerConfig {
  mode: MockServerMode;
  saveBeforeDrop?: boolean;
  submitDelayMs?: number;
  interactiveAutoLoginMs?: number | null;
  egressProbeStatus?: number;
  egressProbePayload?: Record<string, unknown> | string;
}

export interface SavedDraftRecord {
  draft_id: string;
  idempotency_key: string;
  title: string;
  body: string;
  hashtags: string[];
  image_file_ids: string[];
  ai_disclosure_enabled: boolean;
  save_as_draft: boolean;
}

export interface RequestLogEntry {
  method: string;
  path: string;
  idempotencyHeader?: string;
}

export class MockXhsCreatorServer {
  private server: Server;
  private draftSeq = 0;
  private uploadSeq = 0;

  public config: MockServerConfig;
  public drafts: SavedDraftRecord[] = [];
  public uploads: Array<Record<string, unknown>> = [];
  public requestLog: RequestLogEntry[] = [];
  public baseUrl = '';

  constructor(config?: Partial<MockServerConfig>) {
    this.config = {
      mode: config?.mode ?? 'normal',
      saveBeforeDrop: config?.saveBeforeDrop ?? true,
      submitDelayMs: config?.submitDelayMs ?? 0,
      interactiveAutoLoginMs: config?.interactiveAutoLoginMs ?? null,
      egressProbeStatus: config?.egressProbeStatus ?? 200,
      egressProbePayload: config?.egressProbePayload ?? {
        ip: '203.0.113.42',
        countryCode: 'JP',
        timezone: 'Asia/Tokyo',
        hosting: false,
      },
    };
    this.server = createServer((req, res) => {
      void this.handleRequest(req, res);
    });
  }

  public reset(config?: Partial<MockServerConfig>): void {
    this.config = {
      mode: config?.mode ?? 'normal',
      saveBeforeDrop: config?.saveBeforeDrop ?? true,
      submitDelayMs: config?.submitDelayMs ?? 0,
      interactiveAutoLoginMs: config?.interactiveAutoLoginMs ?? null,
      egressProbeStatus: config?.egressProbeStatus ?? 200,
      egressProbePayload: config?.egressProbePayload ?? {
        ip: '203.0.113.42',
        countryCode: 'JP',
        timezone: 'Asia/Tokyo',
        hosting: false,
      },
    };
    this.drafts = [];
    this.uploads = [];
    this.requestLog = [];
    this.draftSeq = 0;
    this.uploadSeq = 0;
  }

  public async start(): Promise<string> {
    await new Promise<void>((resolve) => {
      this.server.listen(0, '127.0.0.1', () => resolve());
    });
    const addr = this.server.address() as AddressInfo;
    this.baseUrl = `http://127.0.0.1:${addr.port}`;
    return this.baseUrl;
  }

  public async stop(): Promise<void> {
    await new Promise<void>((resolve) => {
      this.server.close(() => resolve());
    });
  }

  private nextDraftId(): string {
    this.draftSeq += 1;
    return `xhs_draft_${String(this.draftSeq).padStart(4, '0')}`;
  }

  private nextFileId(): string {
    this.uploadSeq += 1;
    return `xhs_img_${String(this.uploadSeq).padStart(4, '0')}`;
  }

  private isAuthenticated(req: IncomingMessage): boolean {
    if (this.config.mode === 'auth_expired') {
      return false;
    }
    const cookieHeader = req.headers.cookie ?? '';
    return cookieHeader
      .split(';')
      .map((part) => part.trim())
      .some((pair) => pair === `xhs_session=${VALID_SESSION_TOKEN}`);
  }

  private readJsonBody(req: IncomingMessage): Promise<Record<string, unknown>> {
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
          const parsed: unknown = JSON.parse(raw);
          resolve(
            parsed && typeof parsed === 'object' && !Array.isArray(parsed)
              ? (parsed as Record<string, unknown>)
              : {}
          );
        } catch {
          resolve({});
        }
      });
    });
  }

  private sendHtml(res: ServerResponse, status: number, html: string): void {
    const buf = Buffer.from(html, 'utf8');
    res.writeHead(status, {
      'Content-Type': 'text/html; charset=utf-8',
      'Content-Length': String(buf.length),
    });
    res.end(buf);
  }

  private sendJson(
    res: ServerResponse,
    status: number,
    payload: Record<string, unknown>,
    extraHeaders?: Record<string, string>
  ): void {
    const buf = Buffer.from(JSON.stringify(payload), 'utf8');
    res.writeHead(status, {
      'Content-Type': 'application/json; charset=utf-8',
      'Content-Length': String(buf.length),
      ...(extraHeaders ?? {}),
    });
    res.end(buf);
  }

  private async handleRequest(req: IncomingMessage, res: ServerResponse): Promise<void> {
    const url = new URL(req.url ?? '/', 'http://127.0.0.1');
    const path = url.pathname;
    const method = (req.method ?? 'GET').toUpperCase();

    if (method === 'GET') {
      this.requestLog.push({ method, path });
      this.handleGet(req, res, path);
      return;
    }

    if (method === 'POST') {
      const body = await this.readJsonBody(req);
      const idemHeader = req.headers['x-idempotency-key'];
      this.requestLog.push({
        method,
        path,
        idempotencyHeader: typeof idemHeader === 'string' ? idemHeader : undefined,
      });
      await this.handlePost(req, res, path, body);
      return;
    }

    this.sendJson(res, 405, { code: 405, msg: 'method not allowed' });
  }

  private handleGet(req: IncomingMessage, res: ServerResponse, path: string): void {
    if (path === '/egress-probe') {
      const status = this.config.egressProbeStatus ?? 200;
      const payload = this.config.egressProbePayload ?? {};
      if (typeof payload === 'string') {
        res.writeHead(status, { 'Content-Type': 'text/plain; charset=utf-8' });
        res.end(payload);
      } else {
        this.sendJson(res, status, payload);
      }
      return;
    }

    if (path === '/login') {
      this.sendHtml(res, 200, buildLoginHtml(this.config.interactiveAutoLoginMs ?? null));
      return;
    }

    if (path === '/api/galaxy/user/info') {
      if (this.config.mode === 'captcha_required') {
        this.sendJson(res, 461, {
          code: 300011,
          error_code: 'captcha_required',
          msg: '安全验证',
        });
        return;
      }
      if (this.config.mode === 'account_risk') {
        this.sendJson(res, 403, {
          code: 300012,
          error_code: 'account_risk',
          msg: '账号异常',
        });
        return;
      }
      if (!this.isAuthenticated(req)) {
        this.sendJson(res, 401, {
          code: -100,
          error_code: 'auth_expired',
          msg: '登录已过期',
        });
        return;
      }
      this.sendJson(
        res,
        200,
        { code: 0, success: true, data: { user_id: 'xhs_creator_001' } },
        { 'Set-Cookie': 'xhs_session_refreshed=1; Path=/' }
      );
      return;
    }

    if (path === '/api/galaxy/creator/note/drafts') {
      if (this.config.mode === 'reconcile_500') {
        this.sendJson(res, 500, { code: 500, msg: 'internal server error' });
        return;
      }
      if (this.config.mode === 'reconcile_404_dom') {
        this.sendJson(res, 404, { code: 404, msg: 'draft list endpoint moved' });
        return;
      }
      if (this.config.mode === 'captcha_required') {
        this.sendJson(res, 461, {
          code: 300011,
          error_code: 'captcha_required',
          msg: '安全验证',
        });
        return;
      }
      if (!this.isAuthenticated(req)) {
        this.sendJson(res, 401, {
          code: -100,
          error_code: 'auth_expired',
          msg: '登录已过期',
        });
        return;
      }
      this.sendJson(res, 200, { code: 0, success: true, data: { drafts: this.drafts } });
      return;
    }

    if (this.config.mode === 'captcha_required') {
      this.sendHtml(res, 200, buildCaptchaHtml());
      return;
    }

    if (this.config.mode === 'account_risk') {
      this.sendHtml(res, 200, buildRiskHtml());
      return;
    }

    if (!this.isAuthenticated(req)) {
      res.writeHead(302, { Location: '/login', 'Content-Length': '0' });
      res.end();
      return;
    }

    if (path === '/publish/publish') {
      this.sendHtml(res, 200, buildPublishHtml(this.config.mode));
      return;
    }

    if (path === '/new/note-manager') {
      this.sendHtml(res, 200, buildDraftBoxHtml(this.drafts));
      return;
    }

    if (path === '/new/home' || path === '/') {
      this.sendHtml(res, 200, buildHomeHtml());
      return;
    }

    this.sendJson(res, 404, { code: 404, msg: 'not found' });
  }

  private async handlePost(
    req: IncomingMessage,
    res: ServerResponse,
    path: string,
    body: Record<string, unknown>
  ): Promise<void> {
    if (path === '/api/galaxy/login/confirm') {
      this.sendJson(
        res,
        200,
        { code: 0, success: true },
        { 'Set-Cookie': `xhs_session=${VALID_SESSION_TOKEN}; Path=/` }
      );
      return;
    }

    if (!this.isAuthenticated(req)) {
      this.sendJson(res, 401, { code: -100, error_code: 'auth_expired', msg: '登录已过期' });
      return;
    }

    if (path === '/api/galaxy/creator/media/upload') {
      const fileId = this.nextFileId();
      this.uploads.push({
        file_id: fileId,
        filename: body.filename,
        mime_type: body.mime_type,
        has_content: Boolean(body.content_base64 || body.size),
      });
      this.sendJson(res, 200, { code: 0, success: true, data: { file_id: fileId } });
      return;
    }

    if (path === '/api/galaxy/creator/note/draft') {
      const idemHeader = req.headers['x-idempotency-key'];
      const idemKey =
        (typeof body.idempotency_key === 'string' && body.idempotency_key) ||
        (typeof idemHeader === 'string' ? idemHeader : '') ||
        '';
      const draftRecordBase = {
        idempotency_key: idemKey,
        title: typeof body.title === 'string' ? body.title : '',
        body: typeof body.body === 'string' ? body.body : '',
        hashtags: Array.isArray(body.hashtags) ? body.hashtags.map(String) : [],
        image_file_ids: Array.isArray(body.image_file_ids) ? body.image_file_ids.map(String) : [],
        ai_disclosure_enabled: Boolean(body.ai_disclosure_enabled),
        save_as_draft: body.save_as_draft !== undefined ? Boolean(body.save_as_draft) : true,
      };

      if (this.config.mode === 'submit_drop') {
        if (this.config.saveBeforeDrop) {
          this.drafts.push({ draft_id: this.nextDraftId(), ...draftRecordBase });
        }
        req.socket.destroy();
        return;
      }

      if (this.config.mode === 'submit_timeout') {
        if (this.config.saveBeforeDrop) {
          this.drafts.push({ draft_id: this.nextDraftId(), ...draftRecordBase });
        }
        await new Promise((resolve) => setTimeout(resolve, this.config.submitDelayMs || 3_000));
        if (!res.destroyed) {
          this.sendJson(res, 200, { code: 0, data: { draft_id: 'late_draft' } });
        }
        return;
      }

      const draftId = this.nextDraftId();
      this.drafts.push({ draft_id: draftId, ...draftRecordBase });
      this.sendJson(
        res,
        200,
        { code: 0, success: true, data: { draft_id: draftId } },
        { 'Set-Cookie': `xhs_last_draft=${draftId}; Path=/` }
      );
      return;
    }

    this.sendJson(res, 404, { code: 404, msg: 'not found' });
  }
}

export function makeValidStorageState(baseUrl: string): Record<string, unknown> {
  const parsed = new URL(baseUrl);
  return {
    cookies: [
      {
        name: 'xhs_session',
        value: VALID_SESSION_TOKEN,
        domain: parsed.hostname || '127.0.0.1',
        path: '/',
        httpOnly: false,
        secure: false,
        sameSite: 'Lax',
      },
    ],
    origins: [],
  };
}

function buildPublishHtml(mode: MockServerMode): string {
  if (mode === 'selector_broken') {
    return `<!doctype html>
<html lang="zh-CN">
<head><meta charset="utf-8"><title>小红书创作服务平台 - 发布</title></head>
<body>
  <main>
    <h1>新版发布页（DOM 结构已变更）</h1>
    <div id="refactored-editor-v9">Legacy inputs removed</div>
  </main>
</body>
</html>`;
  }

  if (mode === 'alternate_selectors') {
    return `<!doctype html>
<html lang="zh-CN">
<head><meta charset="utf-8"><title>小红书创作服务平台 - 备选选择器</title></head>
<body>
  <main>
    <h1>图文草稿编辑器（备选 DOM）</h1>
    <input class="upload-input" type="file" accept="image/*" multiple />
    <div id="upload-list"></div>
    <input class="d-text" placeholder="填写标题会有更多赞哦" />
    <div class="ql-editor" contenteditable="true"></div>
    <div class="ai-disclosure-toggle"><input type="checkbox" /></div>
    <button type="button">存草稿</button>
    <div id="draft-result"></div>
  </main>
  <script>
    const uploadedFileIds = [];
    const uploadInput = document.querySelector('input.upload-input');
    const uploadList = document.getElementById('upload-list');
    uploadInput.addEventListener('change', async (e) => {
      uploadList.innerHTML = '';
      uploadedFileIds.length = 0;
      for (const file of e.target.files) {
        const resp = await fetch('/api/galaxy/creator/media/upload', {
          method: 'POST',
          credentials: 'include',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ filename: file.name, size: file.size }),
        });
        const data = await resp.json();
        uploadedFileIds.push(data.data.file_id);
        const item = document.createElement('div');
        item.className = 'upload-success';
        item.textContent = file.name;
        uploadList.appendChild(item);
      }
    });
    document.querySelector('button').addEventListener('click', async () => {
      const title = document.querySelector('input.d-text').value;
      const body = document.querySelector('.ql-editor').innerText;
      const aiDisclosure = document.querySelector('.ai-disclosure-toggle input').checked;
      await fetch('/api/galaxy/creator/note/draft', {
        method: 'POST',
        credentials: 'include',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          title,
          body,
          hashtags: [],
          image_file_ids: uploadedFileIds,
          ai_disclosure_enabled: aiDisclosure,
          save_as_draft: true,
        }),
      });
    });
  </script>
</body>
</html>`;
  }

  if (mode === 'custom_adapter_selectors') {
    return `<!doctype html>
<html lang="zh-CN">
<head><meta charset="utf-8"><title>小红书新版 V2 发布页</title></head>
<body>
  <main>
    <input data-v2="upload" type="file" multiple />
    <div id="upload-list"></div>
    <input data-v2="title" />
    <textarea data-v2="body"></textarea>
    <input data-v2="ai" type="checkbox" />
    <button data-v2="save" type="button">保存草稿V2</button>
  </main>
  <script>
    const uploadedFileIds = [];
    document.querySelector('[data-v2="upload"]').addEventListener('change', async (e) => {
      uploadedFileIds.length = 0;
      for (const file of e.target.files) {
        const resp = await fetch('/api/galaxy/creator/media/upload', {
          method: 'POST',
          credentials: 'include',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ filename: file.name, size: file.size }),
        });
        const data = await resp.json();
        uploadedFileIds.push(data.data.file_id);
        const item = document.createElement('div');
        item.setAttribute('data-v2', 'uploaded');
        document.getElementById('upload-list').appendChild(item);
      }
    });
    document.querySelector('[data-v2="save"]').addEventListener('click', async () => {
      await fetch('/api/galaxy/creator/note/draft', {
        method: 'POST',
        credentials: 'include',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          title: document.querySelector('[data-v2="title"]').value,
          body: document.querySelector('[data-v2="body"]').value,
          hashtags: [],
          image_file_ids: uploadedFileIds,
          ai_disclosure_enabled: document.querySelector('[data-v2="ai"]').checked,
          save_as_draft: true,
        }),
      });
    });
  </script>
</body>
</html>`;
  }

  return `<!doctype html>
<html lang="zh-CN">
<head><meta charset="utf-8"><title>小红书创作服务平台 - 图文发布</title></head>
<body>
  <main>
    <h1>图文草稿编辑器</h1>
    <input data-testid="xhs-image-upload" type="file" accept="image/*" multiple />
    <div id="upload-list"></div>
    <input data-testid="xhs-title-input" placeholder="填写标题会有更多赞哦" />
    <textarea data-testid="xhs-body-editor" name="body" placeholder="输入正文"></textarea>
    <input data-testid="xhs-hashtag-input" placeholder="话题标签" />
    <label>
      <input data-testid="xhs-ai-disclosure" type="checkbox" />
      <span>内容由 AI 辅助生成声明</span>
    </label>
    <input data-testid="xhs-idempotency-key" type="hidden" value="" />
    <button data-testid="xhs-save-draft-btn" type="button">暂存离开</button>
    <div id="draft-result"></div>
  </main>
  <script>
    const uploadedFileIds = [];
    const uploadInput = document.querySelector('[data-testid="xhs-image-upload"]');
    const uploadList = document.getElementById('upload-list');

    uploadInput.addEventListener('change', async (e) => {
      uploadList.innerHTML = '';
      uploadedFileIds.length = 0;
      for (const file of e.target.files) {
        const resp = await fetch('/api/galaxy/creator/media/upload', {
          method: 'POST',
          credentials: 'include',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ filename: file.name, size: file.size }),
        });
        const data = await resp.json();
        uploadedFileIds.push(data.data.file_id);
        const item = document.createElement('div');
        item.setAttribute('data-testid', 'uploaded-image-item');
        item.textContent = file.name;
        uploadList.appendChild(item);
      }
    });

    document.querySelector('[data-testid="xhs-save-draft-btn"]').addEventListener('click', async () => {
      const title = document.querySelector('[data-testid="xhs-title-input"]').value;
      const body = document.querySelector('[data-testid="xhs-body-editor"]').value;
      const rawTags = document.querySelector('[data-testid="xhs-hashtag-input"]').value.trim();
      const hashtags = rawTags ? rawTags.split(/\\s+/) : [];
      const aiDisclosure = document.querySelector('[data-testid="xhs-ai-disclosure"]').checked;
      const idempotencyKey = document.querySelector('[data-testid="xhs-idempotency-key"]').value;

      const resp = await fetch('/api/galaxy/creator/note/draft', {
        method: 'POST',
        credentials: 'include',
        headers: {
          'Content-Type': 'application/json',
          ...(idempotencyKey ? { 'X-Idempotency-Key': idempotencyKey } : {}),
        },
        body: JSON.stringify({
          idempotency_key: idempotencyKey,
          title,
          body,
          hashtags,
          image_file_ids: uploadedFileIds,
          ai_disclosure_enabled: aiDisclosure,
          save_as_draft: true,
        }),
      });
      const data = await resp.json();
      if (data && data.data && data.data.draft_id) {
        const el = document.createElement('div');
        el.setAttribute('data-testid', 'xhs-draft-saved-id');
        el.textContent = data.data.draft_id;
        document.getElementById('draft-result').appendChild(el);
      }
    });
  </script>
</body>
</html>`;
}

function buildLoginHtml(autoLoginMs: number | null): string {
  const autoScript =
    autoLoginMs !== null
      ? `<script>
    setTimeout(async () => {
      await fetch('/api/galaxy/login/confirm', { method: 'POST', credentials: 'include' });
      window.location.href = '/new/home';
    }, ${autoLoginMs});
  </script>`
      : '';

  return `<!doctype html>
<html lang="zh-CN">
<head><meta charset="utf-8"><title>小红书创作者登录</title></head>
<body>
  <div data-testid="xhs-login-form" class="login-box">
    <h1>扫码登录小红书创作服务平台</h1>
    <button id="mock-login-btn" type="button">模拟登录</button>
  </div>
  <script>
    document.getElementById('mock-login-btn').addEventListener('click', async () => {
      await fetch('/api/galaxy/login/confirm', { method: 'POST', credentials: 'include' });
      window.location.href = '/new/home';
    });
  </script>
  ${autoScript}
</body>
</html>`;
}

function buildCaptchaHtml(): string {
  return `<!doctype html>
<html lang="zh-CN">
<head><meta charset="utf-8"><title>安全验证</title></head>
<body>
  <div data-testid="xhs-captcha-challenge" class="captcha-container">
    <h1>请完成安全验证（滑块验证）</h1>
  </div>
</body>
</html>`;
}

function buildRiskHtml(): string {
  return `<!doctype html>
<html lang="zh-CN">
<head><meta charset="utf-8"><title>账号安全提示</title></head>
<body>
  <div data-testid="xhs-account-risk" class="account-risk-banner">
    <h1>账号异常，当前账号已被限制发布</h1>
  </div>
</body>
</html>`;
}

function buildHomeHtml(): string {
  return `<!doctype html>
<html lang="zh-CN">
<head><meta charset="utf-8"><title>小红书创作服务平台 - 首页</title></head>
<body>
  <main data-testid="xhs-creator-home"><h1>创作者首页</h1></main>
</body>
</html>`;
}

function buildDraftBoxHtml(drafts: SavedDraftRecord[]): string {
  const items = drafts
    .map(
      (d) =>
        `<div data-testid="xhs-draft-item" data-draft-id="${d.draft_id}" data-idempotency-key="${d.idempotency_key}">${d.title}</div>`
    )
    .join('\n');
  return `<!doctype html>
<html lang="zh-CN">
<head><meta charset="utf-8"><title>草稿箱</title></head>
<body>
  <section class="note-manager-list">${items}</section>
</body>
</html>`;
}
