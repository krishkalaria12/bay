"""The film's music and sound, made from scratch: every note, drum and click here is synthesised.

120 BPM in D. Times are film seconds, taken from the picture in src/bay-horizon/film.ts.
"""
import json
import subprocess
from functools import lru_cache
from pathlib import Path
import numpy as np
from scipy.signal import butter, fftconvolve, sosfilt

SR, END = 48000, 54.0
N = int(SR * END)
OUT = Path(__file__).parents[2] / "public/music/bay-horizon.wav"
rng = np.random.default_rng(17)

def hz(n):
    return 440 * 2 ** ((n - 69) / 12)

def env(n, a, d, sus=0.0, r=0.0, hold=0.0):
    t = np.arange(n) / SR
    e = np.minimum(1, t / max(a, 1e-4)) * np.where(t < a, 1, sus + (1 - sus) * np.exp(-(t - a) / max(d, 1e-4)))
    if r:
        e *= np.clip((n / SR - t) / r, 0, 1) ** 1.5
    return e

def lp(x, f, order=2):
    return sosfilt(butter(order, min(f, SR * 0.45), fs=SR, output="sos"), x)

def hp(x, f, order=2):
    return sosfilt(butter(order, f, "high", fs=SR, output="sos"), x)

def bp(x, a, b):
    return sosfilt(butter(2, [a, b], "band", fs=SR, output="sos"), x)

def saw(f, n, ph=0.0):
    """Band-limited enough: a sawtooth with its step smoothed."""
    p = (np.arange(n) * f / SR + ph) % 1
    dt = f / SR
    y = 2 * p - 1
    a = p < dt
    y[a] -= -(p[a] / dt - 1) ** 2
    b = p > 1 - dt
    y[b] -= ((p[b] - 1) / dt + 1) ** 2
    return y

class Bus:
    def __init__(self):
        self.x = np.zeros((N + SR * 4, 2))
    def add(self, y, t, g=1.0, pan=0.0):
        i = int(round(t * SR))
        if y.ndim == 1:
            y = np.stack([y * np.cos((pan + 1) * np.pi / 4), y * np.sin((pan + 1) * np.pi / 4)], 1) * 1.414
        if i < 0:
            y, i = y[-i:], 0
        n = min(len(y), len(self.x) - i)
        if n > 0:
            self.x[i:i + n] += y[:n] * g

drums, bass, keys, pad, foley, bells = (Bus() for _ in range(6))

# MARK: Instruments

@lru_cache(None)
def kick(big=False):
    n = int(SR * (0.6 if big else 0.36))
    t = np.arange(n) / SR
    f = 46 + (150 if big else 120) * np.exp(-t / 0.028)
    y = np.sin(2 * np.pi * np.cumsum(f) / SR) * np.exp(-t / (0.2 if big else 0.11))
    return np.tanh(1.6 * y) * 0.8 + hp(rng.normal(0, 1, n), 2500) * np.exp(-t / 0.003) * 0.10

@lru_cache(None)
def clap():
    n = int(SR * 0.3)
    t = np.arange(n) / SR
    x = bp(rng.normal(0, 1, n), 900, 6500)
    e = sum(np.where(t >= d, np.exp(-(t - d) / 0.007), 0) for d in (0, 0.011, 0.021)) * 0.5 + np.where(t > 0.028, np.exp(-(t - 0.028) / 0.075), 0)
    return x * e * 0.55

@lru_cache(None)
def hat(v, long=False):
    n = int(SR * (0.22 if long else 0.07))
    r = np.random.default_rng(v)
    return hp(r.normal(0, 1, n), 7600, 4) * np.exp(-np.arange(n) / SR / (0.055 if long else 0.014)) * 0.5

@lru_cache(None)
def shaker(v):
    n = int(SR * 0.09)
    t = np.arange(n) / SR
    return bp(np.random.default_rng(90 + v).normal(0, 1, n), 4200, 11000) * np.sin(np.pi * np.clip(t / 0.09, 0, 1)) ** 2 * 0.4

def pluck(note, d=0.5, bright=1.0):
    """A soft electric-piano pluck: sine pairs with a decaying upper partial."""
    n = int(SR * (d + 0.5))
    t = np.arange(n) / SR
    f = hz(note)
    m = np.sin(2 * np.pi * f * 2 * t) * np.exp(-t / 0.10) * 1.1 * bright
    y = np.sin(2 * np.pi * f * t + m) + 0.22 * np.sin(2 * np.pi * f * 4.003 * t) * np.exp(-t / 0.05) * bright
    return y * env(n, 0.003, d * 0.6, r=0.2) * 0.3

def bell(note, d=1.6):
    n = int(SR * d)
    t = np.arange(n) / SR
    f = hz(note)
    y = sum(a * np.sin(2 * np.pi * f * k * t) * np.exp(-t / (d * q)) for k, a, q in ((1, 1, .34), (2.0, .45, .2), (3.01, .2, .1), (5.43, .1, .045)))
    return y * env(n, 0.002, 9, r=0.1) * 0.24

def sub(note, d):
    n = int(SR * d)
    t = np.arange(n) / SR
    f = hz(note)
    y = np.sin(2 * np.pi * f * t) + 0.35 * np.sin(4 * np.pi * f * t) + 0.5 * lp(saw(f, n), 420)
    return np.tanh(y * 0.9) * env(n, 0.006, 0.5, 0.55, r=0.05) * 0.5

def chord(notes, d, cut=1500, attack=0.25, release=0.6):
    n = int(SR * (d + release))
    out = np.zeros((n, 2))
    for i, m in enumerate(notes):
        for j, det in enumerate((-0.09, 0.0, 0.08)):
            y = saw(hz(m + det), n, (i * 0.37 + j * 0.21) % 1)
            p = (j - 1) * 0.7
            out[:, 0] += y * (1 - p) / 2
            out[:, 1] += y * (1 + p) / 2
    out = np.stack([lp(out[:, k], cut) for k in (0, 1)], 1)
    return out * env(n, attack, 9, 1, r=release)[:, None] * 0.055

def whoosh(d, f0, f1, peak=0.5, seed=0):
    """Air: noise through a band that slides, loudest at `peak` of its length."""
    n = int(SR * d)
    r = np.random.default_rng(300 + seed)
    x = r.normal(0, 1, (n, 2))
    t = np.linspace(0, 1, n)
    out, B = np.zeros((n, 2)), 24
    for b in range(B):
        c0 = (b + 0.5) / B
        f = f0 * (f1 / f0) ** c0
        w = np.clip(1 - np.abs(t - c0) * B / 1.6, 0, 1)
        lo, hi = f * 0.62, min(f * 1.6, 18000)
        for k in (0, 1):
            out[:, k] += bp(x[:, k], lo, hi) * w
    e = np.where(t < peak, (t / peak) ** 2.2, ((1 - t) / (1 - peak)) ** 2)
    return out * e[:, None] * 0.34

def tick(seed=0, f=2400):
    n = int(SR * 0.05)
    t = np.arange(n) / SR
    r = np.random.default_rng(500 + seed)
    return (bp(r.normal(0, 1, n), f * 0.7, f * 2.2) * np.exp(-t / 0.005) + 0.4 * np.sin(2 * np.pi * f * 0.23 * t) * np.exp(-t / 0.009)) * 0.5

def click(t, g=0.5, pan=0.2):
    foley.add(tick(int(t * 100), 3100), t, g, pan)
    foley.add(tick(int(t * 100) + 1, 2200), t + 0.085, g * 0.55, pan)

def pop(t, note, g=0.3, pan=0.0):
    n = int(SR * 0.12)
    x = np.arange(n) / SR
    foley.add(np.sin(2 * np.pi * np.cumsum(hz(note) * (1 + 0.8 * np.exp(-x / 0.012))) / SR) * np.exp(-x / 0.03) * 0.6, t, g, pan)

def boom(t, g=0.6):
    n = int(SR * 1.8)
    x = np.arange(n) / SR
    drums.add(np.sin(2 * np.pi * np.cumsum(38 + 46 * np.exp(-x / 0.07)) / SR) * np.exp(-x / 0.5) * 0.8, t, g)

# MARK: Chords

D, BM, G, A = (50, 57, 61, 64, 66), (47, 57, 62, 66, 69), (43, 59, 62, 66, 69), (45, 57, 61, 64, 71)
EM, FM = (40, 55, 62, 66, 71), (42, 57, 61, 64, 69)

def struck(ch, t, d, cut=1700, g=1.0):
    pad.add(chord(ch[1:], d, cut, 0.02, 0.35), t, 0.95 * g)
    bass.add(sub(ch[0] - (12 if ch[0] >= 47 else 0), min(d, 1.4)), t, 0.62 * g)

# MARK: 0–4.4  The sun, and the moon in front of it

def sweep(d, f0, f1, notes, g=1.0):
    """A chord whose filter opens from `f0` to `f1`."""
    n = int(SR * d)
    k = np.linspace(0, 1, n)[:, None]
    raw = np.stack([sum(saw(hz(m + x), n, 0.31 * i) for i, m in enumerate(notes)) for x in (-0.06, 0.06)], 1)
    dark, bright = (np.stack([lp(raw[:, j], f) for j in (0, 1)], 1) for f in (f0, f1))
    return (dark * (1 - k**2) + bright * k**2) * g / len(notes)

n = int(SR * 2.1)
roar = np.stack([bp(np.random.default_rng(40 + k).normal(0, 1, n), 60, 420) for k in (0, 1)], 1)
k = np.linspace(0, 1, n)[:, None]
foley.add(roar * (0.6 + 0.4 * k) * np.clip((1 - k) / 0.04, 0, 1) * 0.5, 0, 0.9)
pad.add(sweep(2.0, 300, 2600, (38, 45, 50, 57)) * np.minimum(1, np.arange(SR * 2) / SR / 0.05)[:, None], 0, 0.6)
boom(0, 0.75)
foley.add(whoosh(1.35, 200, 5200, 0.93, 1), 0.72, 1.1)
# Totality: everything stops but the corona.
boom(2.0, 1.0)
drums.add(kick(True), 2.0, 0.7)
pad.add(chord((50, 57, 62, 66, 69), 2.3, 620, 0.02, 0.5), 2.0, 0.6)
bass.add(sub(38, 1.4), 2.0, 0.4)
for j, m in enumerate((81, 88, 93)):
    bells.add(bell(m, 2.6), 2.05 + 0.11 * j, 0.34 - 0.07 * j, (-0.5, 0.1, 0.5)[j])
for t in (2.5, 2.75, 3.0, 3.25):
    foley.add(tick(int(t * 8), 3300), t, 0.3, 0.3)
foley.add(whoosh(0.5, 900, 9000, 0.95, 2), 3.02, 0.5)
# The diamond ring.
for j, m in enumerate((74, 81, 86, 90, 93, 98)):
    bells.add(bell(m, 2.8), 3.5 + 0.018 * j, 0.36, -0.6 + 0.24 * j)
pad.add(chord((43, 55, 62, 66, 69, 74), 1.0, 2200, 0.01, 0.5), 3.5, 0.95)
boom(3.5, 0.6)

# MARK: 4.4–7.25  Out of the eye: a hit as each picture comes whole, closer and closer together

PULLED = (4.5, 5.0, 5.5, 5.875, 6.125, 6.375, 6.625, 6.875, 7.0, 7.125)
CLIMB = (62, 66, 69, 74, 76, 78, 81, 85, 88, 90)
pad.add(sweep(2.85, 340, 5200, (33, 45, 52, 57, 61, 64)) * np.linspace(0.35, 1, int(SR * 2.85))[:, None] ** 1.4, 4.4, 0.5)
foley.add(whoosh(2.95, 180, 9000, 0.965, 5), 4.35, 0.8)
for i, (t, m) in enumerate(zip(PULLED, CLIMB)):
    loud = 0.44 + 0.26 * i / 9
    drums.add(kick(True), t, 0.85 * loud)
    drums.add(clap(), t, 0.42 * loud * (i > 2))
    foley.add(whoosh(0.32, 900 + 220 * i, 4200, 0.18, 30 + i), t - 0.05, 0.42 * loud, 0.6 * (-1) ** i)
    for o, g in ((0, 0.62), (-12, 0.45), (12, 0.2)):
        keys.add(pluck(m + o, 0.5, 1.2), t, g * loud, 0.4 * (-1) ** i)
# A wheel that spins up: ticks by how far the camera has come.
t = 4.5
while t < 7.2:
    foley.add(tick(int(t * 50) % 23, 2400 + 500 * (t - 4.5)), t, 0.14 + 0.07 * (t - 4.5), 0.6 * np.sin(9 * t))
    t += max(0.03, 0.25 * 0.42 ** (t - 4.5))

# MARK: 7.25–12  The bay, a question, the name

boom(7.25, 0.75)
drums.add(kick(True), 7.25, 0.7)
n = int(SR * 3.0)
sea = np.stack([lp(hp(np.random.default_rng(70 + k).normal(0, 1, n), 240), 1500) for k in (0, 1)], 1)
clock = np.arange(n) / SR
wash = 0.55 + 0.45 * np.sin(2 * np.pi * clock / 1.7 - 1.2)
foley.add(sea * (wash * np.minimum(1, clock / 0.2) * np.clip((n / SR - clock) / 1.0, 0, 1))[:, None] * 0.09, 7.25, 1.0)
pad.add(chord((50, 57, 62, 66, 69, 73), 2.1, 1000, 0.03, 0.7), 7.25, 0.68)
bass.add(sub(38, 1.8), 7.25, 0.4)
for t, m, g in ((7.25, 90, 0.5), (7.75, 85, 0.36), (8.25, 81, 0.34), (8.75, 78, 0.32), (9.0, 76, 0.26)):
    bells.add(bell(m, 2.6), t, g, 0.4 * np.sin(m))
# The sun goes down.
pad.add(chord((45, 57, 61, 64, 71), 0.75, 1500, 0.2, 0.15), 9.25, 0.85)
foley.add(whoosh(0.85, 2600, 300, 0.75, 3), 9.3, 0.6)
for j, m in enumerate((81, 78, 74)):
    pop(10.0 + (0, 0.32, 0.41)[j], 62 - 4 * j, 0.4, -0.35)
struck((50, 57, 62, 66, 69, 74), 10.0, 1.5, 1900, 1.05)
drums.add(kick(True), 10.0, 0.9)
boom(10.0, 0.7)
for t, m in ((10.14, 74), (10.23, 78), (10.32, 81)):
    keys.add(pluck(m, 0.8, 1.2), t, 0.62, 0.2)
    bells.add(bell(m + 12, 1.8), t, 0.36, 0.3)
    pop(t, m - 12, 0.4, 0.2)
for j, m in enumerate((86, 90, 93)):
    bells.add(bell(m, 1.4), 10.6 + j * 0.125, 0.2, 0.4)
for j, t in enumerate((11.0, 11.25, 11.375)):
    drums.add(clap(), t, 0.16 + 0.08 * j)
foley.add(whoosh(0.6, 300, 5200, 0.8, 4), 11.45, 0.65)
pop(11.86, 66, 0.55)

# MARK: Groove

def groove(a, b, chords, kicks=True, full=True, arp=True, cut=1700, level=1.0, half=False):
    """Every part of the tour starts its own phrase."""
    t = a
    while t < b - 1e-6:
        beat = round((t - a) / 0.25)
        ch = chords[int((t - a) / 2 + 1e-6) % len(chords)]
        if kicks and beat % (8 if half else 2) == 0:
            drums.add(kick(), t, 0.82 * level)
        if half and beat % 8 == 5:
            drums.add(kick(), t, 0.5 * level)
        if (beat % 8 == 4) if half else (beat % 4 == 2):
            drums.add(clap(), t, 0.44 * level)
        if full:
            if beat % 2 == 1:
                drums.add(hat(beat % 5, beat % 8 == 7), t, 0.34 * level, 0.18)
            drums.add(shaker(beat % 3), t, 0.30 * level, -0.3)
            drums.add(shaker((beat + 1) % 3), t + 0.125 + 0.008, 0.17 * level, -0.3)
        root = ch[0] - (12 if ch[0] >= 47 else 0)
        pat = (1, 0, 0, 1, 0, 1, 0, 0) if not half else (1, 0, 0, 0, 0, 1, 0, 0)
        if pat[beat % 8]:
            bass.add(sub(root + (12 if beat % 8 == 5 and not half else 0), 0.42 if not half else 0.8), t, 0.66 * level)
        if beat % 8 == 0:
            pad.add(chord(ch[1:], min(1.98, b - t), cut, 0.03, 0.12), t, 0.82 * level)
        if arp:
            order = (4, 2, 3, 1, 4, 3, 2, 3)
            keys.add(pluck(ch[order[beat % 8]] + 12 + (12 if beat % 8 in (2, 6) else 0), 0.32, 0.9), t, 0.34 * level, 0.45 * np.sin(beat * 1.9))
        t += 0.25

groove(12.0, 13.0, (D,), full=False, cut=1500)
groove(13.5, 14.75, (G,), cut=1900)
groove(17.25, 19.0, (A,), cut=2000)
groove(19.0, 25.0, (D, BM, G, A), cut=2100)
groove(25.0, 26.75, (BM,), cut=1300, level=0.88)
groove(27.0, 28.5, (D,), cut=2300)
groove(28.5, 34.5, (G, A, BM), cut=2300)
groove(34.5, 37.0, (D, A), cut=2000, level=0.94)
groove(37.0, 39.0, (G,), cut=2300, level=0.94)
groove(39.0, 43.0, (BM, G), full=False, cut=950, level=0.88, half=True)
groove(43.0, 46.0, (EM, A), full=False, cut=1200, level=0.9, half=True)
groove(46.5, 47.5, (D,), cut=1700, level=0.8)
groove(47.5, 50.0, (G, A), cut=2800, level=1.05)
for t in (12.0, 19.0, 28.5, 39.0, 47.5):
    boom(t, 0.42)
    drums.add(kick(True), t, 0.45)

# MARK: What the picture does

def swipe(t, seed, g=0.5):
    foley.add(whoosh(0.7, 320, 2800, 0.45, seed), t, g)

for j in range(9):                                              # the dock opens out
    foley.add(tick(20 + j, 1800 + 90 * j), 11.98 + 0.025 * j, 0.16, 0.6 * (-1) ** j)
click(13.0, 1.0, 0.0)
foley.add(whoosh(0.46, 260, 6400, 0.9, 7), 12.97, 0.85)
for j in range(10):
    foley.add(tick(40 + j, 2600 + 100 * j), 13.04 + 0.038 * j, 0.22, 0.1)
struck((50, 57, 62, 66, 69, 74), 13.422, 0.9, 2600, 0.8)        # painted
boom(13.422, 0.7)
bells.add(bell(86, 1.6), 13.422, 0.5)
bells.add(bell(93, 1.6), 13.48, 0.3, 0.3)
foley.add(whoosh(0.7, 4200, 300, 0.5, 20), 14.7, 0.7)           # the window folds into a bar
for j, m in enumerate((50, 62, 57)):
    pop(15.14 + 0.07 * j, m, 0.5, (-0.3, 0.3, 0)[j])
pad.add(chord((45, 57, 61, 64, 69), 2.2, 1000, 0.2, 0.2), 15.0, 0.85)
for t in (15.25, 15.5):
    foley.add(tick(70, 1500), t, 0.8)
drums.add(kick(True), 15.75, 0.9)
for j in range(20):
    foley.add(tick(300 + j, 2400 + 60 * j), 15.75 + 0.039 * j, 0.24, 0.3)
for ms, m, g in ((422, 86, 0.75), (518, 74, 0.34), (779, 62, 0.34)):
    bells.add(bell(m, 1.8), 15.75 + ms / 1000, g, 0.2)
    pop(15.75 + ms / 1000, m - 12, 0.6 * g + 0.1)
drums.add(clap(), 16.172, 0.5)
struck(D, 16.172, 1.0, 1900, 0.8)
foley.add(whoosh(0.5, 500, 3200, 0.4, 21), 17.05, 0.45)
for j in range(3):
    pop(17.25 + j * 0.06, 64 - 3 * j, 0.45, (-0.3, 0, 0.3)[j])
foley.add(whoosh(0.6, 260, 3600, 0.5, 10), 18.85, 0.8)          # the bar floods the picture
click(20.52, 0.9, -0.4)
foley.add(whoosh(0.5, 700, 3600, 0.5, 11), 20.56, 0.5)
click(22.75, 0.9, 0.45)
pop(22.84, 62, 0.45, -0.3)
pop(22.92, 69, 0.45, 0.4)
foley.add(tick(61, 900), 23.75, 0.55)
foley.add(whoosh(0.85, 260, 1100, 0.5, 12), 23.75, 0.34)
foley.add(tick(62, 800), 24.55, 0.55)
foley.add(whoosh(0.4, 600, 2800, 0.6, 22), 24.75, 0.4)
for t in (25.3, 25.5):                                          # ⌘T
    foley.add(tick(int(t * 1000), 1400), t, 1.0, -0.15)
    foley.add(tick(int(t * 1000) + 1, 700), t + 0.004, 0.7, -0.15)
pop(25.65, 66, 0.4)
for j, t in enumerate((26.12, 26.28, 26.48)):
    foley.add(tick(40 + j, 1700 + 160 * j), t, 0.95, 0.1 * j)
foley.add(tick(50, 1200), 26.88, 1.1)
foley.add(whoosh(0.3, 900, 6400, 0.8, 9), 26.76, 0.6)
boom(27.0, 0.7)
bells.add(bell(86, 1.6), 27.0, 0.45)
swipe(28.45, 14, 0.4)
pop(28.8, 67, 0.4, 0.4)
foley.add(tick(63, 900), 29.75, 0.5, 0.4)
# The colour wheel is played: a glide up the scale and home again.
for j, (t, m) in enumerate(zip(np.arange(29.875, 32.1, 0.125), (78, 81, 83, 85, 86, 90, 88, 86, 85, 88, 90, 93, 90, 88, 86, 85, 83, 81))):
    bells.add(bell(m, 1.0), t, 0.24, 0.7 * np.sin(j * 0.7))
click(32.75, 0.9, 0.4)
pop(32.95, 74, 0.45, -0.2)
click(34.49, 0.9, -0.5)
pop(34.6, 69, 0.4, 0.2)
# One space, then the other: the same three notes, down and home again.
for t, notes, pan in ((35.5, (69, 66, 62), -0.6), (37.0, (66, 69, 74), 0.6)):
    click(t, 0.9, -0.5)
    foley.add(whoosh(0.6, 380, 3400, 0.4, int(t)), t + 0.02, 0.6, pan)
    for j, m in enumerate(notes):
        pop(t + 0.1 + 0.07 * j, m, 0.36, pan * (1 - j))
        bells.add(bell(m + 12, 1.4), t + 0.1 + 0.07 * j, 0.3, pan * (1 - j))
swipe(39.05, 15, 0.45)
r = np.random.default_rng(6)
t, j = 39.45, 0
while t < 40.55:
    foley.add(tick(100 + j, 1500 + 500 * r.random()), t, 0.20 + 0.16 * r.random(), -0.25 + 0.5 * (t - 39.45))
    t += 0.034 + 0.026 * r.random()
    j += 1
foley.add(whoosh(0.8, 320, 2600, 0.45, 16), 40.62, 0.6)
pop(41.1, 64, 0.35, 0.4)
click(42.33, 0.95, 0.35)
bells.add(bell(74, 1.0), 42.4, 0.3, 0.4)
for j, t in enumerate(np.arange(42.5, 46.0, 0.25)):
    drums.add(shaker(j % 3), t, 0.3, -0.25)
# Every fact the page takes is a step up a D pentatonic.
for j, m in enumerate((66, 69, 71, 74, 76, 78, 81)):
    t = 43.0 + 0.375 * j
    foley.add(tick(200 + j, 2000), t, 0.45, 0.4)
    bells.add(bell(m + 12, 1.1), t, 0.32, 0.35)
    keys.add(pluck(m, 0.5), t, 0.26, -0.35)
for j, m in enumerate((62, 69, 74, 78, 81, 86)):                # booked
    bells.add(bell(m, 2.4), 46.0 + j * 0.035, 0.38, -0.5 + 0.2 * j)
drums.add(kick(True), 46.0, 0.85)
boom(46.0, 0.6)
struck((50, 57, 62, 66, 69, 74), 46.0, 0.6, 1700)
swipe(46.2, 23, 0.4)
foley.add(whoosh(0.7, 300, 5200, 0.8, 17), 47.0, 0.7)
# The list ticks past the mark, slower and slower.
ROWS = 12
for j in range(1, ROWS + 1):
    t = 47.95 + 2 * (1 - (1 - (j - 0.5) / ROWS) ** (1 / 2.6))
    foley.add(tick(400 + j, 1900), t, 0.75, 0.3)
    keys.add(pluck((74, 76, 78, 81, 83, 86)[j % 6], 0.2, 1.1), t, 0.3, 0.4)
foley.add(whoosh(0.65, 400, 6400, 0.85, 18), 49.95, 0.7)
# Center Cut's last card: one hit, one long D.
boom(50.5, 1.0)
drums.add(kick(True), 50.5, 1.0)
drums.add(clap(), 50.5, 0.4)
pad.add(chord((38, 50, 57, 62, 66, 69, 73), 1.6, 2000, 0.01, 1.8), 50.5, 1.2)
bass.add(sub(38, 2.2), 50.5, 0.7)
for j, m in enumerate((74, 78, 81, 86, 90)):
    bells.add(bell(m, 2.8), 50.5 + j * 0.125, 0.36 - 0.04 * j, (-0.4, 0.4, 0, -0.2, 0.3)[j])

# MARK: Mix

def reverb(x, seconds=2.2, seed=3, bright=5200):
    n = int(SR * seconds)
    r = np.random.default_rng(seed)
    t = np.arange(n) / SR
    out = np.zeros_like(x)
    for k in (0, 1):
        ir = lp(hp(r.normal(0, 1, n), 220), bright) * np.exp(-t / (seconds / 5.2))
        ir[: int(0.012 * SR)] = 0
        ir /= np.sqrt((ir**2).sum())
        out[:, k] = fftconvolve(x[:, k], ir)[: len(x)]
    return out

# Everything but the drums breathes with the kick.
duck = np.ones(len(drums.x))
low = np.abs(lp(drums.x.mean(1), 110))
follow = sosfilt(butter(1, 9, fs=SR, output="sos"), low)
duck = 1 - 0.55 * np.clip(follow / (np.percentile(follow, 99.5) + 1e-9), 0, 1)

music = pad.x * duck[:, None] ** 1.3 * 1.1 + bass.x * duck[:, None] * 0.62 + keys.x * duck[:, None] ** 0.5 * 1.75 + bells.x * 1.3
wet = reverb(pad.x * 0.25 + keys.x * 0.55 + bells.x * 0.8 + foley.x * 0.14 + drums.x * 0.05)
mix = music + drums.x * 0.6 + hp(drums.x.T, 700).T * 0.35 + foley.x * 0.85 + wet * 0.6
mix = hp(mix.T, 32).T[:N]
mix = mix + 0.45 * hp(mix.T, 2200).T          # a little air
side = (mix[:, 0] - mix[:, 1]) / 2
mid = (mix[:, 0] + mix[:, 1]) / 2
side = hp(side, 140)
mix = np.stack([mid + side, mid - side], 1)
mix /= np.percentile(np.abs(mix), 99.7)
mix = np.tanh(mix * 0.82) / np.tanh(1.0)
fade = np.clip((END - 0.12 - np.arange(N) / SR) / 1.6, 0, 1) ** 1.4
mix *= fade[:, None]
mix[: int(0.002 * SR)] *= np.linspace(0, 1, int(0.002 * SR))[:, None]

if __name__ == "__main__":
    raw = OUT.with_suffix(".raw.wav")
    p = subprocess.Popen(["ffmpeg", "-v", "error", "-y", "-f", "f32le", "-ar", str(SR), "-ac", "2", "-i", "-", str(raw)], stdin=subprocess.PIPE)
    p.communicate((mix * 0.7).astype("<f4").tobytes())
    probe = subprocess.run(["ffmpeg", "-hide_banner", "-i", str(raw), "-af", "loudnorm=I=-14.5:TP=-1.5:LRA=11:print_format=json", "-f", "null", "-"], capture_output=True, text=True).stderr
    m = json.loads(probe[probe.rindex("{"):probe.rindex("}") + 1])
    gain = min(-14.5 - float(m["input_i"]), 20)
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", str(raw), "-af",
                    f"volume={gain:.2f}dB,aresample=192000,alimiter=limit=0.80:attack=2:release=60:level=false,aresample={SR}", str(OUT)], check=True)
    raw.unlink()
    print("score", {k: m[k] for k in ("input_i", "input_tp", "input_lra")}, "gain", round(gain, 2))
