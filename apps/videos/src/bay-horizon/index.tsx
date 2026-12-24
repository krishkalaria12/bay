import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { AbsoluteFill, Audio, cancelRender, continueRender, delayRender, getRemotionEnvironment, staticFile, useCurrentFrame, useVideoConfig } from "remotion";
import { draw, type Artwork } from "./film";
import { loadMissing, openTakes } from "./footage";
import { START } from "./opening";
import { H, W, aim } from "./pen";
import { expose } from "./shutter";

/** Center Cut's dock, left to right, without Bay in the middle. */
const DOCK = [1, 3, 4, 7, 8, 2, 5, 0];

async function load(fps: number): Promise<Artwork> {
  const url = (name: string) => staticFile(`bay-horizon/${name}`);
  const get = async (src: string) => {
    const response = await fetch(src);
    if (!response.ok) throw new Error(`Cannot load ${src}: ${response.status}`);
    return response;
  };
  const [icon, apps] = await Promise.all([
    get(staticFile("center-cut/bay.svg")).then((r) => r.text()),
    Promise.all(DOCK.map(async (id) => createImageBitmap(await (await get(staticFile(`center-cut/app${id}.png`))).blob()))),
    openTakes((take) => url(`${take}.mp4`), fps),
  ]);
  const outline = icon.match(/<path d="(M[^"]+Z)"/)?.[1];
  if (!outline) throw new Error("The Bay SVG has no outline");
  return { tile: new Path2D(outline), apps };
}

/** `sharp` leaves motion blur out of a render, for a quick look. */
export function BayHorizon({ sharp = false }: { sharp?: boolean }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  const [art, setArt] = useState<Artwork>();
  const [handle] = useState(() => delayRender("Load the film's takes and artwork"));
  useEffect(() => {
    load(fps).then(setArt).catch(cancelRender);
  }, [fps]);

  useLayoutEffect(() => {
    if (!art) return;
    const drawn = delayRender(`Draw frame ${frame}`);
    let live = true;
    const context = canvas.current!.getContext("2d", { alpha: false })!;
    const t = START + frame / fps;
    const paint = async () => {
      // A pass notes the footage it has no frame for; decode that and start over.
      do {
        if (!live) return;
        expose(context, t, getRemotionEnvironment().isRendering && !sharp, (target, pass) => {
          aim(target, pass, t);
          draw(art);
        });
      } while (await loadMissing());
    };
    paint()
      .then(() => continueRender(drawn))
      .catch(cancelRender);
    continueRender(handle);
    return () => {
      live = false;
      continueRender(drawn);
    };
  }, [art, frame, fps, handle, sharp]);

  return (
    <AbsoluteFill>
      <Audio src={staticFile("music/bay-horizon.wav")} trimBefore={START * fps} />
      <canvas ref={canvas} width={W} height={H} />
    </AbsoluteFill>
  );
}
