"""Generates the JAYU OS brand marks from the owner-supplied 200 px source (assets/brand/jayu-os-source-200.png).

Outputs in assets/brand/: jayu-os-1024.png, jayu-os-256.png, jayu-os.ico.
Uses DejaVu Sans Bold (free license, bundled with most Linux distributions).
Run: python3 scripts/generate_brand.py
"""
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "assets" / "brand"
FONT = "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"
BG = (11, 16, 32, 255)
ACCENT = (56, 214, 255, 255)
GLYPH = (240, 246, 255, 255)


def render(size: int) -> Image.Image:
    scale = 4
    s = size * scale
    img = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    draw = ImageDraw.Draw(img)
    radius = int(s * 0.22)
    draw.rounded_rectangle((0, 0, s - 1, s - 1), radius=radius, fill=BG)
    margin = int(s * 0.12)
    draw.ellipse((margin, margin, s - margin, s - margin), outline=ACCENT, width=max(2, int(s * 0.035)))
    font = ImageFont.truetype(FONT, int(s * 0.46))
    box = draw.textbbox((0, 0), "J", font=font)
    x = (s - (box[2] - box[0])) / 2 - box[0]
    y = (s - (box[3] - box[1])) / 2 - box[1]
    draw.text((x, y), "J", font=font, fill=GLYPH)
    return img.resize((size, size), Image.LANCZOS)


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    big = render(1024)
    big.save(OUT / "jayu-os-1024.png", optimize=True)
    render(256).save(OUT / "jayu-os-256.png", optimize=True)
    render(256).save(OUT / "jayu-os.ico", sizes=[(16, 16), (32, 32), (48, 48), (256, 256)])
    print("wrote brand marks to", OUT)


if __name__ == "__main__":
    main()
