import { XHS_CANVAS, XHS_SAFE_ZONE } from '@account-control/shared-types';

export interface BoundingBox {
  minX: number;
  minY: number;
  maxX: number;
  maxY: number;
}

export interface SafeZoneInspection {
  safeZoneOk: boolean;
  overflowDetected: boolean;
  pathCount: number;
  bounds: BoundingBox | null;
  violations: string[];
}

const EPSILON = 1.0;

interface MutableBounds {
  minX: number;
  minY: number;
  maxX: number;
  maxY: number;
}

function expandPoint(b: MutableBounds, x: number, y: number): void {
  if (!Number.isFinite(x) || !Number.isFinite(y)) return;
  if (x < b.minX) b.minX = x;
  if (y < b.minY) b.minY = y;
  if (x > b.maxX) b.maxX = x;
  if (y > b.maxY) b.maxY = y;
}

const TOKEN_RE = /[a-zA-Z]|[-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?/g;

function updateBoundsFromPathD(d: string, bounds: MutableBounds): boolean {
  const tokens = d.match(TOKEN_RE);
  if (!tokens || tokens.length === 0) return false;

  let idx = 0;
  let cmd = '';
  let cx = 0;
  let cy = 0;
  let sx = 0;
  let sy = 0;
  let hasPoint = false;

  const nextNum = (): number => {
    const t = tokens[idx];
    idx += 1;
    return t !== undefined ? Number(t) : Number.NaN;
  };

  const record = (x: number, y: number): void => {
    expandPoint(bounds, x, y);
    hasPoint = true;
  };

  while (idx < tokens.length) {
    const token = tokens[idx];
    if (token !== undefined && /^[a-zA-Z]$/.test(token)) {
      cmd = token;
      idx += 1;
    }

    switch (cmd) {
      case 'M': {
        const x = nextNum();
        const y = nextNum();
        cx = x;
        cy = y;
        sx = x;
        sy = y;
        record(cx, cy);
        cmd = 'L';
        break;
      }
      case 'm': {
        const x = cx + nextNum();
        const y = cy + nextNum();
        cx = x;
        cy = y;
        sx = x;
        sy = y;
        record(cx, cy);
        cmd = 'l';
        break;
      }
      case 'L': {
        cx = nextNum();
        cy = nextNum();
        record(cx, cy);
        break;
      }
      case 'l': {
        cx += nextNum();
        cy += nextNum();
        record(cx, cy);
        break;
      }
      case 'H': {
        cx = nextNum();
        record(cx, cy);
        break;
      }
      case 'h': {
        cx += nextNum();
        record(cx, cy);
        break;
      }
      case 'V': {
        cy = nextNum();
        record(cx, cy);
        break;
      }
      case 'v': {
        cy += nextNum();
        record(cx, cy);
        break;
      }
      case 'C': {
        const x1 = nextNum();
        const y1 = nextNum();
        const x2 = nextNum();
        const y2 = nextNum();
        cx = nextNum();
        cy = nextNum();
        record(x1, y1);
        record(x2, y2);
        record(cx, cy);
        break;
      }
      case 'c': {
        const x1 = cx + nextNum();
        const y1 = cy + nextNum();
        const x2 = cx + nextNum();
        const y2 = cy + nextNum();
        cx += nextNum();
        cy += nextNum();
        record(x1, y1);
        record(x2, y2);
        record(cx, cy);
        break;
      }
      case 'S': {
        const x2 = nextNum();
        const y2 = nextNum();
        cx = nextNum();
        cy = nextNum();
        record(x2, y2);
        record(cx, cy);
        break;
      }
      case 's': {
        const x2 = cx + nextNum();
        const y2 = cy + nextNum();
        cx += nextNum();
        cy += nextNum();
        record(x2, y2);
        record(cx, cy);
        break;
      }
      case 'Q': {
        const x1 = nextNum();
        const y1 = nextNum();
        cx = nextNum();
        cy = nextNum();
        record(x1, y1);
        record(cx, cy);
        break;
      }
      case 'q': {
        const x1 = cx + nextNum();
        const y1 = cy + nextNum();
        cx += nextNum();
        cy += nextNum();
        record(x1, y1);
        record(cx, cy);
        break;
      }
      case 'T': {
        cx = nextNum();
        cy = nextNum();
        record(cx, cy);
        break;
      }
      case 't': {
        cx += nextNum();
        cy += nextNum();
        record(cx, cy);
        break;
      }
      case 'A': {
        nextNum();
        nextNum();
        nextNum();
        nextNum();
        nextNum();
        cx = nextNum();
        cy = nextNum();
        record(cx, cy);
        break;
      }
      case 'a': {
        nextNum();
        nextNum();
        nextNum();
        nextNum();
        nextNum();
        cx += nextNum();
        cy += nextNum();
        record(cx, cy);
        break;
      }
      case 'Z':
      case 'z': {
        cx = sx;
        cy = sy;
        break;
      }
      default: {
        idx += 1;
        break;
      }
    }
  }

  return hasPoint;
}

const PATH_TAG_RE = /<path\b[^>]*\bd="([^"]+)"[^>]*>/g;
const CLIP_PATH_BLOCK_RE = /<clipPath\b[^>]*>[\s\S]*?<\/clipPath>/g;

/**
 * Inspects all rendered Satori `<path>` elements (excluding `<clipPath>` masks)
 * against the Xiaohongshu 3:4 safe zone `[left: 64, top: 110, right: 960, bottom: 1220]`.
 *
 * Full-bleed template backgrounds use unrounded `<rect>` / `<image>` nodes so every
 * `<path>` corresponds to text glyphs or interior rounded components.
 */
export function inspectSvgSafeZone(svg: string): SafeZoneInspection {
  const sanitizedSvg = svg.replace(CLIP_PATH_BLOCK_RE, '');
  const bounds: MutableBounds = {
    minX: Number.POSITIVE_INFINITY,
    minY: Number.POSITIVE_INFINITY,
    maxX: Number.NEGATIVE_INFINITY,
    maxY: Number.NEGATIVE_INFINITY,
  };

  let pathCount = 0;
  let match: RegExpExecArray | null;
  PATH_TAG_RE.lastIndex = 0;

  while ((match = PATH_TAG_RE.exec(sanitizedSvg)) !== null) {
    const d = match[1];
    if (d && updateBoundsFromPathD(d, bounds)) {
      pathCount += 1;
    }
  }

  if (pathCount === 0) {
    return {
      safeZoneOk: false,
      overflowDetected: false,
      pathCount: 0,
      bounds: null,
      violations: ['No rendered glyph or interior vector paths found in SVG'],
    };
  }

  const finalBounds: BoundingBox = {
    minX: Math.round(bounds.minX * 10) / 10,
    minY: Math.round(bounds.minY * 10) / 10,
    maxX: Math.round(bounds.maxX * 10) / 10,
    maxY: Math.round(bounds.maxY * 10) / 10,
  };

  const violations: string[] = [];
  if (finalBounds.minX < XHS_SAFE_ZONE.left - EPSILON) {
    violations.push(`left_violation: minX=${finalBounds.minX} < ${XHS_SAFE_ZONE.left}`);
  }
  if (finalBounds.minY < XHS_SAFE_ZONE.top - EPSILON) {
    violations.push(`top_violation: minY=${finalBounds.minY} < ${XHS_SAFE_ZONE.top}`);
  }
  if (finalBounds.maxX > XHS_SAFE_ZONE.right + EPSILON) {
    violations.push(`right_overflow: maxX=${finalBounds.maxX} > ${XHS_SAFE_ZONE.right}`);
  }
  if (finalBounds.maxY > XHS_SAFE_ZONE.bottom + EPSILON) {
    violations.push(`bottom_overflow: maxY=${finalBounds.maxY} > ${XHS_SAFE_ZONE.bottom}`);
  }

  const overflowDetected =
    finalBounds.maxX > XHS_SAFE_ZONE.right + EPSILON ||
    finalBounds.maxY > XHS_SAFE_ZONE.bottom + EPSILON;

  return {
    safeZoneOk: violations.length === 0,
    overflowDetected,
    pathCount,
    bounds: finalBounds,
    violations,
  };
}

export function injectSafeZoneDebugOverlay(
  svg: string,
  inspection: SafeZoneInspection
): string {
  const { width, height } = XHS_CANVAS;
  const { left, top, right, bottom, width: safeW, height: safeH } = XHS_SAFE_ZONE;

  const contentRect = inspection.bounds
    ? `<rect x="${inspection.bounds.minX}" y="${inspection.bounds.minY}" width="${Math.max(
        1,
        inspection.bounds.maxX - inspection.bounds.minX
      )}" height="${Math.max(
        1,
        inspection.bounds.maxY - inspection.bounds.minY
      )}" fill="none" stroke="${
        inspection.safeZoneOk ? '#2563EB' : '#DC2626'
      }" stroke-width="3" stroke-dasharray="10 6" />`
    : '';

  const overlay = [
    '<g id="xhs-safe-zone-debug-overlay">',
    `<rect x="0" y="0" width="${width}" height="${top}" fill="rgba(220,38,38,0.16)" />`,
    `<rect x="0" y="${bottom}" width="${width}" height="${height - bottom}" fill="rgba(220,38,38,0.16)" />`,
    `<rect x="0" y="${top}" width="${left}" height="${safeH}" fill="rgba(220,38,38,0.16)" />`,
    `<rect x="${right}" y="${top}" width="${width - right}" height="${safeH}" fill="rgba(220,38,38,0.16)" />`,
    `<rect x="${left}" y="${top}" width="${safeW}" height="${safeH}" fill="none" stroke="#10B981" stroke-width="3" stroke-dasharray="12 8" />`,
    contentRect,
    '</g>',
  ].join('');

  const closingIndex = svg.lastIndexOf('</svg>');
  if (closingIndex === -1) return svg;
  return `${svg.slice(0, closingIndex)}${overlay}</svg>`;
}
