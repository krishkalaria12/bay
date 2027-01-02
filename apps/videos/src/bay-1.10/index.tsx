import { useLayoutEffect, useRef } from "react";
import { AbsoluteFill, Audio, getRemotionEnvironment, cancelRender, continueRender, delayRender, staticFile, useCurrentFrame } from "remotion";
import { Clip } from "../bay-horizon/footage";
import { aim, W, H } from "../bay-horizon/pen";
import { draw, sourceAt, PHOTOS, TRAVEL, type Frames, type Photos, type Take } from "./film";

const url = (file: string) => staticFile("bay-1.10/" + file);
async function loadPhotos() {
  return Object.fromEntries(
    await Promise.all(
      PHOTOS.map(async (name) => {
        const res = await fetch(url(name + ".jpg"));
        if (!res.ok) throw Error("Missing Bay capture " + name);
        return [name, await createImageBitmap(await res.blob())];
      }),
    ),
  ) as Photos;
}

// Keeps only the recordings on screen open. The queue stops a seek in Studio from overtaking an earlier request.
class Reel {
  photos = loadPhotos();
  layer?: HTMLCanvasElement;
  queue = Promise.resolve();
  clips = new Map<Take, Clip>();
  async frames(t: number) {
    const source = sourceAt(t),
      frames: Frames = {};
    for (const [name, clip] of this.clips)
      if (!source?.takes.includes(name)) {
        this.clips.delete(name);
        await clip.close();
      }
    for (const name of source?.takes ?? []) {
      let clip = this.clips.get(name);
      if (!clip) this.clips.set(name, (clip = await Clip.open(url(name + ".mp4"), 60)));
      const n = clip.index(source!.time);
      await clip.load(n);
      const frame = clip.plate(n);
      if (!frame) throw Error("Missing frame " + n + " in " + name);
      frames[name] = frame;
    }
    return frames;
  }
  async paint(canvas: HTMLCanvasElement, frame: number) {
    const t = frame / 60,
      photos = await this.photos,
      video = await this.frames(t);
    const ctx = canvas.getContext("2d", { alpha: false })!;
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.imageSmoothingQuality = "high";
    if (!getRemotionEnvironment().isRendering || !TRAVEL.some(([a, b]) => t >= a && t < b)) {
      aim(ctx, t, t);
      draw(photos, video);
      return;
    }
    // A half-frame shutter on the camera move. Keep recorded UI frames discrete.
    const layer = (this.layer ??= Object.assign(document.createElement("canvas"), { width: W, height: H }));
    const pass = layer.getContext("2d", { alpha: false })!;
    pass.imageSmoothingQuality = "high";
    const count = 6;
    for (let i = 0; i < count; i++) {
      aim(pass, t + ((i + 0.5) / count - 0.5) / 120, t);
      draw(photos, video);
      ctx.globalAlpha = 1 / (i + 1);
      ctx.drawImage(layer, 0, 0);
    }
    ctx.globalAlpha = 1;
  }
}
export function Bay110() {
  const frame = useCurrentFrame();
  const canvas = useRef<HTMLCanvasElement>(null);
  const reel = useRef<Reel | null>(null);
  useLayoutEffect(() => {
    const handle = delayRender("Bay 1.10 frame " + frame);
    const player = (reel.current ??= new Reel());
    let live = true;
    player.queue = player.queue
      .then(async () => {
        if (live) await player.paint(canvas.current!, frame);
      })
      .then(() => continueRender(handle))
      .catch(cancelRender);
    return () => {
      live = false;
    };
  }, [frame]);
  return (
    <AbsoluteFill style={{ background: "#100f10" }}>
      <Audio src={url("score.wav")} />
      <canvas ref={canvas} width={W} height={H} />
    </AbsoluteFill>
  );
}
