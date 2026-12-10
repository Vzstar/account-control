# Offline CJK Font Staging (`Noto Sans SC`)

For Windows desktop packaging, stage static `NotoSansSC-Regular.otf` and `NotoSansSC-Bold.otf` (or `.ttf`) using:

```powershell
powershell -ExecutionPolicy Bypass -File scripts/stage-desktop-resources.ps1 -FontDir <path-to-fonts>
```

For local sidecar development, you may also place static `.otf` or `.ttf` files in this directory; `pnpm --filter @account-control/sidecar build` copies them into `dist/fonts/` alongside `dist/sidecar.cjs`. At runtime, `@account-control/card-renderer` resolves fonts in this order (with `loadSystemFonts: false` enforced for Resvg performance):

1. `CARD_RENDERER_FONT_PATH` (explicit single font file)
2. `CARD_RENDERER_FONT_DIR` or `ACCOUNT_CONTROL_FONT_DIR`
3. `./fonts`, `../fonts`, `../../fonts` relative to `dist/sidecar.cjs`
4. Operating system CJK font fallback
