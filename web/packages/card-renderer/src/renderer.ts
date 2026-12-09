import { createHash } from 'node:crypto';
import { mkdirSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { performance } from 'node:perf_hooks';
import { Resvg } from '@resvg/resvg-js';
import satori from 'satori';
import {
  XHS_CANVAS,
  type CardRenderRequest,
  type CardRenderResponse,
  type RenderedCardFile,
} from '@account-control/shared-types';
import { loadCjkFonts, MissingCjkFontError, type LoadedFontBundle } from './fonts.js';
import { loadCardImage, readPngDimensions } from './imageLoader.js';
import {
  injectSafeZoneDebugOverlay,
  inspectSvgSafeZone,
  type SafeZoneInspection,
} from './safeZone.js';
import { buildCardVNode } from './templates/index.js';

export interface RenderOptions {
  debugSafeZoneOverlay?: boolean;
  fontPathOverride?: string;
  fontDirOverride?: string;
}

export interface CardStageTiming {
  index: number;
  satoriMs: number;
  safeZoneInspectMs: number;
  resvgMs: number;
  hashAndWriteMs: number;
  totalMs: number;
}

export interface DetailedRenderResult {
  response: CardRenderResponse;
  fontBundle?: LoadedFontBundle;
  inspections: SafeZoneInspection[];
  timings: CardStageTiming[];
}

function formatCardFilename(index: number): string {
  return `card-${String(index + 1).padStart(2, '0')}.png`;
}

export async function renderCardDeckDetailed(
  request: CardRenderRequest,
  options?: RenderOptions
): Promise<DetailedRenderResult> {
  const startTotal = performance.now();
  const inspections: SafeZoneInspection[] = [];
  const timings: CardStageTiming[] = [];

  try {
    const fontBundle = loadCjkFonts({
      fontPathOverride: options?.fontPathOverride,
      fontDirOverride: options?.fontDirOverride,
    });

    const resolvedOutputDir = resolve(request.output_dir);
    mkdirSync(resolvedOutputDir, { recursive: true });

    const renderedFiles: RenderedCardFile[] = [];

    for (let i = 0; i < request.cards.length; i += 1) {
      const cardStart = performance.now();
      const card = request.cards[i]!;
      const loadedImage = card.image_path ? loadCardImage(card.image_path) : undefined;

      const vnode = buildCardVNode(request.template_id, {
        card,
        cardIndex: i,
        totalCards: request.cards.length,
        style: request.persona_style,
        image: loadedImage,
      });

      const tSatoriStart = performance.now();
      const svg = await satori(
        vnode as unknown as Parameters<typeof satori>[0],
        {
          width: XHS_CANVAS.width,
          height: XHS_CANVAS.height,
          fonts: fontBundle.fonts,
        }
      );
      const tSatoriEnd = performance.now();

      const inspection = inspectSvgSafeZone(svg);
      inspections.push(inspection);
      const tInspectEnd = performance.now();

      const svgToRasterize = options?.debugSafeZoneOverlay
        ? injectSafeZoneDebugOverlay(svg, inspection)
        : svg;

      const resvg = new Resvg(svgToRasterize, {
        fitTo: {
          mode: 'width',
          value: XHS_CANVAS.width,
        },
        font: {
          loadSystemFonts: false,
        },
      });
      const pngBytes = Buffer.from(resvg.render().asPng());
      const tResvgEnd = performance.now();

      const { width, height } = readPngDimensions(pngBytes);
      const sha256 = createHash('sha256').update(pngBytes).digest('hex');
      const outputPath = join(resolvedOutputDir, formatCardFilename(i));
      writeFileSync(outputPath, pngBytes);
      const tWriteEnd = performance.now();

      renderedFiles.push({
        index: i,
        path: outputPath,
        width,
        height,
        bytes: pngBytes.length,
        sha256,
        safe_zone_ok: inspection.safeZoneOk,
        overflow_detected: inspection.overflowDetected,
      });

      timings.push({
        index: i,
        satoriMs: tSatoriEnd - tSatoriStart,
        safeZoneInspectMs: tInspectEnd - tSatoriEnd,
        resvgMs: tResvgEnd - tInspectEnd,
        hashAndWriteMs: tWriteEnd - tResvgEnd,
        totalMs: tWriteEnd - cardStart,
      });
    }

    const renderDurationMs = Math.max(1, Math.round(performance.now() - startTotal));
    return {
      response: {
        ok: true,
        render_duration_ms: renderDurationMs,
        rendered_files: renderedFiles,
        error: null,
      },
      fontBundle,
      inspections,
      timings,
    };
  } catch (err: unknown) {
    const renderDurationMs = Math.max(1, Math.round(performance.now() - startTotal));
    const message = err instanceof Error ? err.message : String(err);
    const code =
      err instanceof MissingCjkFontError ? 'invalid_input' : 'invalid_input';

    return {
      response: {
        ok: false,
        render_duration_ms: renderDurationMs,
        rendered_files: [],
        error: {
          code,
          message,
        },
      },
      inspections,
      timings,
    };
  }
}

export async function renderCardDeck(
  request: CardRenderRequest,
  options?: RenderOptions
): Promise<CardRenderResponse> {
  const result = await renderCardDeckDetailed(request, options);
  return result.response;
}
