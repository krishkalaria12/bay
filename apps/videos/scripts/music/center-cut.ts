import { required } from "../../src/required.ts";
// Run with Node 24. Render the complete stereo score offline so Studio can
// scrub through every cut without having to prime an audio context.
import { writeFileSync } from "node:fs";
import { bassChange, clock, duration, randomStream, shots, wordmark } from "../../src/center-cut/timeline.ts";

const rate = 48000;
const samples = (seconds: number) => Math.round(seconds * rate);
const left = new Float64Array(samples(duration / clock));
const right = new Float64Array(left.length);
const tau = 2 * Math.PI;
const rng = randomStream(97);
const normal = () => Math.sqrt(-2 * Math.log(1 - rng())) * Math.cos(tau * rng());

function add(at: number, seconds: number, pan: number, voice: (t: number) => number) {
  const start = samples(at);
  const count = Math.min(samples(seconds), left.length - start);
  const l = Math.sqrt(1 - pan),
    r = Math.sqrt(1 + pan);
  for (let i = 0; i < count; i++) {
    const v = voice(i / rate);
    if (start + i < 0) continue;
    left[start + i] = required(left[start + i]) + l * v;
    right[start + i] = required(right[start + i]) + r * v;
  }
}

// Two Butterworth sections shape each noise burst. Normalize before applying
// its envelope so different bandwidths keep the same perceived attack.
function noise(seconds: number, low: number, high: number) {
  const signal = Float64Array.from({ length: samples(seconds) }, normal);
  for (const [hz, sign] of [
    [low, -1],
    [high, 1],
  ] as const) {
    const k = Math.tan((Math.PI * hz) / rate);
    const scale = 1 / (1 + Math.SQRT2 * k + k * k);
    const b = (sign === 1 ? k * k : 1) * scale;
    const a1 = 2 * (k * k - 1) * scale;
    const a2 = (1 - Math.SQRT2 * k + k * k) * scale;
    let x1 = 0,
      x2 = 0,
      y1 = 0,
      y2 = 0;
    for (let i = 0; i < signal.length; i++) {
      const x = required(signal[i]);
      const y = b * (x + sign * 2 * x1 + x2) - a1 * y1 - a2 * y2;
      signal[i] = y;
      x2 = x1;
      x1 = x;
      y2 = y1;
      y1 = y;
    }
  }
  const rms = Math.sqrt(signal.reduce((sum, v) => sum + v * v, 0) / signal.length);
  return (t: number) => required(signal[samples(t)]) / rms;
}

const env = (t: number, attack: number, decay: number) => (1 - Math.exp(-t / attack)) * Math.exp(-t / decay);
const ping = (t: number, f: number, drop = 0.12, decay = 0.005, phase = 0) => Math.sin(tau * f * (t + drop * decay * (1 - Math.exp(-t / decay))) + phase);

function key(at: number, pan: number, gain: number) {
  const click = noise(0.067, 1800, 9100),
    release = noise(0.067, 520, 2800);
  add(at, 0.067, pan, (t) => gain * env(t, 0.00014, 0.0035) * (0.24 * click(t) + 0.35 * ping(t, 2380) + 0.61 * ping(t, 1240)));
  add(at + 0.011, 0.067, -pan, (t) => gain * 0.5 * env(t, 0.0004, 0.007) * (0.27 * release(t) + ping(t, 745)));
}

shots.forEach(({ start, name, length, cue }, i) => {
  const at = start / clock,
    gap = length / clock;
  const gain = Math.min(1, 0.6 + 0.063 * i) * (cue.accent ? 1.06 : 1);
  const pan = 0.13 * Math.sin(1.9 * i);
  // A four-note mallet stroke with a longer decay as the edit slows.
  const decay = Math.min(0.055, gap * 0.39);
  const notes = [
    [293.66, 0.62, -0.09],
    [369.99, 1, 0.09],
    [440, 0.72, -0.04],
    [554.37, 0.46, 0.06],
  ] as const;
  notes.forEach(([hz, amp, side], n) => {
    const pitch = hz * (1 + normal() * 0.0018);
    add(at, 0.56, side, (t) => {
      const tone = ping(t, pitch, 0.095, 0.004, n * 0.18) + 0.098 * ping(t, hz * 2.01, 0.16) * Math.exp(-t / 0.016);
      return tone * env(t, 0.0017, decay * (1.1 - 0.07 * n)) * amp * 0.34 * gain;
    });
  });
  const strike = noise(0.06, 1050, 5100);
  add(at, 0.4, 0, (t) => 0.35 * gain * ping(t, start < bassChange ? 138 : 110, 1.65, 0.008) * env(t, 0.0009, 0.033));
  add(at, 0.06, pan, (t) => 0.109 * strike(t) * env(t, 0.00016, 0.004));
  add(at, 0.12, -pan, (t) => 0.17 * ping(t, 940 + 80 * Math.sin(i), 1, 0.001) * env(t, 0.0003, 0.009));

  if (["shortcut", "search", "tabs", "stack", "bits", "draft", "name", "url"].includes(name)) key(at, pan * 2, 0.45);
  if (name === "shortcut") key(at + 0.047, 0.23, 0.22);
  if (["dock", "orbit", "people", "light", "dark"].includes(name)) {
    add(at, 0.32, pan * 2, (t) => 0.24 * ping(t, 598, -0.51, 0.012) * env(t, 0.00065, 0.025));
  }
  if (["raster", "bits", "type"].includes(name)) {
    const buzz = noise(0.25, 1100, 6200);
    add(at, 0.25, 0.22, (t) => 0.071 * buzz(t) * env(t, 0.0001, 0.019) * Math.sign(Math.cos(tau * 91 * t)));
  }
  if (cue.hit) {
    add(at, 0.56, 0, (t) => 0.47 * ping(t, 65.4, 1.54, 0.014) * env(t, 0.0014, 0.07));
    const d = Math.min(0.113, gap * 0.56),
      air = noise(d, 650, 5500);
    const g = cue.hit === "sweep" ? 0.02 : 0.009;
    add(at - d, d, (-1) ** i * 0.44, (t) => g * air(t) * (t / d) ** 3 * Math.min((d - t) / 0.012, 1));
  }
  if (name === "coast" || name === "surf") {
    for (const side of [-0.65, 0.65]) {
      const water = noise(0.56, 520, 5800);
      add(at, 0.56, side, (t) => water(t) * 0.039 * env(t, 0.033, 0.116));
    }
  }
});

const bits = required(shots.find((s) => s.name === "bits")).start;
for (const [beat, side] of [
  [bits + 5, -0.41],
  [bits + 9, 0.41],
] as const) {
  key(beat / clock, side, 0.31);
  add(beat / clock, 0.12, side, (t) => 0.27 * ping(t, 246, 1.1) * env(t, 0.0005, 0.019));
}

// Closing droplet and stereo reflections.
const end = wordmark / clock;
add(
  end,
  0.68,
  0,
  (t) =>
    0.76 * ping(t, 146.83, 1.1, 0.014) * env(t, 0.0013, 0.084) +
    0.54 * ping(t, 987.77, -0.68, 0.012) * env(t, 0.0006, 0.037) +
    0.26 * ping(t, 1479.98, -0.7, 0.014) * env(t, 0.0007, 0.022),
);
for (const [freq, side] of [
  [587.33, -0.4],
  [880, 0.4],
  [1108.73, 0.15],
] as const) {
  add(end + 0.009, 0.68, side, (t) => 0.071 * ping(t, freq, 0) * env(t, 0.012, 0.13));
}
const dry = left.map((v, i) => (v + required(right[i])) / 2);
let bass = 0;
for (let i = 0; i < dry.length; i++) {
  bass += 0.056 * (required(dry[i]) - bass);
  dry[i] = required(dry[i]) - bass;
}
for (const channel of [left, right]) {
  for (let n = 0; n < 96; n++) {
    const delay = 0.008 + (n + rng()) * 0.003;
    const gain = 0.035 * Math.exp(-delay / 0.053) * (rng() < 0.5 ? -1 : 1);
    for (let i = samples(delay), j = 0; i < channel.length; i++, j++) channel[i] = required(channel[i]) + gain * required(dry[j]);
  }
}

const audio = new Float64Array(left.length * 2);
let peak = 0;
for (let i = 0; i < left.length; i++) {
  const fade = Math.min(1, (left.length - 1 - i) / 2999);
  audio[2 * i] = Math.tanh(1.22 * required(left[i])) * fade;
  audio[2 * i + 1] = Math.tanh(1.22 * required(right[i])) * fade;
  peak = Math.max(peak, Math.abs(required(audio[2 * i])), Math.abs(required(audio[2 * i + 1])));
}
// Little-endian stereo PCM.
const wav = Buffer.alloc(44 + audio.length * 2);
wav.write("RIFF");
wav.writeUInt32LE(wav.length - 8, 4);
wav.write("WAVEfmt ", 8);
wav.writeUInt32LE(16, 16);
wav.writeUInt16LE(1, 20);
wav.writeUInt16LE(2, 22);
wav.writeUInt32LE(rate, 24);
wav.writeUInt32LE(rate * 4, 28);
wav.writeUInt16LE(4, 32);
wav.writeUInt16LE(16, 34);
wav.write("data", 36);
wav.writeUInt32LE(wav.length - 44, 40);
audio.forEach((v, i) => wav.writeInt16LE(Math.round(((v * 0.81) / peak) * 32767), 44 + i * 2));
writeFileSync(new URL("../../public/music/center-cut.wav", import.meta.url), wav);
