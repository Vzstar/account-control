import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Resvg } from '@resvg/resvg-js';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import {
  XHS_CANVAS,
  XHS_SAFE_ZONE,
  type CardRenderRequest,
  type CardRenderResponse,
  type TemplateId,
} from '@account-control/shared-types';
import {
  clearFontCache,
  readPngDimensions,
  renderCardDeck,
  renderCardDeckDetailed,
} from '../src/index.js';

const PACKAGE_ROOT = resolve(fileURLToPath(new URL('..', import.meta.url)));
const CLI_DIST_PATH = join(PACKAGE_ROOT, 'dist', 'cli.js');

let tempRoot = '';
let samplePhotoPath = '';

function createSamplePhotoPng(targetPath: string): void {
  const svg = [
    '<svg xmlns="http://www.w3.org/2000/svg" width="900" height="600" viewBox="0 0 900 600">',
    '<defs>',
    '<linearGradient id="bg" x1="0%" y1="0%" x2="100%" y2="100%">',
    '<stop offset="0%" stop-color="#0F172A" />',
    '<stop offset="50%" stop-color="#1E3A5F" />',
    '<stop offset="100%" stop-color="#BE123C" />',
    '</linearGradient>',
    '</defs>',
    '<rect width="900" height="600" fill="url(#bg)" />',
    '<circle cx="680" cy="180" r="140" fill="rgba(255,255,255,0.14)" />',
    '<circle cx="240" cy="440" r="180" fill="rgba(251,191,36,0.18)" />',
    '<rect x="120" y="140" width="320" height="220" rx="24" fill="rgba(255,255,255,0.12)" />',
    '</svg>',
  ].join('');
  const png = Buffer.from(new Resvg(svg).render().asPng());
  writeFileSync(targetPath, png);
}

beforeAll(() => {
  tempRoot = mkdtempSync(join(tmpdir(), 'xhs-card-renderer-test-'));
  samplePhotoPath = join(tempRoot, 'sample-photo.png');
  createSamplePhotoPng(samplePhotoPath);
});

afterAll(() => {
  if (tempRoot && existsSync(tempRoot)) {
    rmSync(tempRoot, { recursive: true, force: true });
  }
});

describe('card-renderer templates, safe zone, and determinism', () => {
  const templates: TemplateId[] = ['checklist', 'breakdown', 'headline'];

  for (const templateId of templates) {
    it(`renders 1080x1440 Chinese cover + body cards for "${templateId}" with optional image_path`, async () => {
      const outputDir = join(tempRoot, `tpl-${templateId}`);
      const request: CardRenderRequest = {
        rendition_id: `rend-${templateId}-001`,
        platform: 'xiaohongshu',
        template_id: templateId,
        persona_style: {
          primary_color: '#1F2937',
          accent_color: '#E11D48',
          background_color: '#FFFDF9',
          badge_text: '效率笔记',
        },
        cards: [
          {
            kind: 'cover',
            heading: '多账号内容运营防限流实操清单',
            body: '独立网络环境、差异化图文模板与草稿箱人工复核三步闭环。',
            bullets: [
              '单账号绑定独立静态出口，杜绝关联风险',
              '代码模板生成清晰中文卡片，告别错字乱码',
            ],
            footer: '小红书图文模板实测 · 建议收藏',
            image_path: samplePhotoPath,
          },
          {
            kind: 'body',
            heading: '第一步：建立稳定的账号隔离与巡检机制',
            body: '每次投递前自动校验登录态，异常触发单账号隔离，不影响其余矩阵账号继续执行。',
            bullets: [
              '每日只读巡检提前发现登录态过期',
              '异常验证码由人工接管后无损恢复',
              '所有草稿投递具备幂等键与远端对账',
            ],
            footer: '内容生产系统 · 安全草稿流',
          },
        ],
        output_dir: outputDir,
      };

      const detailed = await renderCardDeckDetailed(request);
      expect(detailed.response.ok).toBe(true);
      expect(detailed.response.error).toBeNull();
      expect(detailed.response.render_duration_ms).toBeGreaterThan(0);
      expect(detailed.response.rendered_files).toHaveLength(2);

      for (const file of detailed.response.rendered_files) {
        expect(existsSync(file.path)).toBe(true);
        const diskBytes = readFileSync(file.path);
        const dims = readPngDimensions(diskBytes);
        const actualSha = createHash('sha256').update(diskBytes).digest('hex');

        expect(dims).toEqual({ width: 1080, height: 1440 });
        expect(file.width).toBe(1080);
        expect(file.height).toBe(1440);
        expect(file.bytes).toBe(diskBytes.length);
        expect(file.bytes).toBeGreaterThan(10_000);
        expect(file.sha256).toBe(actualSha);
        expect(file.safe_zone_ok).toBe(true);
        expect(file.overflow_detected).toBe(false);
      }

      // Deterministic sha256 verification on a second render into a separate directory
      const outputDir2 = join(tempRoot, `tpl-${templateId}-repeat`);
      const repeat = await renderCardDeck({ ...request, output_dir: outputDir2 });
      expect(repeat.ok).toBe(true);
      expect(repeat.rendered_files.map((f) => f.sha256)).toEqual(
        detailed.response.rendered_files.map((f) => f.sha256)
      );
    });
  }

  it('detects safe-zone violation and overflow on intentionally oversized Chinese text', async () => {
    const outputDir = join(tempRoot, 'overflow-check');
    const longBullet =
      '这是一段故意构造的超长中文溢出测试文本，用来验证小红书三比四卡片在超出底部安全区一千二百二十像素时能够被几何检查器准确捕获并标记为溢出状态。';

    const request: CardRenderRequest = {
      rendition_id: 'rend-overflow-001',
      platform: 'xiaohongshu',
      template_id: 'checklist',
      persona_style: {
        primary_color: '#1F2937',
        accent_color: '#E11D48',
        background_color: '#FFFDF9',
        badge_text: '溢出测试',
      },
      cards: [
        {
          kind: 'body',
          heading: '故意超载的卡片内容用于触发安全区底部溢出检测告警',
          body: longBullet.repeat(3),
          bullets: Array.from({ length: 12 }, (_, idx) => `第 ${idx + 1} 条：${longBullet}`),
          footer: '底部页脚应该被推到安全区外',
        },
      ],
      output_dir: outputDir,
    };

    const result = await renderCardDeckDetailed(request, {
      debugSafeZoneOverlay: true,
    });
    expect(result.response.ok).toBe(true);
    const [first] = result.response.rendered_files;
    expect(first).toBeDefined();
    expect(first!.safe_zone_ok).toBe(false);
    expect(first!.overflow_detected).toBe(true);
    expect(result.inspections[0]?.bounds?.maxY).toBeGreaterThan(1220);
    expect(existsSync(first!.path)).toBe(true);
  });

  it('returns a clean structured error when no CJK font can be loaded (no tofu fallback)', async () => {
    clearFontCache();
    const outputDir = join(tempRoot, 'missing-font');
    const response = await renderCardDeck(
      {
        rendition_id: 'rend-missing-font',
        platform: 'xiaohongshu',
        template_id: 'headline',
        persona_style: {
          primary_color: '#1F2937',
          accent_color: '#E11D48',
          background_color: '#FFFDF9',
          badge_text: '测试',
        },
        cards: [
          {
            kind: 'cover',
            heading: '字体缺失检测',
            bullets: [],
            body: '',
            footer: '',
          },
        ],
        output_dir: outputDir,
      },
      {
        fontPathOverride: join(tempRoot, 'nonexistent-cjk-font.ttf'),
      }
    );

    expect(response.ok).toBe(false);
    expect(response.rendered_files).toEqual([]);
    expect(response.error?.code).toBe('invalid_input');
    expect(response.error?.message).toContain('CARD_RENDERER_FONT_PATH');
  });

  it('rejects unsupported .ttc TrueType Collection font paths and preserves 3:4 safe-zone constants', async () => {
    expect(XHS_CANVAS).toEqual({ width: 1080, height: 1440 });
    expect(XHS_SAFE_ZONE).toEqual({
      left: 64,
      top: 110,
      right: 960,
      bottom: 1220,
      width: 896,
      height: 1110,
    });

    clearFontCache();
    const fakeTtc = join(tempRoot, 'msyh.ttc');
    writeFileSync(fakeTtc, Buffer.from('ttcf'));
    const response = await renderCardDeck(
      {
        rendition_id: 'rend-ttc-reject',
        platform: 'xiaohongshu',
        template_id: 'checklist',
        persona_style: {
          primary_color: '#1F2937',
          accent_color: '#E11D48',
          background_color: '#FFFDF9',
          badge_text: '测试',
        },
        cards: [
          {
            kind: 'cover',
            heading: 'TTC 字体拒绝检查',
            bullets: [],
            body: '',
            footer: '',
          },
        ],
        output_dir: join(tempRoot, 'ttc-reject'),
      },
      { fontPathOverride: fakeTtc }
    );

    expect(response.ok).toBe(false);
    expect(response.error?.code).toBe('invalid_input');
  });
});

describe('stateless CLI stdin -> stdout JSON contract', () => {
  it('round-trips a valid request through node dist/cli.js and writes valid 1080x1440 PNGs', () => {
    expect(existsSync(CLI_DIST_PATH)).toBe(true);
    const outputDir = join(tempRoot, 'cli-roundtrip');
    const request: CardRenderRequest = {
      rendition_id: 'rend-cli-001',
      platform: 'xiaohongshu',
      template_id: 'breakdown',
      persona_style: {
        primary_color: '#111827',
        accent_color: '#0F766E',
        background_color: '#F8FAFC',
        badge_text: 'CLI 契约测试',
      },
      cards: [
        {
          kind: 'cover',
          heading: '标准输入到标准输出无状态渲染验证',
          body: '严格遵守 contracts/contracts.md 第三节 JSON 契约。',
          bullets: ['退出码恒为 0', '仅输出单行 UTF-8 JSON'],
          footer: 'Thin Runner Contract B',
        },
      ],
      output_dir: outputDir,
    };

    const proc = spawnSync(process.execPath, [CLI_DIST_PATH], {
      input: JSON.stringify(request),
      encoding: 'utf8',
    });

    expect(proc.status).toBe(0);
    expect(proc.stderr).toBe('');
    const parsed = JSON.parse(proc.stdout.trim()) as CardRenderResponse;
    expect(parsed.ok).toBe(true);
    expect(parsed.error).toBeNull();
    expect(parsed.rendered_files).toHaveLength(1);
    const card0 = parsed.rendered_files[0]!;
    expect(card0.index).toBe(0);
    expect(card0.width).toBe(1080);
    expect(card0.height).toBe(1440);
    expect(card0.safe_zone_ok).toBe(true);
    expect(card0.overflow_detected).toBe(false);
    expect(existsSync(card0.path)).toBe(true);
  });

  it('returns structured error JSON with exit code 0 on invalid template_id', () => {
    const proc = spawnSync(process.execPath, [CLI_DIST_PATH], {
      input: JSON.stringify({
        rendition_id: 'bad-001',
        platform: 'xiaohongshu',
        template_id: 'unknown_style',
        persona_style: {
          primary_color: '#1F2937',
          accent_color: '#E11D48',
          background_color: '#FFFDF9',
          badge_text: 'Test',
        },
        cards: [],
        output_dir: join(tempRoot, 'bad'),
      }),
      encoding: 'utf8',
    });

    expect(proc.status).toBe(0);
    const parsed = JSON.parse(proc.stdout.trim()) as CardRenderResponse;
    expect(parsed.ok).toBe(false);
    expect(parsed.rendered_files).toEqual([]);
    expect(parsed.error?.code).toBe('invalid_input');
  });
});
