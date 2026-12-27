import { useLayoutEffect, useRef } from "react";
import { AbsoluteFill, Audio, getRemotionEnvironment, cancelRender, continueRender, delayRender, staticFile, useCurrentFrame } from "remotion";
import { Clip } from "../bay-horizon/footage";
import { aim, W, H } from "../bay-horizon/pen";
import { draw, sourceAt, type Photos, type Take } from "./film";

const url = (file: string) => staticFile("bay-1.9/" + file);
async function loadPhotos() {
  const photos = ["hero", "sun", "earth", "moon", "stars", "diamond", "sidebar"] as const;
  return Object.fromEntries(
    await Promise.all(
      photos.map(async (name) => {
        const res = await fetch(url(name + ".jpg"));
        if (!res.ok) throw Error("Missing Bay capture " + name);
        return [name, await createImageBitmap(await res.blob())];
      }),
    ),
  ) as Photos;
}

// One active decoder per page. Keep a seek in Studio from overtaking an earlier request.
class Reel {
  photos = loadPhotos();
  layer?: HTMLCanvasElement;
  queue = Promise.resolve();
  current?: { name: Take; clip: Clip };
  async paint(canvas: HTMLCanvasElement, frame: number) {
    const t = frame / 60,
      photos = await this.photos,
      source = sourceAt(t);
    let video;
    if (source) {
      const [name, time] = source;
      if (this.current?.name !== name) {
        await this.current?.clip.close();
        this.current = { name, clip: await Clip.open(url(name + ".mp4"), 60) };
      }
      const { clip } = this.current;
      const n = clip.index(time);
      await clip.load(n);
      video = clip.plate(n);
      if (!video) throw Error("Missing frame " + n + " in " + name);
    }
    const ctx = canvas.getContext("2d", { alpha: false })!;
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.imageSmoothingQuality = "high";
    const travel: [number, number][] = [
      [3.47, 3.95],
      [4.03, 4.49],
      [5.25, 5.66],
      [5.98, 6.63],
      [7.47, 7.89],
      [8.08, 8.28],
      [10.1, 10.89],
      [12.31, 12.87],
      [15.22, 16.04],
      [16.77, 17.5],
      [18.49, 18.96],
      [19.43, 20.13],
      [21.35, 22.1],
      [23.25, 24.23],
      [25.59, 26.06],
      [26.76, 27.3],
      [27.58, 27.94],
      [30.78, 31.43],
      [32.41, 32.88],
      [33.68, 33.97],
      [34.9, 35.74],
      [36.52, 37.97],
      [38.03, 38.37],
      [40.13, 40.63],
      [42.55, 43.3],
    ];
    if (!getRemotionEnvironment().isRendering || !travel.some(([a, b]) => t >= a && t < b)) {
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
export function Atlas() {
  const frame = useCurrentFrame();
  const canvas = useRef<HTMLCanvasElement>(null);
  const reel = useRef<Reel | null>(null);
  useLayoutEffect(() => {
    const handle = delayRender("Bay 1.9 frame " + frame);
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
      <Audio src={url("atlas.wav")} />
      <canvas ref={canvas} width={W} height={H} />
    </AbsoluteFill>
  );
}
