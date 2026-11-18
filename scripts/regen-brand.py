#!/usr/bin/env python3
"""Regenerate every brand raster/SVG wrapper from assets/expected.png (the master symbol).

Needs: pillow, numpy, rsvg-convert, iconutil (macOS). Run from the repo root.
"""
import base64, io, subprocess
from pathlib import Path
from PIL import Image, ImageDraw, ImageFilter

R = Path(__file__).resolve().parent.parent
A = R / "assets"
src = Image.open(A / "expected.png").convert("RGBA")
bbox = src.getchannel("A").getbbox()


def sized(n, im=src):
    return im.resize((n, n), Image.LANCZOS)


def b64(im):
    b = io.BytesIO(); im.save(b, "PNG", optimize=True)
    return base64.b64encode(b.getvalue()).decode()


# --- symbol PNGs (transparent) ---
for n in (256, 512, 1024, 2048):
    sized(n).save(A / f"logo/glyphdex-symbol-{n}.png")
sized(48).save(R / "crates/glyphdex-app/assets/brand/glyphdex-symbol-48.png")

# --- symbol SVGs (the raster master embedded; no external refs) ---
def svg_wrap(im, w=512, h=512):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" '
            f'viewBox="0 0 {w} {h}"><image width="{w}" height="{h}" '
            f'href="data:image/png;base64,{b64(im)}"/></svg>\n')

big = sized(1024)
(A / "logo/glyphdex-symbol.svg").write_text(svg_wrap(big))
(A / "web/glyphdex-mark.svg").write_text(svg_wrap(big))
for name, col in (("black", 0), ("white", 255)):
    mono = Image.new("RGBA", big.size, (col, col, col, 0)); mono.putalpha(big.getchannel("A"))
    (A / f"logo/glyphdex-symbol-{name}.svg").write_text(svg_wrap(mono))

# --- wordmark ---
(A / "logo/glyphdex-wordmark.svg").write_text(
    '<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 1120 300">'
    f'<image x="10" y="-6" width="310" height="310" href="data:image/png;base64,{b64(big)}"/>'
    '<text x="330" y="190" font-family="Inter, SF Pro Display, Helvetica Neue, Arial, sans-serif" '
    'font-size="116" font-weight="650" letter-spacing="-5" fill="#17152B">Glyphdex</text></svg>\n')
subprocess.run(["rsvg-convert", "-w", "2240", str(A / "logo/glyphdex-wordmark.svg"),
                "-o", str(A / "logo/glyphdex-wordmark.png")], check=True)

# --- favicons: symbol cropped tight with ~6% padding ---
x0, y0, x1, y1 = bbox; side = max(x1 - x0, y1 - y0); pad = int(side * 0.06)
cx, cy = (x0 + x1) // 2, (y0 + y1) // 2; h = side // 2 + pad
fav = src.crop((cx - h, cy - h, cx + h, cy + h))
for n in (16, 32, 48, 64, 128, 192, 256, 512):
    fav.resize((n, n), Image.LANCZOS).save(A / f"web/favicon-{n}.png")

# --- app icon: dark rounded tile + symbol ---
S = 1024; SS = 2
def tile():
    t = Image.new("RGBA", (S * SS, S * SS))
    px = ImageDraw.Draw(t)
    for y in range(S * SS):
        k = y / (S * SS)
        px.line([(0, y), (S * SS, y)], fill=(int(15 + 8 * k), int(12 + 6 * k), int(42 + 12 * k), 255))
    m = Image.new("L", t.size, 0)
    ImageDraw.Draw(m).rounded_rectangle([0, 0, S * SS - 1, S * SS - 1], radius=230 * SS, fill=255)
    t.putalpha(m)
    ring = Image.new("L", t.size, 0)
    d = ImageDraw.Draw(ring)
    d.rounded_rectangle([0, 0, S * SS - 1, S * SS - 1], radius=230 * SS, outline=255, width=3 * SS)
    t.paste(Image.new("RGBA", t.size, (61, 45, 131, 255)), mask=ring)
    return t
icon = tile()
target = int(S * SS * 0.80)
glyph = src.crop(bbox)
sc = target / max(glyph.size)
glyph = glyph.resize((round(glyph.width * sc), round(glyph.height * sc)), Image.LANCZOS)
icon.alpha_composite(glyph, ((S * SS - glyph.width) // 2, (S * SS - glyph.height) // 2))
icon = icon.resize((S, S), Image.LANCZOS)
icon.save(A / "app-icon/Glyphdex-AppIcon-1024.png")
iset = A / "app-icon/Glyphdex.iconset"
for base in (16, 32, 128, 256, 512):
    icon.resize((base, base), Image.LANCZOS).save(iset / f"icon_{base}x{base}.png")
    icon.resize((base * 2, base * 2), Image.LANCZOS).save(iset / f"icon_{base}x{base}@2x.png")
icon.save(iset / "icon_1024x1024.png")
icon.resize((64, 64), Image.LANCZOS).save(iset / "icon_64x64.png")
