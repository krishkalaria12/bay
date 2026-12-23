"""Squares up the opening's photos: each one is moved, scaled and stretched so its circle lands on the same spot.

    python scripts/bay-horizon/plates.py    (OpenCV, numpy; photos in ~/Movies/bay-horizon-rec/photos)

Every plate is square with its circle at the centre. The ones the camera backs out of melt into transparency past it.
"""
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import cv2
import numpy as np

PHOTOS = Path.home() / "Movies/bay-horizon-rec/photos"
OUT = Path(__file__).parents[2] / "public/bay-horizon/light"
# Photo, its circle in its own pixels (centre x, y, radius x, y), the circle's radius and the side of the plate, and
# where the photo melts away, in radii.
PLATES = {
    "sun": ("filament", 2048, 2048, 1600, 1600, 1600, 4096, None),
    "eclipse": ("eclipse", 2566, 1677, 672, 672, 672, 3040, None),
    "diamond": ("diamond", 2436, 1798, 352, 352, 672, 3040, None),
    "iris": ("iris60", 1920, 1386, 1206, 1206, 1206, 2480, (0.985, 1.015)),
    "rose": ("rose82", 1278, 1096, 1052, 990, 1030, 2300, (1.01, 1.09)),
    "galaxy": ("whirl", 1361, 1229, 1000, 1000, 1000, 2700, (0.75, 1.3)),
    "stars": ("stars58", 4760, 1870, 1500, 1500, 1100, 2700, (0.8, 1.2)),
    "dome": ("vatican", 1916, 1247, 800, 800, 800, 2500, (1.15, 1.5)),
    "sparks": ("sparks11", 1945, 1545, 430, 430, 460, 2140, (1.4, 2.25)),
}


def ease(k):
    k = np.clip(k, 0, 1)
    return k * k * (3 - 2 * k)


def plate(name):
    photo, cx, cy, rx, ry, radius, side, melt = PLATES[name]
    image = cv2.imread(str(PHOTOS / f"{photo}.jpg"))
    # Shrunk first, so the warp doesn't alias.
    s = min(1, radius / max(rx, ry) * 1.6)
    if s < 1:
        image = cv2.resize(image, None, fx=s, fy=s, interpolation=cv2.INTER_AREA)
    x, y = radius / (rx * s), radius / (ry * s)
    M = np.float64([[x, 0, side / 2 - x * cx * s], [0, y, side / 2 - y * cy * s]])
    out = cv2.warpAffine(image, M, (side, side), flags=cv2.INTER_LANCZOS4, borderMode=cv2.BORDER_CONSTANT)
    if name == "sun":
        # The photo's own edges cut the corona off.
        reach = np.minimum(np.arange(side), np.arange(side)[::-1]) / 300
        out = (out * (ease(reach)[:, None] * ease(reach)[None])[..., None]).astype(np.uint8)
    if not melt:
        cv2.imwrite(str(OUT / f"{name}.jpg"), out, [cv2.IMWRITE_JPEG_QUALITY, 92])
        return
    yy, xx = np.mgrid[0:side, 0:side]
    keep = 1 - ease((np.hypot(xx - side / 2, yy - side / 2) / radius - melt[0]) / (melt[1] - melt[0]))
    if name not in ("iris", "rose"):
        # And before the photo's own edge. Those two end well inside theirs.
        inside = cv2.warpAffine(np.full(image.shape[:2], 255, np.uint8), M, (side, side), borderValue=0)
        inside[[0, -1]] = 0
        inside[:, [0, -1]] = 0
        keep = np.minimum(keep, ease(cv2.distanceTransform(inside, cv2.DIST_L2, 5) / (0.25 * radius)))
    cv2.imwrite(str(OUT / f"{name}.webp"), np.dstack([out, (keep * 255).astype(np.uint8)]), [cv2.IMWRITE_WEBP_QUALITY, 92])


if __name__ == "__main__":
    OUT.mkdir(parents=True, exist_ok=True)
    with ThreadPoolExecutor(4) as pool:
        list(pool.map(plate, sys.argv[1:] or PLATES))
