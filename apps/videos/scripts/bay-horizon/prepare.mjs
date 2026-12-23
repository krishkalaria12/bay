// Turns the raw takes into the clips the film plays: constant 60 fps, sRGB, trimmed to what it uses.
//   node scripts/bay-horizon/prepare.mjs [take… | sunset]
import { execFile } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { promisify } from "node:util";
import { takes } from "./live.mjs";

const videos = resolve(import.meta.dirname, "../..");

/** Seconds of each take to keep: from, for. */
const CUTS = {
  tour: [0, 28.2],
  consent: [0, 3.7],
  agent: [16, 22],
};
/** The takes whose pointer the film draws, and where it waits before the log begins. */
const POINTERS = { tour: { x: 760, y: 470 }, consent: undefined };

// The recorder writes the display's P3 values without a tag. Measured against the opening's photos,
// the standard P3 to sRGB matrix brings every patch back to within one level.
const P3_TO_SRGB = [
  [1.2249, -0.2247, 0],
  [-0.042, 1.0419, 0],
  [-0.0197, -0.0786, 1.0979],
];
const decode = (x) => (x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4);
const encode = (x) => (x <= 0.0031308 ? x * 12.92 : 1.055 * x ** (1 / 2.4) - 0.055);

function lut(size = 33) {
  const rows = [`LUT_3D_SIZE ${size}`];
  for (let i = 0; i < size ** 3; i++) {
    const p3 = [i % size, Math.floor(i / size) % size, Math.floor(i / size ** 2)].map((v) => decode(v / (size - 1)));
    const srgb = P3_TO_SRGB.map((row) => row.reduce((sum, k, j) => sum + k * p3[j], 0));
    rows.push(srgb.map((v) => encode(Math.min(1, Math.max(0, v))).toFixed(6)).join(" "));
  }
  return rows.join("\n") + "\n";
}

const names = process.argv.length > 2 ? process.argv.slice(2) : [...Object.keys(CUTS), "sunset"];
const work = mkdtempSync(join(tmpdir(), "bay-horizon-"));
const cube = join(work, "srgb.cube");
writeFileSync(cube, lut());

const filters = [
  "fps=60",
  "scale=in_color_matrix=bt709:out_range=pc",
  "format=gbrp",
  `lut3d='${cube}':interp=tetrahedral`,
  "scale=out_color_matrix=bt709:out_range=tv",
  "format=yuv420p",
].join(",");
const tags = "h264_metadata=colour_primaries=1:transfer_characteristics=1:matrix_coefficients=1:video_full_range_flag=0";

/** Stock footage at 30 fps, brought to 60. */
async function sunset() {
  const source = join(takes, "../photos/sunset.mp4");
  const between = "minterpolate=fps=60:mi_mode=mci:mc_mode=aobmc:me_mode=bidir:vsbmc=1,format=yuv420p";
  const args = ["-v", "error", "-y", "-ss", 2.8, "-t", 9.2, "-i", source, "-an", "-vf", between, "-c:v", "libx264", "-crf", 16, "-g", 30, "-bf", 0];
  await promisify(execFile)("ffmpeg", [...args, "-bsf:v", tags, "-movflags", "+faststart", join(videos, "public/bay-horizon/sunset.mp4")].map(String));
  console.log("sunset");
}

async function clip(name) {
  if (name === "sunset") {
    await sunset();
    return;
  }
  const [from, length] = CUTS[name];
  // Seeking the output, not the input: takes only hold frames that changed.
  const args = ["-v", "error", "-y", "-i", join(takes, `${name}.mov`), "-ss", from, "-t", length, "-an", "-vf", filters];
  const codec = ["-c:v", "libx264", "-crf", 18, "-g", 30, "-bf", 0, "-threads", 4, "-bsf:v", tags, "-movflags", "+faststart"];
  await promisify(execFile)("ffmpeg", [...args, ...codec, join(videos, "public/bay-horizon", `${name}.mp4`)].map(String));
  if (name in POINTERS) {
    const { track } = JSON.parse(readFileSync(join(takes, `${name}.json`), "utf8"));
    const waits = POINTERS[name] ? [{ t: 0, ...POINTERS[name], down: false }] : [];
    const round = (v) => Math.round(v * 100) / 100;
    const points = [...waits, ...track].map((p) => ({ ...p, x: round(p.x), y: round(p.y) }));
    writeFileSync(join(videos, "src/bay-horizon/takes", `${name}.json`), JSON.stringify({ track: points }, null, 2) + "\n");
  }
  console.log(name);
}

const queue = [...names];
await Promise.all(
  [1, 2].map(async () => {
    while (queue.length) await clip(queue.shift());
  }),
);
rmSync(work, { recursive: true });
