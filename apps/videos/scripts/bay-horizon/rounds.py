"""Shoots the opening as film: one circle, locked in the middle of the frame, in a new place at every cut.

    uv run --with opencv-python-headless --with numpy scripts/bay-horizon/rounds.py [--check sheet.png]

24 frames a second behind a half-open shutter, 2.2:1, one grade, in the 60 fps file the film needs. The clips are in
~/Movies/bay-horizon-rec/rounds: the README lists them. `--check` leaves the file alone and draws the first, middle and
last frame of each shot, graded, under the guide circle.
"""
import subprocess
import sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
import cv2
import numpy as np

CLIPS = Path.home() / "Movies/bay-horizon-rec/rounds"
PUBLIC = Path(__file__).parents[2] / "public/bay-horizon"
W, H, FPS, R = 2560, 1440, 24, 500
BAR = (H - round(W / 2.2)) // 2
START, LANDED, REST_AT, END = 0.5, 8.0, 9.3, 9.75  # film seconds
BEAT = 12  # frames, at 120 BPM

# Alone against a clear sky: there, the frame can be wider than the picture, and the sky goes on.
CLEAR = {"NHQ201712030003.jpg"}
# file, seconds in, speed, frames, exposure, then the circle's x, y and radius as fractions of the picture's width,
# height and height: where it is at the first frame and, if it moves, at the last. A still has speed 0.
SHOTS = [
    ("full/20962-open.mp4", 0, 1.0, 2 * BEAT, 0.92, (0.505, 0.505, 0.375)),  # an eye opens
    ("full/32085.mp4", 3.0, 1.5, BEAT, 1.15, (0.490, 0.450, 0.350)),  # clay on the wheel
    ("full/13733.mp4", 3.58, 1.0, BEAT, 2.0, (0.440, 0.350, 0.290), (0.360, 0.640, 0.300)),  # a ball falls through a hoop
    ("uhd/43494.mp4", 2.44, 1.16, BEAT, 1.15, (0.530, 0.722, 0.148), (0.477, 0.722, 0.148)),  # a free kick
    ("full/45565.mp4", 0.5, 1.5, BEAT // 2, 1.25, (0.550, 0.570, 0.330)),  # hands on a drum
    ("full/4992.mp4", 1.0, 5.0, BEAT // 2, 1.1, (0.520, 0.470, 0.260), (0.519, 0.464, 0.260)),  # coffee, turning
    ("uhd/39822.mp4", 6.0, 6.0, BEAT // 2, 1.35, (0.487, 0.500, 0.480)),  # a watch
    ("volvox_73191605.webm", 55.0, 2.0, BEAT // 2, 1.0, (0.475, 0.500, 0.480)),  # Volvox, half a millimetre across
    ("nasa/c_chute.mp4", 4.0, 1.9, BEAT, 0.98, (0.250, 0.475, 0.1610), (0.234, 0.520, 0.1610)),  # a parachute opens at Mars
    ("nasa/c_webb.mp4", 10.9, 2.0, BEAT, 1.7, (0.529, 0.420, 0.370), (0.529, 0.462, 0.370)),  # the Webb telescope's mirror
    ("urchin.jpg", 0, 0, BEAT // 4, 1.15, (0.494, 0.462, 0.290)),  # a sea urchin
    ("full/36242.mp4", 25.3, 3.0, BEAT // 4, 0.95, (0.475, 0.485, 0.450)),  # a dandelion
    ("iss075e0274930.jpg", 0, 0, BEAT // 4, 1.1, (0.455, 0.487, 0.380)),  # the Richat Structure
    ("iss064e026165.jpg", 0, 0, BEAT // 4, 1.2, (0.520, 0.543, 0.310)),  # an atoll
    ("iss069e090102.jpg", 0, 0, BEAT // 4, 0.95, (0.543, 0.520, 0.250)),  # the eye of a hurricane
    ("iss029e043374.jpg", 0, 0, BEAT // 4, 1.05, (0.505, 0.565, 0.177)),  # the Space Station's window
    ("nasa/c_shield.mp4", 3.1, 1.6, BEAT // 2, 1.05, (0.481, 0.464, 0.1790), (0.478, 0.431, 0.1790)),  # a heat shield falls to Mars
    ("nasa/c_flame.mp4", 26.0, 3.0, BEAT // 4, 1.2, (0.572, 0.420, 0.270)),  # fire without gravity
    ("NHQ201712030002.jpg", 0, 0, BEAT // 4, 1.4, (0.445, 0.335, 0.220)),  # the Moon rises over Washington
    ("NHQ201712030003.jpg", 0, 0, BEAT // 4, 1.1, (0.470, 0.470, 0.385)),  # a plane crosses it
    ("nasa/c_sun.mp4", 24.0, 3.0, BEAT // 4, 1.3, (0.500, 0.500, 0.455)),  # the Sun itself
    ("eclipse", 0, 0, 3 * BEAT, 1.0, (0.502, 0.499, 0.221)),  # and the Moon in front of it
    ("sunset", 0, 0, round((END - LANDED) * FPS), 1.0, ()),
]


def smooth(x):
    k = np.clip(x, 0, 1)
    return k * k * k * (10 + k * (-15 + k * 6))


def swing(x):
    """The film's camera move, from src/bay-horizon/time.ts."""
    k = np.clip(x, 0, 1)
    a = k**2.3
    return a / (a + (1 - k) ** 3.6)


def place(image, at, z, to=(W / 2, H / 2)):
    M = np.float64([[z, 0, to[0] - z * at[0]], [0, z, to[1] - z * at[1]]])
    if z < 0.6:
        image, M[:, :2] = cv2.resize(image, None, fx=z, fy=z, interpolation=cv2.INTER_AREA), np.eye(2)
    return cv2.warpAffine(image, M, (W, H), flags=cv2.INTER_CUBIC, borderMode=cv2.BORDER_REPLICATE)


class Clip:
    def __init__(self, path):
        self.clip = cv2.VideoCapture(str(path))
        self.fps, self.at, self.image = self.clip.get(cv2.CAP_PROP_FPS), -1, None

    def exposed(self, a, b):
        """The mean of the frames shown from `a` to `b` seconds: what a shutter open that long would catch."""
        first, last = int(a * self.fps), max(int(a * self.fps), int(b * self.fps - 1e-6))
        while self.at < first - 1:  # reading on never misses, as seeking does
            self.clip.grab()
            self.at += 1
        frames = [self.image] if self.at >= first else []
        while self.at < last:
            ok, self.image = self.clip.read()
            assert ok, "the clip ends too early"
            self.at += 1
            frames.append(self.image)
        return np.mean(frames, axis=0, dtype=np.float32) if len(frames) > 1 else frames[0].astype(np.float32)


def eclipse(count):
    """Two photos from one camera: totality, then the first of the Sun, which burns out the film."""
    dark, ring = (cv2.imread(str(CLIPS / f"eclipse/{name}.jpg")).astype(np.float32) for name in ("eclipse", "diamond"))
    z = R / 670
    dark, ring = place(dark, (1527, 1517), z), place(ring, (1525, 1537), z)
    for i in range(count):
        t = i / FPS
        seen = smooth((t - 0.12) / 0.5)  # after a breath of black
        burst = np.clip((t - 1.08) / 0.4, 0, 1) ** 2.2
        frame = dark * (seen * 0.95) * (1 - burst) + ring * burst * (1 + 1.6 * burst)
        yield frame


def sunset(count):
    """The sun over a bay, in the same circle; then the camera backs away. It ends where opening.ts draws its own."""
    clip = Clip(PUBLIC / "sunset.mp4")
    for i in range(count):
        t = LANDED + i / FPS
        image = clip.exposed(t - 5.55, t - 5.55 + 0.5 / FPS)
        source = t - 5.55 + 2.8
        sun = 983.7 + 6.51 * source, 332.8 - 5.9 * source
        total = 0
        moving = 8 if t < LANDED + 1.1 else 1
        for n in range(moving):
            r = R * (231 / R) ** swing((t - LANDED + n / moving * 0.5 / FPS) / 1.15)
            total = total + place(image, sun, r / 159.5, (W / 2, 330 + 390 * (r - 231) / (R - 231)))
        yield total / moving


def shoot(n):
    """The shot's frames, its circle on the guide."""
    file, begin, speed, count, _, *circles = SHOTS[n]
    if file in ("eclipse", "sunset"):
        yield from (eclipse if file == "eclipse" else sunset)(count)
        return
    path = CLIPS / file
    clip = Clip(path) if speed else None
    still = None if speed else cv2.imread(str(path)).astype(np.float32)
    for i in range(count):
        a = begin + i / FPS * speed
        image = clip.exposed(a, a + 0.5 / FPS * speed) if clip else still
        h, w = image.shape[:2]
        x, y, r = np.array(circles[0]) + (np.array(circles[-1]) - circles[0]) * (i / max(1, count - 1))
        x, y, r = x * w, y * h, r * h
        # As near the guide as leaves no edge in the frame.
        z = R / r if file in CLEAR else max(R / r, W / 2 / min(x, w - x), (H / 2 - BAR) / min(y, h - y))
        yield place(image, (x, y), z)


yy, xx = np.mgrid[0:H, 0:W].astype(np.float32)
AWAY = np.sqrt(((xx - W / 2) / (W / 2)) ** 2 + ((yy - H / 2) / (W / 2)) ** 2)[..., None]


def develop(frame, exposure, rng, film=1.0, bars=1.0):
    """One film stock and one lens for all of it, blue in the shadows and gold in the light. At `film` 0, no film at all."""
    plain = frame / 255
    k = plain * exposure
    grey = k @ np.float32([0.07, 0.72, 0.21])
    # What is brighter than the film can hold glows red in it, and white in the lens.
    small = cv2.resize(np.maximum(k - 0.62, 0) * (grey[..., None] > 0.5), (W // 8, H // 8), interpolation=cv2.INTER_AREA)
    near, far = (cv2.resize(cv2.GaussianBlur(small, (0, 0), s), (W, H), interpolation=cv2.INTER_CUBIC) for s in (3, 16))
    k = k + near * np.float32([0.15, 0.32, 0.75]) + far * 0.7
    k = grey[..., None] + (k - grey[..., None]) * 0.8
    k *= 1 - 0.62 * np.clip(AWAY - 0.25, 0, 1) ** 1.6
    k = np.clip(k, 0, None)
    # The print: a soft toe, a long shoulder.
    k = k**1.38
    k = 1.06 * k * (1 + 0.55 * k) / (1 + 0.62 * k + 0.32 * k * k)
    light = np.clip(k @ np.float32([0.07, 0.72, 0.21]), 0, 1)[..., None]
    k = k + (1 - light) ** 3 * np.float32([0.035, 0.016, 0.002]) * np.minimum(1, light * 14 + 0.25)
    k = k * (1 + light * np.float32([-0.13, -0.005, 0.05]))
    grain = cv2.GaussianBlur(rng.normal(0, 1, (H, W)).astype(np.float32), (0, 0), 0.9)[..., None]
    k = k + grain * 0.075 * (0.25 + np.sqrt(np.clip(light, 0, 1)) * (1 - 0.7 * light))
    k = plain + (k - plain) * film
    edge = round(BAR * bars)
    if edge:
        k[:edge] = k[H - edge :] = 0
    return np.clip(k * 255 + 0.5, 0, 255).astype(np.uint8)


def make(n):
    cv2.setNumThreads(2)
    rng = np.random.default_rng(n)
    file, *_, exposure, _ = (*SHOTS[n][:5], None)
    done = []
    for i, frame in enumerate(shoot(n)):
        if file == "sunset":
            t = i / FPS
            # The flash dies away, and film gives way to the screen by the time the drawn sun takes over.
            film = 1 - smooth((t - 0.55) / (REST_AT - LANDED - 0.55))
            out = develop(frame, 1 + 0.75 * np.exp(-t / 0.1), rng, film, 1 - swing((t - 0.1) / 1.0))
        else:
            up = smooth((i + 1) / 5) if n == 0 else 1
            out = develop(frame * up, exposure, rng)
        done.append(out)
    return done


def check(n):
    frames, row = make(n), []
    for i in (0, len(frames) // 2, -1):
        frame = frames[i].copy()
        cv2.circle(frame, (W // 2, H // 2), R, (0, 255, 255), 2, cv2.LINE_AA)
        cv2.putText(frame, f"{n} {SHOTS[n][0]}", (30, 90), 0, 2.4, (0, 255, 0), 5)
        row.append(cv2.resize(frame, (400, 225), interpolation=cv2.INTER_AREA))
    return np.hstack(row)


if __name__ == "__main__":
    assert sum(shot[3] for shot in SHOTS) == round((END - START) * FPS), sum(shot[3] for shot in SHOTS)
    with ProcessPoolExecutor(3) as pool:
        if "--check" in sys.argv:
            rows = list(pool.map(check, range(len(SHOTS))))
            rows += [np.zeros_like(rows[0])] * (-len(rows) % 2)
            cv2.imwrite(sys.argv[-1], np.vstack([np.hstack(rows[i : i + 2]) for i in range(0, len(rows), 2)]))
            sys.exit()
        encode = subprocess.Popen(
            ["ffmpeg", "-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "bgr24", "-s", f"{W}x{H}", "-r", str(FPS), "-i", "-",
             "-vf", "fps=60:round=up,scale=out_color_matrix=bt709:out_range=tv", "-c:v", "libx264", "-preset", "medium", "-crf", "21", "-g", "15", "-bf", "0",
             "-pix_fmt", "yuv420p", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-movflags", "+faststart",
             str(PUBLIC / "rounds.mp4")],
            stdin=subprocess.PIPE,
        )
        # A few shots at a time: all of them at once would take 2 GB.
        for n in range(0, len(SHOTS), 3):
            for frames in pool.map(make, range(n, min(n + 3, len(SHOTS)))):
                for frame in frames:
                    encode.stdin.write(frame.tobytes())
        encode.stdin.close()
        assert encode.wait() == 0
