import os
from fontTools.ttLib import TTCollection

BASE = "/usr/share/fonts/opentype/noto"

for variant in ("Regular", "Bold"):
    ttc_path = os.path.join(BASE, f"NotoSansCJK-{variant}.ttc")
    ttc = TTCollection(ttc_path)
    picked = None
    seen = []
    for font in ttc.fonts:
        ps_name = font["name"].getDebugName(6) or ""
        full_name = font["name"].getDebugName(4) or ""
        seen.append(ps_name or full_name)
        lower = f"{ps_name} {full_name}".lower()
        if "cjksc" in lower or "sc-" in lower or lower.endswith(" sc") or "simplified" in lower:
            picked = font
            break
    if picked is None:
        raise RuntimeError(f"SC face not found in {ttc_path}; saw: {seen}")
    out_path = os.path.join(BASE, f"NotoSansSC-{variant}.otf")
    picked.save(out_path)
    print(f"Extracted {out_path} ({os.path.getsize(out_path)} bytes)")
