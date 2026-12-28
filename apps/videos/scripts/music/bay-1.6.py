"""The score for "What's new in Bay 1.6": the 1.5.4 groove's voices, on a new progression in D, synthesized here
from scratch (no samples).

85.714 BPM, so a bar is 2.8 s: exactly the intro card (84 thirtieths of a second), and the film's 49.17 s is just under
18 bars. Bar 1 is the intro (electric piano and pad alone), the groove runs under the recordings, the melody comes in
for the middle stretch, and the last bar is a Dmaj9 that rings out under the end card. A soft swell rises into every
scene change (SCENES, in thirtieths, as src/bay-1.6/index.tsx has them).

The voices and the mix are groove.py's.

usage: python3 scripts/music/bay-1.6.py   (needs numpy and scipy; writes public/music/bay-1.6.raw.wav, then
       ffmpeg's loudnorm makes public/music/bay-1.6.wav at -16 LUFS, -1.5 dBTP)
"""

from groove import render

# Scene starts after the intro, in thirtieths, incl. the performance scene's acts.
SCENES = [84, 309, 459, 543, 621, 713, 805, 945, 1095, 1265, 1375]

# One chord a bar, round the loop: Gmaj9, F#m7(add11), Em9, A13; the last bar is Dmaj9.
CHORDS = [
    ("G2", ["B3", "D4", "F#4", "A4"]),
    ("F#2", ["A3", "C#4", "E4", "B4"]),
    ("E2", ["G3", "B3", "D4", "F#4"]),
    ("A2", ["G3", "C#4", "F#4", "B4"]),
]
FINAL = ("D2", ["F#3", "A3", "C#4", "E4", "A4"])

# A pentatonic line over four bars: (bar in the loop, beat, length in beats, note).
MOTIF = [
    (0, 0.5, 0.5, "F#5"), (0, 1.0, 1.0, "A5"), (0, 2.0, 1.5, "B5"),
    (1, 0.5, 0.5, "A5"), (1, 1.0, 1.0, "F#5"), (1, 2.0, 2.0, "E5"),
    (2, 0.5, 1.0, "D5"), (2, 1.5, 0.5, "E5"), (2, 2.0, 1.0, "F#5"), (2, 3.0, 1.0, "A5"),
    (3, 0.0, 3.0, "F#5"),
]

render(
    "bay-1.6",
    seed=160,
    bars=18,
    length=1475 / 30 + 0.6,
    scenes=SCENES,
    chords=CHORDS,
    final=FINAL,
    motif=MOTIF,
    last_bell="A5",
)
