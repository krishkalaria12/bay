#!/usr/bin/env python3
"""Draw Bay's stand-ins for Chromium's own logos (assets/branding, laid out as in chromium/src; apply.py copies them).

Chromium shows these wherever it needs the product's picture: Now Playing for a page with no artwork, the Mac's
persistent notifications, a background extension's menu bar icon, chrome://version. Needs a Mac with Xcode (actool)
and Pillow; run it after the app icon changes:

    python3 -m pip install pillow brotli && python3 engine/chromium/brand_assets.py
"""
from pathlib import Path
import shutil
import subprocess
import tempfile

from PIL import Image, ImageDraw, ImageFont

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
ICONS = REPO / "packaging/macos/Assets.xcassets/AppIcon.appiconset"
MARK = REPO / "crates/ui/bay-app/assets/app-icon.svg"
FONT = REPO / "apps/web/src/assets/fonts/inter-latin.woff2"
OUTPUT = HERE / "assets/branding"
THEME = "chrome/app/theme"


def icon(size):
    """The app icon at a size: the small cut up to 32 px, the full mark above."""
    exact = {16: "icon_16x16_1x.png", 32: "icon_32x32_1x.png", 64: "icon_32x32_2x.png",
             128: "icon_128x128_1x.png", 256: "icon_256x256_1x.png"}
    if size in exact:
        return Image.open(ICONS / exact[size]).convert("RGBA")
    source = "icon_16x16_2x.png" if size < 32 else "icon_512x512_2x.png"
    return Image.open(ICONS / source).convert("RGBA").resize((size, size), Image.Resampling.LANCZOS)


def menu_bar_mark(size):
    """The New Tab mark (new-tab-bay.svg) in black, as a menu bar template image wants it."""
    scale = 32
    side = size * scale
    # The SVG's 720-unit view box, with a point of room on each side.
    unit = (size - 2) * scale / 720

    def x(value):
        return scale + (value - 152) * unit

    def y(value):
        return scale + (value - 231) * unit

    alpha = Image.new("L", (side, side), 0)
    draw = ImageDraw.Draw(alpha)
    draw.pieslice((x(222), y(300), x(802), y(880)), 180, 360, fill=255)
    for left, right, middle, opacity in ((202, 822, 712, 255), (352, 672, 840, 140)):
        draw.rounded_rectangle((x(left - 42), y(middle - 42), x(right + 42), y(middle + 42)), 42 * unit, fill=opacity)
    mark = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    mark.putalpha(alpha.resize((size, size), Image.Resampling.LANCZOS))
    return mark


def wordmark(width, height, color):
    """The icon and Bay's name, on the canvas Chromium's own wordmark fills."""
    canvas = Image.new("RGBA", (width, height), (0, 0, 0, 0))
    canvas.alpha_composite(icon(height))
    font = ImageFont.truetype(str(FONT), round(height * 0.72))
    semibold = [600 if axis["name"] == b"Weight" else axis["default"] for axis in font.get_variation_axes()]
    font.set_variation_by_axes(semibold)
    ImageDraw.Draw(canvas).text((round(height * 1.2), height / 2), "Bay", font=font, fill=color, anchor="lm")
    return canvas


def save(image, path):
    target = OUTPUT / path
    target.parent.mkdir(parents=True, exist_ok=True)
    image.save(target, optimize=True)


def mac_icons():
    """app.icns and the asset catalog of the notification helper, which looks in the catalog first."""
    with tempfile.TemporaryDirectory(prefix="bay-brand-") as temporary:
        catalog = Path(temporary) / "Assets.xcassets"
        shutil.copytree(ICONS, catalog / ICONS.name)
        built = Path(temporary) / "built"
        built.mkdir()
        subprocess.run(["xcrun", "actool", str(catalog), "--compile", str(built), "--app-icon", "AppIcon",
                        "--platform", "macosx", "--minimum-deployment-target", "14.0",
                        "--output-partial-info-plist", str(Path(temporary) / "Info.plist")],
                       check=True, stdout=subprocess.DEVNULL)
        target = OUTPUT / THEME / "chromium/mac"
        target.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(built / "AppIcon.icns", target / "app.icns")
        shutil.copyfile(built / "Assets.car", target / "Assets.car")


def main():
    shutil.rmtree(OUTPUT, ignore_errors=True)
    for size in (16, 24, 48, 64, 128, 256):
        save(icon(size), f"{THEME}/chromium/product_logo_{size}.png")
    for size in (24, 48, 64, 128, 256):
        save(icon(size), f"{THEME}/chromium/linux/product_logo_{size}.png")
    save(menu_bar_mark(22), f"{THEME}/chromium/product_logo_22_mono.png")
    for name in ("product_logo.svg", "product_logo_animation.svg"):
        shutil.copyfile(MARK, OUTPUT / THEME / "chromium" / name)
    for size in (16, 32):
        save(icon(size), f"{THEME}/default_100_percent/chromium/linux/product_logo_{size}.png")
    for scale in (1, 2):
        theme = f"{THEME}/default_{scale}00_percent/chromium"
        for size in (16, 32):
            save(icon(size * scale), f"{theme}/product_logo_{size}.png")
        version = f"components/resources/default_{scale}00_percent/chromium"
        for suffix, color in (("", "#3c3c43"), ("_white", "#ffffff")):
            save(wordmark(97 * scale, 22 * scale, color), f"{theme}/product_logo_name_22{suffix}.png")
            save(wordmark(171 * scale, 32 * scale, color), f"{version}/product_logo{suffix}.png")
    mac_icons()


if __name__ == "__main__":
    main()
