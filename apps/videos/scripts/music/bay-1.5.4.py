"""The score for "What's new in Bay 1.5.4": a warm lo-fi groove, synthesized here from scratch (no samples).

85.714 BPM, so a bar is 2.8 s: exactly the intro card (84 thirtieths of a second), and the film's 44.73 s is 16 bars.
Bar 1 is the intro (electric piano and pad alone), the groove runs under the recordings, the melody comes in for
the middle stretch, and the last bar is a Cmaj9 that rings out under the end card. A soft swell rises into every
scene change (SCENES, in thirtieths, as src/bay-1.5.4/index.tsx has them).

The voices and the mix are groove.py's.

usage: python3 scripts/music/bay-1.5.4.py   (needs numpy and scipy; writes public/music/bay-1.5.4.raw.wav, then
       ffmpeg's loudnorm makes public/music/bay-1.5.4.wav at -16 LUFS, -1.5 dBTP)
"""

from groove import render

# Scene starts after the intro, in thirtieths.
SCENES = [84, 270, 426, 554, 726, 822, 980, 1092, 1242]

# One chord a bar, round the loop: Fmaj9, Em7(add11), Dm9, G13; the last bar is Cmaj9.
CHORDS = [
    ("F2", ["A3", "C4", "E4", "G4"]),
    ("E2", ["G3", "B3", "D4", "A4"]),
    ("D2", ["F3", "A3", "C4", "E4"]),
    ("G2", ["F3", "B3", "E4", "A4"]),
]
FINAL = ("C2", ["E3", "G3", "B3", "D4", "G4"])

# A pentatonic line over four bars: (bar in the loop, beat, length in beats, note).
MOTIF = [
    (0, 0.5, 1.0, "E5"), (0, 1.5, 0.5, "G5"), (0, 2.0, 1.5, "A5"),
    (1, 0.5, 0.5, "G5"), (1, 1.0, 1.0, "E5"), (1, 2.0, 2.0, "D5"),
    (2, 0.5, 1.0, "C5"), (2, 1.5, 0.5, "D5"), (2, 2.0, 1.0, "E5"), (2, 3.0, 1.0, "G5"),
    (3, 0.0, 3.0, "E5"),
]

render(
    "bay-1.5.4",
    seed=154,
    bars=16,
    length=44.733 + 0.6,
    scenes=SCENES,
    chords=CHORDS,
    final=FINAL,
    motif=MOTIF,
    last_bell="G5",
)
