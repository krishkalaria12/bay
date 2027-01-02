import { Composition } from "remotion";
import { Bay110 } from "./bay-1.10";
import { Atlas } from "./bay-1.9";
import { CenterCut } from "./center-cut";
import { clock, duration } from "./center-cut/timeline";
import { Bay154, bay154Frames } from "./bay-1.5.4/index.tsx";
import { Bay16, bay16Frames } from "./bay-1.6/index.tsx";
import { BayHorizon } from "./bay-horizon";
import { END } from "./bay-horizon/film";
import { START } from "./bay-horizon/opening";

// All edits run at 60 fps. Release recordings use 1440p and Center Cut uses 1080p.
const FPS = 60;

export function Root() {
  return (
    <>
      <Composition id="bay-1-10" component={Bay110} durationInFrames={42 * FPS} fps={FPS} width={2560} height={1440} />
      <Composition id="bay-1-9" component={Atlas} durationInFrames={48 * FPS} fps={FPS} width={2560} height={1440} />
      <Composition id="bay-center-cut" component={CenterCut} durationInFrames={(duration * FPS) / clock} fps={FPS} width={1920} height={1080} />
      <Composition id="bay-1-5-4" component={Bay154} durationInFrames={bay154Frames(FPS)} fps={FPS} width={2560} height={1440} />
      <Composition id="bay-1-6" component={Bay16} durationInFrames={bay16Frames(FPS)} fps={FPS} width={2560} height={1440} />
      <Composition id="bay-horizon" component={BayHorizon} durationInFrames={(END - START) * FPS} fps={FPS} width={2560} height={1440} />
    </>
  );
}
