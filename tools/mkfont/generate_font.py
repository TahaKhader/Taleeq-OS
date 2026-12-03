#!/usr/bin/env python3
"""Generate Taleeq OS visual & typography assets (Consolas monospace font, Segoe UI / Arabic sprites, and RGBA logo).

Outputs:
  assets/fonts/latin_8x14.bin   96 glyphs, 14 bytes each, MSB-first rows (Consolas monospace)
  assets/strings/<id>.bin       TLQSFT1 1bpp string sprites
  assets/art/taleeq_logo.bin    TLQRGBA1 96x96 full-color RGBA emblem (uses assets/art/taleeq_logo.png if present)
"""

from __future__ import annotations

import math
import struct
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont
from bidi.algorithm import get_display
import arabic_reshaper

ROOT = Path(__file__).resolve().parents[2]
FONT_DIR = ROOT / "assets" / "fonts"
STRING_DIR = ROOT / "assets" / "strings"
ART_DIR = ROOT / "assets" / "art"

CONSOLAS = Path("C:/Windows/Fonts/consola.ttf")
SEGOE = Path("C:/Windows/Fonts/segoeui.ttf")
SEGOE_BOLD = Path("C:/Windows/Fonts/segoeuib.ttf")
ARIAL = Path("C:/Windows/Fonts/arial.ttf")
ARIAL_BOLD = Path("C:/Windows/Fonts/arialbd.ttf")

STRINGS = {
    "title_en": ("Taleeq OS", SEGOE_BOLD, 40),
    "subtitle_en": ("HUR Kernel  •  The Unbound Egyptian OS", SEGOE, 20),
    "live_en": ("Taleeq OS (HUR Kernel x86_64) - Live & Desktop Mode", SEGOE, 20),
    "install_en": ("Taleeq OS (HUR Kernel x86_64) - Install Taleeq OS", SEGOE, 20),
    "debug_en": ("Taleeq OS (HUR Kernel x86_64) - Safe Graphics / Verbose Mode", SEGOE, 20),
    "hint_en": ("Up/Down: choose   L: العربية   Enter: boot", SEGOE, 18),
    "ready_en": ("Starting HUR Kernel...", SEGOE_BOLD, 26),
    "welcome_en": ("Welcome to Taleeq OS", SEGOE_BOLD, 32),
    "init_en": ("Initializing hardware...", SEGOE, 20),
    "loading_en": ("Loading HUR Kernel...", SEGOE, 20),
    "starting_en": ("Starting Taleeq OS...", SEGOE, 20),
    "title_ar": ("طليق", ARIAL_BOLD, 44),
    "subtitle_ar": ("نواة HUR - نظامٌ طليق من مصر", ARIAL, 22),
    "live_ar": ("ابدأ طليق - نواة HUR (وضع مباشر وسطح مكتب)", ARIAL, 22),
    "install_ar": ("ثبّت نظام طليق على القرص", ARIAL, 22),
    "debug_ar": ("الوضع الآمن / عرض سجل الإقلاع (HUR Kernel)", ARIAL, 22),
    "hint_ar": ("أعلى/أسفل: اختر   L: English   Enter: ابدأ", ARIAL, 18),
    "ready_ar": ("جارٍ بدء نواة HUR...", ARIAL_BOLD, 28),
    "welcome_ar": ("مرحبًا بك في طليق", ARIAL_BOLD, 34),
    "init_ar": ("جارٍ تهيئة العتاد...", ARIAL, 22),
    "loading_ar": ("جارٍ تحميل نواة HUR...", ARIAL, 22),
    "starting_ar": ("جارٍ إقلاع طليق...", ARIAL, 22),
}


def displayed_text(text: str) -> str:
    if any("\u0600" <= char <= "\u06ff" or "\ufb50" <= char <= "\ufdff" for char in text):
        return get_display(arabic_reshaper.reshape(text))
    return text


def pack_rows(mask: Image.Image) -> tuple[int, int, int, bytes]:
    width, height = mask.size
    stride = (width + 7) // 8
    pixels = mask.load()
    rows = bytearray()
    for y in range(height):
        for byte_index in range(stride):
            value = 0
            for bit in range(8):
                x = byte_index * 8 + bit
                if x < width and pixels[x, y] > 127:
                    value |= 0x80 >> bit
            rows.append(value)
    return width, height, stride, bytes(rows)


def write_string(name: str, text: str, font_path: Path, size: int) -> None:
    font = ImageFont.truetype(str(font_path), size)
    visual = displayed_text(text)
    probe = Image.new("L", (8, 8), 0)
    draw = ImageDraw.Draw(probe)
    bbox = draw.textbbox((0, 0), visual, font=font)
    text_w = max(1, bbox[2] - bbox[0])
    text_h = max(1, bbox[3] - bbox[1])

    image = Image.new("L", (text_w + 8, text_h + 8), 0)
    draw = ImageDraw.Draw(image)
    draw.text((4 - bbox[0], 4 - bbox[1]), visual, font=font, fill=255)

    threshold = image.point(lambda value: 255 if value >= 96 else 0)
    cropped = threshold.crop(threshold.getbbox())
    width, height, stride, rows = pack_rows(cropped)
    payload = b"TLQSFT1" + struct.pack("<III", width, height, stride) + rows
    (STRING_DIR / f"{name}.bin").write_bytes(payload)


def write_latin_font() -> None:
    """Render crisp true-monospace Consolas glyphs into an 8x14 bitmap."""
    font = ImageFont.truetype(str(CONSOLAS), 13)
    glyphs = bytearray()
    for codepoint in range(0x20, 0x7F):
        image = Image.new("L", (8, 14), 0)
        draw = ImageDraw.Draw(image)
        draw.text((0, 0), chr(codepoint), font=font, fill=255)
        for y in range(14):
            value = 0
            for bit in range(8):
                if image.getpixel((bit, y)) > 110:
                    value |= 0x80 >> bit
            glyphs.append(value)
    (FONT_DIR / "latin_8x14.bin").write_bytes(glyphs)


def generate_emblem(size: int = 96) -> Image.Image:
    """Generate a high-res anti-aliased Egyptian Gold & Emerald geometric Taleeq emblem."""
    hi = size * 4
    img = Image.new("RGBA", (hi, hi), (0, 0, 0, 0))
    draw = ImageDraw.Draw(img)
    cx, cy = hi // 2, hi // 2

    # Outer glowing ring
    r_outer = int(hi * 0.46)
    draw.ellipse(
        (cx - r_outer, cy - r_outer, cx + r_outer, cy + r_outer),
        fill=(14, 38, 54, 235),
        outline=(212, 175, 55, 255),
        width=10,
    )

    # Inner emerald ring
    r_inner = int(hi * 0.39)
    draw.ellipse(
        (cx - r_inner, cy - r_inner, cx + r_inner, cy + r_inner),
        outline=(0, 168, 120, 230),
        width=6,
    )

    # 8-point Rub el Hizb geometric star (2 rotated squares)
    def poly_square(radius: float, angle_deg: float):
        pts = []
        for i in range(4):
            a = math.radians(angle_deg + i * 90)
            pts.append((cx + radius * math.cos(a), cy + radius * math.sin(a)))
        return pts

    r_star = hi * 0.29
    draw.polygon(poly_square(r_star, 45), fill=(0, 128, 96, 170), outline=(212, 175, 55, 255))
    draw.polygon(poly_square(r_star, 0), fill=(18, 58, 74, 190), outline=(232, 196, 82, 255))

    # Stylised soaring wings / chevron in bright gold at the centre ("Taleeq" = Free/Unbound)
    wing_l = [
        (cx, cy - hi * 0.14),
        (cx - hi * 0.20, cy + hi * 0.04),
        (cx - hi * 0.12, cy + hi * 0.12),
        (cx, cy - hi * 0.02),
    ]
    wing_r = [
        (cx, cy - hi * 0.14),
        (cx + hi * 0.20, cy + hi * 0.04),
        (cx + hi * 0.12, cy + hi * 0.12),
        (cx, cy - hi * 0.02),
    ]
    draw.polygon(wing_l, fill=(235, 198, 78, 255))
    draw.polygon(wing_r, fill=(212, 175, 55, 255))

    # Centre emerald gem diamond
    gem = [
        (cx, cy + hi * 0.02),
        (cx + hi * 0.06, cy + hi * 0.09),
        (cx, cy + hi * 0.16),
        (cx - hi * 0.06, cy + hi * 0.09),
    ]
    draw.polygon(gem, fill=(0, 196, 140, 255))

    return img.resize((size, size), Image.Resampling.LANCZOS)


def write_logo_asset() -> None:
    ART_DIR.mkdir(parents=True, exist_ok=True)
    custom_png = ART_DIR / "taleeq_logo.png"
    if custom_png.exists():
        im = Image.open(custom_png).convert("RGBA").resize((96, 96), Image.Resampling.LANCZOS)
    else:
        im = generate_emblem(96)
    w, h = im.size
    payload = b"TLQRGBA1" + struct.pack("<II", w, h) + im.tobytes()
    (ART_DIR / "taleeq_logo.bin").write_bytes(payload)


def main() -> None:
    FONT_DIR.mkdir(parents=True, exist_ok=True)
    STRING_DIR.mkdir(parents=True, exist_ok=True)
    write_latin_font()
    for name, (text, font_path, size) in STRINGS.items():
        write_string(name, text, font_path, size)
    write_logo_asset()
    print(f"generated {len(STRINGS)} sprites, Consolas latin_8x14.bin, and 96x96 taleeq_logo.bin")


if __name__ == "__main__":
    main()
