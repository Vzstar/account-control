import { copyFileSync, existsSync, mkdirSync, readdirSync, statSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { build } from 'esbuild';

const packageRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const entryPoint = join(packageRoot, 'src', 'cli.ts');
const outFile = join(packageRoot, 'dist', 'sidecar.cjs');

await build({
  entryPoints: [entryPoint],
  bundle: true,
  platform: 'node',
  target: 'node20',
  format: 'cjs',
  outfile: outFile,
  sourcemap: true,
  external: ['@resvg/resvg-js', 'playwright-core'],
});

const fontsSrcDir = join(packageRoot, 'fonts');
const fontsDistDir = join(packageRoot, 'dist', 'fonts');
const FONT_EXTS = ['.ttf', '.otf', '.woff'];

if (existsSync(fontsSrcDir)) {
  const fontFiles = readdirSync(fontsSrcDir).filter((name) =>
    FONT_EXTS.some((ext) => name.toLowerCase().endsWith(ext))
  );
  if (fontFiles.length > 0) {
    mkdirSync(fontsDistDir, { recursive: true });
    for (const file of fontFiles) {
      copyFileSync(join(fontsSrcDir, file), join(fontsDistDir, file));
    }
  }
}

const bundleSize = statSync(outFile).size;
console.log(`Built ${outFile} (${(bundleSize / 1024).toFixed(1)} KiB)`);
