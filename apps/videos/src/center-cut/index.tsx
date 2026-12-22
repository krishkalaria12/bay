import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { AbsoluteFill, Audio, Series, cancelRender, continueRender, delayRender, staticFile, useCurrentFrame, useVideoConfig } from "remotion";
import { clock, shots, type Shot } from "./timeline";
import { draw, type Artwork } from "./scenes";

async function image(src: string) {
  const img = new Image();
  img.src = src;
  await img.decode();
  return img;
}

async function loadArtwork(): Promise<Artwork> {
  const url = (name: string) => staticFile("center-cut/" + name);
  const response = await fetch(url("bay.svg"));
  if (!response.ok) throw new Error("Cannot load Bay SVG: " + response.status);
  const svg = await response.text();
  const symbol = svg.replace(/<rect [^>]+\/>|<path id="edge" [^>]+\/>/g, "");
  const variants = {
    tile: svg,
    sun: symbol,
    cream: symbol.replaceAll("url(#sun)", "#fff9ef"),
    ink: symbol.replaceAll("url(#sun)", "#100f10"),
  };
  const marks = await Promise.all(
    Object.entries(variants).map(async ([name, source]) => [name, await image("data:image/svg+xml;charset=utf-8," + encodeURIComponent(source))] as const),
  );
  const icons = async (group: string, ids: number[]) =>
    Object.fromEntries(await Promise.all(ids.map(async (id) => [id, await image(url(group + id + ".png"))] as const)));
  const [apps, people] = await Promise.all([icons("app", [0, 1, 2, 3, 4, 5, 6, 7, 8, 10]), icons("person", [0, 1, 2, 3, 4, 9, 10, 12, 13, 14])]);
  return { apps, people, marks: Object.fromEntries(marks) };
}

function Scene({ shot, art }: { shot: Shot; art: Artwork }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  useLayoutEffect(() => {
    const c = canvas.current!.getContext("2d", { alpha: false })!;
    draw(c, art, shot, (frame * clock) / fps);
  }, [art, shot, frame, fps]);
  return <canvas ref={canvas} width={1920} height={1080} />;
}

export function CenterCut() {
  const { fps } = useVideoConfig();
  const [art, setArt] = useState<Artwork>();
  const [handle] = useState(() => delayRender("Load Bay artwork"));
  useEffect(() => {
    let active = true;
    loadArtwork()
      .then((a) => {
        if (active) setArt(a);
      })
      .catch(cancelRender);
    return () => {
      active = false;
    };
  }, []);
  useLayoutEffect(() => {
    if (art) continueRender(handle);
  }, [art, handle]);

  return (
    <AbsoluteFill>
      <Audio src={staticFile("music/center-cut.wav")} />
      {art && (
        <Series>
          {shots.map((shot) => (
            <Series.Sequence key={shot.start} name={shot.name} durationInFrames={(shot.length * fps) / clock}>
              <Scene shot={shot} art={art} />
            </Series.Sequence>
          ))}
        </Series>
      )}
    </AbsoluteFill>
  );
}
