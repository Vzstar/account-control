import {
  XHS_CANVAS,
  XHS_SAFE_ZONE,
  type CardSpec,
  type PersonaStyleConfig,
} from '@account-control/shared-types';
import { CJK_FONT_FAMILY } from '../fonts.js';
import type { LoadedImage } from '../imageLoader.js';
import { h, type SatoriChild, type SatoriNode } from '../vnode.js';

export interface TemplateRenderContext {
  card: CardSpec;
  cardIndex: number;
  totalCards: number;
  style: PersonaStyleConfig;
  image?: LoadedImage;
}

export function hexToRgb(hex: string): { r: number; g: number; b: number } {
  const clean = hex.replace('#', '');
  const expanded =
    clean.length === 3
      ? clean
          .split('')
          .map((ch) => ch + ch)
          .join('')
      : clean.slice(0, 6);
  const num = Number.parseInt(expanded, 16);
  if (Number.isNaN(num)) {
    return { r: 31, g: 41, b: 55 };
  }
  return {
    r: (num >> 16) & 255,
    g: (num >> 8) & 255,
    b: num & 255,
  };
}

export function withAlpha(hex: string, alpha: number): string {
  const { r, g, b } = hexToRgb(hex);
  const clamped = Math.max(0, Math.min(1, alpha));
  return `rgba(${r}, ${g}, ${b}, ${clamped})`;
}

export function isDarkColor(hex: string): boolean {
  const { r, g, b } = hexToRgb(hex);
  const luminance = (0.299 * r + 0.587 * g + 0.114 * b) / 255;
  return luminance < 0.52;
}

export function padIndex(index: number): string {
  return String(index + 1).padStart(2, '0');
}

export function formatPageCounter(index: number, total: number): string {
  return `${padIndex(index)} / ${String(total).padStart(2, '0')}`;
}

export function buildCardShell(options: {
  backgroundColor: string;
  backgroundOverlay?: SatoriNode[];
  children: SatoriChild[];
  justifyContent?: 'flex-start' | 'space-between';
}): SatoriNode {
  return h(
    'div',
    {
      style: {
        width: XHS_CANVAS.width,
        height: XHS_CANVAS.height,
        display: 'flex',
        position: 'relative',
        backgroundColor: options.backgroundColor,
        fontFamily: CJK_FONT_FAMILY,
      },
    },
    ...(options.backgroundOverlay ?? []),
    h(
      'div',
      {
        style: {
          position: 'absolute',
          left: XHS_SAFE_ZONE.left,
          top: XHS_SAFE_ZONE.top,
          width: XHS_SAFE_ZONE.width,
          height: XHS_SAFE_ZONE.height,
          display: 'flex',
          flexDirection: 'column',
          justifyContent: options.justifyContent ?? 'space-between',
          paddingTop: 12,
          paddingBottom: 12,
          paddingLeft: 12,
          paddingRight: 12,
        },
      },
      ...options.children
    )
  );
}
