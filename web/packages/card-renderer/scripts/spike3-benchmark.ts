import { spawnSync } from 'node:child_process';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { cpus, tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { performance } from 'node:perf_hooks';
import { fileURLToPath } from 'node:url';
import { Resvg } from '@resvg/resvg-js';
import type {
  CardRenderRequest,
  CardRenderResponse,
  CardSpec,
  PersonaStyleConfig,
  TemplateId,
} from '@account-control/shared-types';
import {
  clearFontCache,
  renderCardDeckDetailed,
  type CardStageTiming,
} from '../src/index.js';

const PACKAGE_ROOT = resolve(fileURLToPath(new URL('..', import.meta.url)));
const CLI_DIST_PATH = join(PACKAGE_ROOT, 'dist', 'cli.js');
const VISUAL_OUT_DIR = join(tmpdir(), 'account-control-spike3-samples');

interface TemplateBenchmarkSummary {
  templateId: TemplateId;
  cardCount: number;
  runs: number;
  deckTotalMsMedian: number;
  deckTotalMsMin: number;
  deckTotalMsMax: number;
  perCardMsMedian: number;
  stageShares: {
    satoriMsMedian: number;
    inspectMsMedian: number;
    resvgMsMedian: number;
    hashWriteMsMedian: number;
  };
  coldCliMsMedian: number;
  coldCliMsRange: [number, number];
  fileBytesMin: number;
  fileBytesMax: number;
  fileBytesMean: number;
  safeZonePassCount: number;
  safeZoneTotalCount: number;
  errorCount: number;
}

function median(values: number[]): number {
  const sorted = [...values].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  if (sorted.length % 2 === 0) {
    return (sorted[mid - 1]! + sorted[mid]!) / 2;
  }
  return sorted[mid]!;
}

function round1(n: number): number {
  return Math.round(n * 10) / 10;
}

function createSamplePhoto(targetPath: string): void {
  const svg = [
    '<svg xmlns="http://www.w3.org/2000/svg" width="1080" height="720" viewBox="0 0 1080 720">',
    '<defs>',
    '<linearGradient id="g1" x1="0%" y1="0%" x2="100%" y2="100%">',
    '<stop offset="0%" stop-color="#0F172A" />',
    '<stop offset="55%" stop-color="#1D4ED8" />',
    '<stop offset="100%" stop-color="#0D9488" />',
    '</linearGradient>',
    '</defs>',
    '<rect width="1080" height="720" fill="url(#g1)" />',
    '<circle cx="820" cy="210" r="190" fill="rgba(255,255,255,0.14)" />',
    '<circle cx="240" cy="540" r="220" fill="rgba(244,63,94,0.22)" />',
    '<rect x="110" y="130" width="420" height="280" rx="28" fill="rgba(255,255,255,0.12)" />',
    '</svg>',
  ].join('');
  writeFileSync(targetPath, Buffer.from(new Resvg(svg).render().asPng()));
}

function buildDeckCards(photoPath: string): CardSpec[] {
  return [
    {
      kind: 'cover',
      heading: '2026 小红书多账号安全运营工作流实操',
      body: '面向 10 到 30 个创作者账号的本地优先生产方案：独立出口、差异化卡片与草稿箱人工复核。',
      bullets: [
        '每个账号独占静态代理与隔离会话状态',
        '代码模板输出 3:4 清晰中文图卡，杜绝乱码与遮挡',
      ],
      footer: '矩阵安全运营手册 · 建议收藏',
      image_path: photoPath,
    },
    {
      kind: 'body',
      heading: '一、账号隔离与熔断机制',
      body: '将单账号异常严格限制在局部范围，避免登录过期或验证码波及同批次其他创作者账号。',
      bullets: [
        '静态 HTTP/SOCKS5 代理严格一对一绑定，禁止共享出口',
        '登录态失效或触发验证立即进入账号隔离并暂停本账号队列',
        '每日执行只读金丝雀巡检，提前识别页面结构变更',
      ],
      footer: 'Phase 1 安全基线 · 账号隔离',
    },
    {
      kind: 'body',
      heading: '二、合规与去重双门禁自愈',
      body: '在进入人工复核前完成本地敏感词校验、AI 声明强制开启及跨账号相似度比对。',
      bullets: [
        '违禁词正则与字数上限自动定位高亮',
        '同时对比同批次兄弟变体与近 30 天历史投递记录',
        '结合文本语义相似度与封面感知哈希（pHash）拦截重复',
      ],
      footer: 'Phase 1 质量门禁 · 自动复写最多两次',
    },
    {
      kind: 'body',
      heading: '三、草稿优先与崩溃对账',
      body: '所有投递止步于创作者后台草稿箱，并携带确定性幂等键，重启后先远端查重再决定是否重试。',
      bullets: [
        '提交阶段发生崩溃自动转入待对账状态，严禁盲目重发',
        '查到远端草稿编号即收敛为已送达，彻底杜绝重复草稿',
      ],
      footer: 'Phase 1 交付闭环 · 人工最终发布',
      image_path: photoPath,
    },
  ];
}

const PERSONA_STYLES: Record<TemplateId, PersonaStyleConfig> = {
  checklist: {
    primary_color: '#1E293B',
    accent_color: '#E11D48',
    background_color: '#FFFDF9',
    badge_text: '实操清单',
  },
  breakdown: {
    primary_color: '#0F172A',
    accent_color: '#0F766E',
    background_color: '#F8FAFC',
    badge_text: '方法拆解',
  },
  headline: {
    primary_color: '#111827',
    accent_color: '#EA580C',
    background_color: '#FFFBEB',
    badge_text: '焦点洞察',
  },
};

async function main(): Promise<void> {
  rmSync(VISUAL_OUT_DIR, { recursive: true, force: true });
  mkdirSync(VISUAL_OUT_DIR, { recursive: true });
  const photoPath = join(VISUAL_OUT_DIR, 'fixture-photo.png');
  createSamplePhoto(photoPath);
  const cards = buildDeckCards(photoPath);

  const templates: TemplateId[] = ['checklist', 'breakdown', 'headline'];
  const measuredRuns = 7;

  // Warmup pass (not recorded) + emit visual debug samples for inspection
  let fontRegular = '';
  let fontBold = '';
  for (const templateId of templates) {
    const sampleDir = join(VISUAL_OUT_DIR, `sample-${templateId}`);
    const warmup = await renderCardDeckDetailed({
      rendition_id: `warmup-${templateId}`,
      platform: 'xiaohongshu',
      template_id: templateId,
      persona_style: PERSONA_STYLES[templateId],
      cards,
      output_dir: sampleDir,
    });
    if (warmup.fontBundle) {
      fontRegular = warmup.fontBundle.regularPath;
      fontBold = warmup.fontBundle.boldPath;
    }

    // Also render debug overlay samples for visual verification
    const debugDir = join(VISUAL_OUT_DIR, `debug-${templateId}`);
    await renderCardDeckDetailed(
      {
        rendition_id: `debug-${templateId}`,
        platform: 'xiaohongshu',
        template_id: templateId,
        persona_style: PERSONA_STYLES[templateId],
        cards,
        output_dir: debugDir,
      },
      { debugSafeZoneOverlay: true }
    );
  }

  // Alternating in-process runs across templates (7 runs each)
  const deckDurations: Record<TemplateId, number[]> = {
    checklist: [],
    breakdown: [],
    headline: [],
  };
  const stageTimings: Record<TemplateId, CardStageTiming[]> = {
    checklist: [],
    breakdown: [],
    headline: [],
  };
  const fileSizes: Record<TemplateId, number[]> = {
    checklist: [],
    breakdown: [],
    headline: [],
  };
  const safeZonePass: Record<TemplateId, { pass: number; total: number; errors: number }> = {
    checklist: { pass: 0, total: 0, errors: 0 },
    breakdown: { pass: 0, total: 0, errors: 0 },
    headline: { pass: 0, total: 0, errors: 0 },
  };

  for (let run = 0; run < measuredRuns; run += 1) {
    for (const templateId of templates) {
      const outDir = join(VISUAL_OUT_DIR, `bench-${templateId}-${run}`);
      const req: CardRenderRequest = {
        rendition_id: `bench-${templateId}-${run}`,
        platform: 'xiaohongshu',
        template_id: templateId,
        persona_style: PERSONA_STYLES[templateId],
        cards,
        output_dir: outDir,
      };
      const t0 = performance.now();
      const result = await renderCardDeckDetailed(req);
      const elapsed = performance.now() - t0;
      deckDurations[templateId].push(elapsed);
      stageTimings[templateId].push(...result.timings);

      if (!result.response.ok) {
        safeZonePass[templateId].errors += 1;
      } else {
        for (const f of result.response.rendered_files) {
          fileSizes[templateId].push(f.bytes);
          safeZonePass[templateId].total += 1;
          if (f.safe_zone_ok && !f.overflow_detected) {
            safeZonePass[templateId].pass += 1;
          }
        }
      }
    }
  }

  // Cold CLI subprocess round-trip runs (5 alternating runs per template)
  const coldCliRuns = 5;
  const coldCliTimes: Record<TemplateId, number[]> = {
    checklist: [],
    breakdown: [],
    headline: [],
  };
  for (let run = 0; run < coldCliRuns; run += 1) {
    for (const templateId of templates) {
      const outDir = join(VISUAL_OUT_DIR, `cli-${templateId}-${run}`);
      const req: CardRenderRequest = {
        rendition_id: `cli-${templateId}-${run}`,
        platform: 'xiaohongshu',
        template_id: templateId,
        persona_style: PERSONA_STYLES[templateId],
        cards,
        output_dir: outDir,
      };
      const t0 = performance.now();
      const proc = spawnSync(process.execPath, [CLI_DIST_PATH], {
        input: JSON.stringify(req),
        encoding: 'utf8',
      });
      const elapsed = performance.now() - t0;
      const parsed = JSON.parse(proc.stdout.trim()) as CardRenderResponse;
      if (proc.status !== 0 || !parsed.ok) {
        safeZonePass[templateId].errors += 1;
      }
      coldCliTimes[templateId].push(elapsed);
    }
  }

  // Overflow stress verification
  const stressDir = join(VISUAL_OUT_DIR, 'stress-overflow');
  const stressText =
    '这是一段用于检验小红书安全区底部一千二百二十像素越界告警的极限长度测试段落。';
  const stressResult = await renderCardDeckDetailed(
    {
      rendition_id: 'stress-overflow',
      platform: 'xiaohongshu',
      template_id: 'checklist',
      persona_style: PERSONA_STYLES.checklist,
      cards: [
        {
          kind: 'body',
          heading: '超长内容安全区溢出边界压测卡片',
          body: stressText.repeat(3),
          bullets: Array.from({ length: 10 }, (_, idx) => `${idx + 1}. ${stressText}`),
          footer: '溢出页脚',
        },
      ],
      output_dir: stressDir,
    },
    { debugSafeZoneOverlay: true }
  );

  // Measure cold font load time explicitly
  clearFontCache();
  const coldFontStart = performance.now();
  await renderCardDeckDetailed({
    rendition_id: 'cold-font-probe',
    platform: 'xiaohongshu',
    template_id: 'checklist',
    persona_style: PERSONA_STYLES.checklist,
    cards: [cards[1]!],
    output_dir: join(VISUAL_OUT_DIR, 'cold-font-probe'),
  });
  const coldSingleCardWithFontLoadMs = performance.now() - coldFontStart;

  const summaries: TemplateBenchmarkSummary[] = templates.map((templateId) => {
    const totals = deckDurations[templateId];
    const stages = stageTimings[templateId];
    const sizes = fileSizes[templateId];
    const cli = coldCliTimes[templateId];
    const stats = safeZonePass[templateId];

    return {
      templateId,
      cardCount: cards.length,
      runs: measuredRuns,
      deckTotalMsMedian: round1(median(totals)),
      deckTotalMsMin: round1(Math.min(...totals)),
      deckTotalMsMax: round1(Math.max(...totals)),
      perCardMsMedian: round1(median(stages.map((s) => s.totalMs))),
      stageShares: {
        satoriMsMedian: round1(median(stages.map((s) => s.satoriMs))),
        inspectMsMedian: round1(median(stages.map((s) => s.safeZoneInspectMs))),
        resvgMsMedian: round1(median(stages.map((s) => s.resvgMs))),
        hashWriteMsMedian: round1(median(stages.map((s) => s.hashAndWriteMs))),
      },
      coldCliMsMedian: round1(median(cli)),
      coldCliMsRange: [round1(Math.min(...cli)), round1(Math.max(...cli))],
      fileBytesMin: Math.min(...sizes),
      fileBytesMax: Math.max(...sizes),
      fileBytesMean: Math.round(sizes.reduce((a, b) => a + b, 0) / sizes.length),
      safeZonePassCount: stats.pass,
      safeZoneTotalCount: stats.total,
      errorCount: stats.errors,
    };
  });

  console.log(
    JSON.stringify(
      {
        host: {
          platform: process.platform,
          arch: process.arch,
          node: process.version,
          cpuCount: cpus().length,
          cpuModel: cpus()[0]?.model ?? 'unknown',
        },
        fonts: {
          regular: fontRegular,
          bold: fontBold,
        },
        coldSingleCardWithFontLoadMs: round1(coldSingleCardWithFontLoadMs),
        visualSamplesDir: VISUAL_OUT_DIR,
        stressOverflow: {
          safeZoneOk: stressResult.response.rendered_files[0]?.safe_zone_ok,
          overflowDetected: stressResult.response.rendered_files[0]?.overflow_detected,
          bounds: stressResult.inspections[0]?.bounds,
          violations: stressResult.inspections[0]?.violations,
        },
        summaries,
      },
      null,
      2
    )
  );
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
