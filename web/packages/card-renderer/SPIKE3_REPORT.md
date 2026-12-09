# Spike 3 Report: Deterministic Xiaohongshu 3:4 Card Rendering

## Decision & Verdict

**Verdict: Adopt `Satori + @resvg/resvg-js` (with `font.loadSystemFonts: false`) for Phase 1 deterministic card synthesis.**

- Renders a 4-card Chinese Xiaohongshu 3:4 (`1080x1440`) deck (2 pure typographic cards + 2 photo-composed cards) in **502–700 ms** in-process (**108–128 ms/card** median) and **815–915 ms** end-to-end across a cold stateless `node dist/cli.js` stdin/stdout subprocess boundary.
- Achieves **100% (84/84)** Xiaohongshu 3:4 safe-zone compliance (`[left: 64, top: 110, right: 960, bottom: 1220]`) on valid decks and **100%** geometric detection on oversized overflow inputs (`maxY = 1792.1 > 1220`).
- Zero Chromium/Playwright runtime required for media synthesis, deterministic SHA-256 outputs across repeated runs, and crisp Simplified Chinese rendering with zero tofu glyphs.

## Environment & Harness

- **Host**: Windows x64, Node.js `v24.12.0`, 13th Gen Intel Core i7-13650HX (20 logical CPUs)
- **Fonts loaded**: Regular `C:\Windows\Fonts\SourceHanSansSC-Medium.ttf` (17.8 MB), Bold `C:\Windows\Fonts\Dengb.ttf` (16.4 MB)
- **Deck fixture**: 4 cards per template (`cover` with 1080x720 photo + 2 pure typographic `body` cards + 1 `body` card with inset photo), Simplified Chinese copy & bullet lists
- **Methodology**: 1 unmeasured warmup pass per template, followed by **7 alternating in-process runs** across `checklist`, `breakdown`, `headline` (`28` cards per template, `84` total) plus **5 alternating cold CLI subprocess runs** (`node dist/cli.js`, stdin JSON -> stdout JSON -> disk PNG) per template. Re-runnable via `pnpm --filter @account-control/card-renderer benchmark:spike3`.

## Limiter Discovery & Tuning

Initial profiling revealed `@resvg/resvg-js` took **600–636 ms/card** (~94% of total runtime) while Satori layout took only **25–29 ms/card**. The limiter was `resvg`'s default `font.loadSystemFonts: true`, which scanned the Windows system font directory on every `new Resvg(svg)` instantiation even though Satori already converts all text into vector `<path>` outlines.

Setting `font: { loadSystemFonts: false }` eliminated the system font scan:

| Metric (4-card Chinese deck) | Untuned (`loadSystemFonts: true`) | Tuned (`loadSystemFonts: false`) | Speedup |
| --- | ---: | ---: | ---: |
| `checklist` in-process median (7 runs) | 2,630.1 ms | **502.1 ms** | 5.2x |
| `breakdown` in-process median (7 runs) | 2,646.4 ms | **509.8 ms** | 5.2x |
| `headline` in-process median (7 runs) | 2,635.4 ms | **699.7 ms** | 3.8x |
| Cold single card + font load | 887.8 ms | **184.2 ms** | 4.8x |
| Cold CLI subprocess median (5 runs, `breakdown`) | 2,105.6 ms | **814.8 ms** | 2.6x |

## Measured Results (Tuned Production Pipeline)

| Template | 4-Card Deck Median (Range, n=7) | Per-Card Median | Stage Breakdown Median (Satori / SafeZone / Resvg / Hash+IO) | Cold CLI Subprocess Median (Range, n=5) | PNG Size Mean (Min–Max) | Safe-Zone Pass | Errors |
| --- | --- | ---: | --- | --- | --- | ---: | ---: |
| `checklist` | **502.1 ms** (472.3–569.7 ms) | 120.9 ms | 27.2 / 4.9 / 86.1 / 1.5 ms | **836.0 ms** (830.5–880.3 ms) | 126.3 KB (75.3–191.5 KB) | 28/28 (100%) | 0 |
| `breakdown` | **509.8 ms** (472.3–568.1 ms) | 128.0 ms | 26.3 / 5.1 / 94.2 / 1.6 ms | **814.8 ms** (802.4–843.8 ms) | 121.4 KB (73.8–181.0 KB) | 28/28 (100%) | 0 |
| `headline` | **699.7 ms** (571.5–718.5 ms) | 108.2 ms | 22.1 / 4.7 / 81.4 / 1.6 ms | **915.2 ms** (880.8–944.9 ms) | 128.3 KB (71.2–204.9 KB) | 28/28 (100%) | 0 |

### Current Limiter Analysis

- **In-process limiter**: `@resvg/resvg-js` rasterization + PNG compression accounts for **71–74%** of per-card render time (81–94 ms/card on standard cards; ~320 ms on `headline` cover with full-bleed `1080x1440` photo + gradient scrim compositing). Satori layout is 22–27 ms/card, geometric SVG safe-zone verification is ~5 ms/card, and SHA-256 + disk write is ~1.6 ms/card.
- **Cold CLI subprocess overhead**: ~300 ms above in-process deck time (Node.js startup + loading 34 MB of `.ttf` font files once per deck invocation). At < 1 second per 4-card rendition, rendering is negligible compared to LLM generation (~3–10 s) and Xiaohongshu draft upload (~10–25 s), so a persistent daemon is unnecessary in Phase 1 (preserving ADR-0004 statelessness).

## Safe-Zone & Visual Verification Summary

- **Safe-zone geometry check**: Parses every rendered SVG `<path>` (text glyphs and interior rounded panels) against `[left: 64, top: 110, right: 960, bottom: 1220]`.
  - Valid 4-card decks across all 3 templates: **84/84 passed** (`safe_zone_ok: true`, `overflow_detected: false`).
  - Intentionally oversized 10-bullet Chinese stress card: caught accurately (`safe_zone_ok: false`, `overflow_detected: true`, `bounds: { minX: 76, minY: 122, maxX: 948, maxY: 1792.1 }`, violation `bottom_overflow: maxY=1792.1 > 1220`).
- **Direct visual inspection of rendered PNGs with debug safe-zone overlays**:
  - `checklist` cover: Crisp Simplified Chinese headline/body wrapping, clean rounded photo frame, numbered `01`/`02` rose badges, zero overlap with top/bottom/right Xiaohongshu UI chrome.
  - `breakdown` body: Distinct architectural teal accent rail, dark step badge, crisp card hierarchy, generous Chinese line-height, footer cleanly anchored inside safe zone.
  - `headline` cover: Full-bleed photo with dark vertical scrim, high-contrast white Chinese display headline, orange accent rule, translucent bullet card, zero tofu or clipping.
  - `stress-overflow` card: Visually confirmed items `07`–`08` spilling into the shaded red bottom forbidden zone with the dashed content box highlighted in red.
- **TrueType Collection (`.ttc`) constraint**: Satori's font parser (`opentype.js`) requires `.ttf`/`.otf`/`.woff` files and does not unpack `.ttc` collections such as `msyh.ttc`. The font loader explicitly prioritizes standalone `.ttf`/`.otf` CJK fonts (`SourceHanSansSC-Medium.ttf`, `Deng.ttf`/`Dengb.ttf`, `simhei.ttf`, or `CARD_RENDERER_FONT_DIR` / `CARD_RENDERER_FONT_PATH`) and returns a structured `invalid_input` error instead of silently rendering tofu boxes when none is present.
