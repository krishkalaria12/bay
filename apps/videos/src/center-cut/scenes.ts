import { required } from "../required";
import { clamp, dusk, plate } from "./plates";
import { randomStream, wordmark, type Shot } from "./timeline";

const ink = "#100f10",
  paper = "#fff9ef",
  orange = "#f65225",
  white = "#ffffff";
const { sin, cos, abs, exp, PI } = Math;

export type Artwork = {
  apps: Record<number, HTMLImageElement>;
  people: Record<number, HTMLImageElement>;
  marks: Record<string, HTMLImageElement>;
};

// Every position is relative to the center of the visible sunset.
export function draw(c: CanvasRenderingContext2D, art: Artwork, shot: Shot, local: number) {
  c.setTransform(1, 0, 0, 1, 960, 540);
  c.lineCap = "round";
  const { name, start, length } = shot;
  const p = local / length;
  function fill(col: string) {
    c.fillStyle = col;
    c.fillRect(-960, -540, 1920, 1080);
  }
  function rect(x: number, y: number, w: number, h: number, r: number) {
    c.beginPath();
    c.roundRect(x - w / 2, y - h / 2, w, h, r);
  }
  function box(x: number, y: number, w: number, h: number, r: number, col: string, alpha = 1, stroke = 0, blur = 0) {
    c.save();
    rect(x, y, w, h, r);
    c.globalAlpha = alpha;
    if (blur) c.filter = "blur(" + blur + "px)";
    if (stroke) {
      c.strokeStyle = col;
      c.lineWidth = stroke;
      c.stroke();
    } else {
      c.fillStyle = col;
      c.fill();
    }
    c.restore();
  }
  function dot(x: number, y: number, r: number, col: string, a = 1) {
    box(x, y, r * 2, r * 2, r, col, a);
  }
  function line(x: number, y: number, x2: number, y2: number, w: number, col: string, a = 1) {
    c.save();
    c.beginPath();
    c.moveTo(x, y);
    c.lineTo(x2, y2);
    c.lineWidth = w;
    c.strokeStyle = col;
    c.globalAlpha = a;
    c.stroke();
    c.restore();
  }
  function label(
    s: string,
    x: number,
    y: number,
    size: number,
    col: string,
    weight = 500,
    align: CanvasTextAlign = "center",
    alpha = 1,
    font = "Helvetica Neue",
    spacing = -0.037,
  ) {
    c.save();
    c.font = weight + " " + size + 'px "' + font + '", Arial, sans-serif';
    c.letterSpacing = spacing * size + "px";
    c.textAlign = align;
    c.fillStyle = col;
    c.globalAlpha = clamp(alpha);
    const bounds = c.measureText(s);
    c.fillText(s, x, y + (bounds.actualBoundingBoxAscent - bounds.actualBoundingBoxDescent) / 2);
    c.restore();
  }
  function icon(id: number, x: number, y: number, size: number) {
    c.drawImage(required(art.apps[id]), x - size / 2, y - size / 2, size, size);
  }
  function person(id: number, x: number, y: number, size: number) {
    dot(x, y, size / 2, required(["#ff9766", "#9ab6fe", "#e4b6ff", "#ffdc81", "#a7d2ab", "#ffc2cc"][id % 6]));
    c.save();
    rect(x, y, size, size, size / 2);
    c.clip();
    c.drawImage(required(art.people[id]), x - size / 2, y - size / 2, size, size);
    c.restore();
  }

  function ring(people: boolean) {
    const ids = people ? [0, 1, 3, 13, 4, 12, 9, 10, 2, 14] : [1, 7, 4, 8, 3, 0, 5, 10, 2, 6];
    ids.forEach((id, i) => {
      const angle = (2 * PI * i) / 10 - 0.26 + 0.3 * (1 - (1 - p) ** 2) + (people ? 0.3 : 0);
      const r = 365 + 34 * (1 - p) ** 3;
      const x = r * 1.59 * cos(angle),
        y = r * sin(angle);
      if (people) person(id, x, y, 162);
      else icon(id, x, y, 215);
    });
  }
  function dock() {
    box(0, 18, 1648, 278, 66, ink, 0.38, 0, 32);
    box(0, 0, 1650, 274, 66, "#21191e", 0.83);
    box(0, 0, 1650, 274, 66, paper, 0.36, 2);
    [1, 3, 4, 7, 8, 2, 5, 0].forEach((id, i) => {
      const j = i < 4 ? i - 4 : i - 3;
      const z = exp(-abs(j) * 0.72) * (1 - p) ** 3;
      icon(id, j * 172 + Math.sign(j) * (32 - 12 * z), 1 + z * 38, 191 + z * 13);
    });
    box(0, -9, 233, 238, 48, white, 0.13);
    dot(0, 119, 5, white);
  }
  function keys() {
    box(-225, 13, 694, 252, 52, ink, 0.35, 0, 22);
    box(-225, 0, 694, 252, 52, "#151419");
    box(-225, -1, 691, 249, 51, white, 0.22, 2);
    ["⌘", "T"].forEach((s, j) => {
      const x = j ? -227 : -448;
      const down = sin(PI * clamp((p - j * 0.26) * 1.55)) ** 2;
      box(x, 3, 197, 196, 29, "#080809");
      box(x, -8 + down * 10, 193, 184, 28, down < 0.45 ? "#37363b" : "#232227");
      box(x, -8 + down * 10, 192, 183, 28, white, 0.22, 2);
      label(s, x, -9 + down * 10, j ? 97 : 134, white, 500, "center", 1, j ? "Helvetica Neue" : "Apple Symbols");
    });
    box(0, 0, 198, 198, 31, orange);
  }
  function rows() {
    const tabs = [
      ["Inbox", "Mail", 3],
      ["Discover Weekly", "Spotify", 7],
      ["Bay", "baybrowser.in", 0],
      ["Weekend plans", "Notes", 2],
      ["Lisbon", "Maps", 5],
    ] as const;
    tabs.forEach(([title, desc, k], j) => {
      const y = (j - 2) * 209;
      if (j === 2) box(335, 0, 881, 190, 38, "#302d2d");
      else icon(k, 0, y, 169);
      label(title, 126, y - 29, 55, paper, 500, "left");
      label(desc, 126, y + 39, 41, "#aaa5a3", 400, "left");
    });
  }
  function stack() {
    const items = ["History", "Bookmarks", "Folders", "Spaces", "", "Peek", "Split View", "Downloads", "Settings"];
    items.forEach((s, i) => {
      if (s) label(s, -63, (i - 4) * 129 + (1 - p) ** 3 * 28, 79, paper, 500, "left", Math.max(0.13, 1.25 - abs(i - 4) * 0.26));
    });
  }
  function phone(dark: boolean) {
    const bg = dark ? "#181719" : "#fffcf6",
      fg = dark ? white : ink;
    const x = 345;
    box(x, 575, 1000, 2030, 159, ink, 0.36, 0, 24);
    box(x, 560, 1000, 2024, 158, "#b7b4b4");
    box(x, 560, 991, 2016, 154, "#080809");
    c.save();
    rect(x, 572, 948, 1990, 135);
    c.clip();
    box(x, 572, 948, 1990, 135, bg);
    plate(c, dark ? "raster" : "coast", p * (dark ? 0.12 : 0.2), true);
    box(x, -358, 264, 76, 42, "#060608");
    dot(x + 92, -358, 16, "#12131b");
    dot(x + 94, -359, 8, "#222841");
    label("9:41", 36, -359, 36, white, 700);
    for (let k = 0; k < 4; k++) box(614 + k * 11, -352 - k * 3, 8, 10 + k * 6, 3, white);
    box(711, -357, 60, 27, 7, white, 0.8, 3);
    box(707, -357, 45, 17, 4, white);
    box(747, -357, 4, 9, 2, white);
    for (const a of [-52, 742]) dot(a, -225, 43, ink, 0.68);
    line(-70, -225, -35, -225, 5, white);
    for (const dy of [-16, 16]) line(-70, -225, -54, -225 + dy, 5, white);
    for (const a of [-14, 0, 14]) dot(742 + a, -225, 4, white);
    dot(0, 0, 109, bg);
    dot(0, 0, 98, dark ? ink : paper);
    box(650, 94, 232, 93, 48, fg);
    label(dark ? "Join" : "Follow", 650, 94, 44, bg, 700);
    label("Bay", -75, 187, 76, fg, 700, "left");
    label(dark ? "Community" : "baybrowser.in", -75, 258, 42, fg, 400, "left", 0.63);
    label(dark ? "Tips, ideas and updates." : "A browser for Mac.", -75, 360, 53, fg, 400, "left");
    (dark ? [1, 12, 2, 3, 10, 0] : [9, 3, 1, 4]).forEach((a, k) => {
      dot(-35 + k * 59, 468, 46, bg);
      person(a, -35 + k * 59, 468, 82);
    });
    c.restore();
  }
  function glitch() {
    const rng = randomStream(210);
    const words = ["BAYBROWSER.IN", "FOLDERS  PEEK", "SPACES   TABS", "SPLIT VIEW   ", "BAYBROWSER.IN"];
    words.forEach((text, j) => {
      let x = -1070;
      for (const ch of text + "    ") {
        const w = 81 + 146 * rng(),
          d = clamp((p + 0.22 - 0.95 * rng()) * 3);
        const y = (j - 2) * 221,
          xx = x + w / 2 + (-1) ** j * p * 189;
        const col = j === 2 || rng() < 0.17 ? orange : paper;
        if (d < 1 && (j !== 2 || abs(xx) > w / 2 + 96)) {
          box(xx, y, w - 4, 217, 0, col, (1 - d) ** 0.8);
          if (ch !== " ") label(ch, xx, y, Math.min(w * 1.1, 190), ink);
        }
        x += w;
      }
    });
  }

  const light = ["draft", "search", "Spaces", "light"].includes(name);
  const coral = ["type", "Peek", "stack", "url", "dark", "people"].includes(name);
  let mark = light ? "sun" : "cream";
  fill(light ? paper : coral ? orange : ink);
  // The first burst uses softer changes in luminance.
  if (shot.cue.opening && (name === "dusk" || name === "shortcut")) {
    dusk(c, p * 0.25);
    box(0, 0, 1920, 1080, 0, name === "dusk" ? paper : "#21112f", name === "dusk" ? 0.88 : 0.76);
    if (name === "dusk") mark = "sun";
  } else if (shot.cue.opening && name === "dock") fill("#ffe3c4");
  else if (shot.cue.opening && name === "type") fill("#642522");
  else if (name === "dusk" || name === "dock" || name === "shortcut") dusk(c, p * 0.29);
  else if (name === "raster" || name === "signature") plate(c, name, p * 0.29);

  switch (name) {
    case "draft":
      for (const s of [-1, 1]) {
        line(s * 113, -338, s * 113, 338, 2, ink, 0.12);
        line(-560, s * 113, 560, s * 113, 2, ink, 0.12);
      }
      box(0, 0, 226, 226, 58, ink, 0.16, 2);
      label("Bay", -174, 0, 79, ink, 700, "right");
      ["Browser", "Spaces", "Tabs"].forEach((title, j) => label(title, 171, j * 49 - 48, 38, ink, 500, "left", 1 - 0.33 * j));
      mark = "tile";
      break;
    case "search":
      box(364, 7, 999, 216, 109, ink, 0.12, 0, 18);
      box(364, 0, 999, 216, 109, white);
      box(364, 0, 999, 216, 109, ink, 0.17, 2);
      label("Search or type a URL", 117, 0, 54, ink, 400, "left", 0.56);
      dot(751, 0, 78, orange);
      line(720, 0, 782, 0, 6, paper);
      for (const j of [-1, 1]) line(782, 0, 756, j * 26, 6, paper);
      break;
    case "name":
    case "signature":
      label("Bay", 104, 0, name === "name" ? 103 : 95, paper, 600, "left");
      mark = "sun";
      if (name === "signature") label("A browser for Mac.", -65, 147, 61, paper, 400, "left", 0.76);
      break;
    case "dock":
      dock();
      mark = "tile";
      break;
    case "shortcut":
      keys();
      break;
    case "globe":
      c.strokeStyle = "rgba(255,149,103,.5)";
      c.lineWidth = 2.4;
      for (let j = -24; j <= 24; j++) {
        c.beginPath();
        c.moveTo(-1200, j * 14);
        c.quadraticCurveTo(0, j * (44 + p * 6), 1200, j * 14);
        c.stroke();
      }
      break;
    case "Peek":
    case "Split":
    case "Spaces":
      label(name, 103, 0, 92, light ? ink : paper, 500, "left");
      break;
    case "coast":
    case "surf":
      plate(c, name, p * 0.38);
      mark = "ink";
      break;
    case "stack":
      stack();
      break;
    case "people":
    case "orbit":
      ring(name === "people");
      if (name === "orbit") mark = "sun";
      break;
    case "tabs":
      rows();
      mark = "sun";
      break;
    case "url":
      label("baybrowser.in", 108, 0, 83, paper, 500, "left");
      break;
    case "dark":
    case "light":
      phone(name === "dark");
      break;
    case "type":
      for (const j of [-1, 1]) label("BAYBROWSER.IN  ".repeat(4), j * (120 - 320 * p), j * 483, 277, "#360f0c", 900, "center", 1, "Arial Black", -0.043);
      break;
    case "bits":
      glitch();
      break;
    case "end": {
      mark = "sun";
      const q = clamp((start + local - wordmark) / 4);
      if (q > 0) label("Bay", 0, 140 + 18 * (1 - q) ** 3, 104, paper, 600, "center", 1 - (1 - q) ** 3);
      break;
    }
  }

  // The SVG paths occupy [206,818] x [320,858] inside the app tile.
  const s = 128 / 612;
  c.drawImage(required(art.marks[mark]), -512 * s, -589 * s, 1024 * s, 1024 * s);
}
