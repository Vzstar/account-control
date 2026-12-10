import { existsSync, readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import type { Font } from 'satori';

declare const __dirname: string | undefined;

export const CJK_FONT_FAMILY = 'XhsSansSC';

export interface LoadedFontBundle {
  familyName: string;
  fonts: Font[];
  regularPath: string;
  boldPath: string;
}

export class MissingCjkFontError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'MissingCjkFontError';
  }
}

interface FontCandidatePair {
  regular: string;
  bold: string;
}

const VALID_FONT_EXTENSIONS = ['.ttf', '.otf', '.woff'];

function isSupportedFontFile(filePath: string): boolean {
  const lower = filePath.toLowerCase();
  return VALID_FONT_EXTENSIONS.some((ext) => lower.endsWith(ext)) && existsSync(filePath);
}

function buildSearchPairs(directories: string[]): FontCandidatePair[] {
  const pairs: FontCandidatePair[] = [];
  const namedPairs: Array<[string, string]> = [
    ['NotoSansSC-Regular.ttf', 'NotoSansSC-Bold.ttf'],
    ['NotoSansSC-Regular.otf', 'NotoSansSC-Bold.otf'],
    ['SourceHanSansSC-Regular.otf', 'SourceHanSansSC-Bold.otf'],
    ['SourceHanSansSC-Medium.ttf', 'SourceHanSansSC-Bold.ttf'],
    ['SourceHanSansSC-Medium.ttf', 'Dengb.ttf'],
    ['Deng.ttf', 'Dengb.ttf'],
    ['SourceHanSansSC-Medium.ttf', 'SourceHanSansSC-Medium.ttf'],
    ['simhei.ttf', 'simhei.ttf'],
    ['NotoSansSC-VF.ttf', 'NotoSansSC-VF.ttf'],
    ['PingFangSC-Regular.ttf', 'PingFangSC-Semibold.ttf'],
  ];

  for (const dir of directories) {
    for (const [reg, bold] of namedPairs) {
      pairs.push({
        regular: join(dir, reg),
        bold: join(dir, bold),
      });
    }
  }

  return pairs;
}

const fontCache = new Map<string, LoadedFontBundle>();

export function clearFontCache(): void {
  fontCache.clear();
}

function resolveModuleDir(): string | undefined {
  if (typeof __dirname === 'string' && __dirname.length > 0) {
    return __dirname;
  }
  try {
    if (typeof import.meta?.url === 'string' && import.meta.url.length > 0) {
      return dirname(fileURLToPath(import.meta.url));
    }
  } catch {
    return undefined;
  }
  return undefined;
}

export function loadCjkFonts(options?: {
  fontPathOverride?: string;
  fontDirOverride?: string;
}): LoadedFontBundle {
  const explicitFile = options?.fontPathOverride ?? process.env.CARD_RENDERER_FONT_PATH;
  const explicitDir =
    options?.fontDirOverride ??
    process.env.CARD_RENDERER_FONT_DIR ??
    process.env.ACCOUNT_CONTROL_FONT_DIR;
  const cacheKey = `${explicitFile ?? ''}|${explicitDir ?? ''}`;

  const cached = fontCache.get(cacheKey);
  if (cached) {
    return cached;
  }

  if (explicitFile) {
    const resolved = resolve(explicitFile);
    if (!isSupportedFontFile(resolved)) {
      throw new MissingCjkFontError(
        `CARD_RENDERER_FONT_PATH "${resolved}" does not exist or is not a supported .ttf/.otf/.woff font`
      );
    }
    const data = readFileSync(resolved);
    const bundle: LoadedFontBundle = {
      familyName: CJK_FONT_FAMILY,
      regularPath: resolved,
      boldPath: resolved,
      fonts: [
        { name: CJK_FONT_FAMILY, data, weight: 400, style: 'normal' },
        { name: CJK_FONT_FAMILY, data, weight: 700, style: 'normal' },
      ],
    };
    fontCache.set(cacheKey, bundle);
    return bundle;
  }

  const candidateDirs: string[] = [];
  if (explicitDir) {
    candidateDirs.push(resolve(explicitDir));
  } else {
    const currentDir = resolveModuleDir();
    if (currentDir) {
      candidateDirs.push(resolve(currentDir, 'fonts'));
      candidateDirs.push(resolve(currentDir, '..', 'fonts'));
      candidateDirs.push(resolve(currentDir, '..', '..', 'fonts'));
    }
    if (process.platform === 'win32') {
      const windir = process.env.WINDIR ?? 'C:\\Windows';
      candidateDirs.push(join(windir, 'Fonts'));
    } else if (process.platform === 'darwin') {
      candidateDirs.push('/System/Library/Fonts', '/Library/Fonts');
    } else {
      candidateDirs.push(
        '/usr/share/fonts/opentype/noto',
        '/usr/share/fonts/truetype/noto',
        '/usr/share/fonts/noto-cjk',
        '/usr/share/fonts'
      );
    }
  }

  const pairs = buildSearchPairs(candidateDirs);
  for (const pair of pairs) {
    if (isSupportedFontFile(pair.regular) && isSupportedFontFile(pair.bold)) {
      const regularData = readFileSync(pair.regular);
      const boldData =
        pair.bold === pair.regular ? regularData : readFileSync(pair.bold);

      const bundle: LoadedFontBundle = {
        familyName: CJK_FONT_FAMILY,
        regularPath: pair.regular,
        boldPath: pair.bold,
        fonts: [
          { name: CJK_FONT_FAMILY, data: regularData, weight: 400, style: 'normal' },
          { name: CJK_FONT_FAMILY, data: boldData, weight: 700, style: 'normal' },
        ],
      };
      fontCache.set(cacheKey, bundle);
      return bundle;
    }
  }

  throw new MissingCjkFontError(
    `No supported CJK TrueType/OpenType (.ttf/.otf/.woff) font found in: ${candidateDirs.join(', ')}. ` +
      'Provide a CJK font via CARD_RENDERER_FONT_DIR or CARD_RENDERER_FONT_PATH (TrueType Collections .ttc are not supported directly).'
  );
}
