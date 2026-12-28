// The scene in the tray journey, for a page to drive. The page loads this file with a dynamic
// import once it has painted:
//
//   const { openScene } = await import("../scene/scene");
//   const opened = await openScene(canvas, { songs });
//   if (opened.ok) opened.scene.start();   // else the still stays
//
// It draws only what changed, only while the canvas is in view and only between start() and
// stop(): nothing runs while the page rests. This is the whole module's one entry, and the
// budget (scripts/budget.mjs) knows its chunk by this file's name.
import { loadAssets, widest } from "./assets";
import { beyond, camera, clamp, ease, framed, mix, type Beyond, type Framing, type Vec3 } from "./camera";
import { createPace } from "./pace";
import { heights } from "./path";
import { SLOTS, createRenderer, type Palette, type Renderer } from "./renderer";

export { camera, stops } from "./camera";
export { heights } from "./path";
export { sceneSongs } from "./songs";

/** A song as the scene shows it. Colours are sRGB, 0 to 1. */
export type SceneSong = {
  /** The cover's address on the site. */
  cover: string;
  /** The colour it lights the icon with, and that light's highlight. */
  dye: Vec3;
  glaze: Vec3;
  /** Its ground (Now playing's, src/sets/free/fields.css), by theme. */
  ground: { dark: Vec3; light: Vec3 };
};

export type SceneOptions = {
  /** Up to six, all loaded with the scene, so a change of song never waits. */
  songs: SceneSong[];
  song?: number;
  progress?: number;
  light?: number;
  /**
   * Runs at the start of each of the scene's frames, before it draws: whatever the page sets
   * here is in this frame, so its words and the picture move together. Return true to be called
   * again on the next one.
   */
  onFrame?: (now: number) => boolean | void;
  /** The GPU dropped the scene: show the still. It comes back by itself, and says so. */
  onLost?: () => void;
  onRestored?: () => void;
  /** Even its smallest frames are more than this machine can draw (pace.ts): show the stills. */
  onSlow?: () => void;
};

export type Scene = {
  /** Whether this machine draws it at its full size. */
  readonly quick: boolean;
  /** Where the journey is, 0 to 1. The page does its own smoothing. */
  setProgress(t: number): void;
  /** The theme: 0 dark, 1 light, and between while the page's own `--light` crosses. */
  setLight(light: number): void;
  /** Crosses to another of the songs, its cover and its colours, or cuts to it. */
  setSong(index: number, cut?: boolean): void;
  /** The nine levels, 0 to 1. */
  setLevels(levels: ArrayLike<number>): void;
  /** The frame's size in CSS px. Without one, the canvas's own. */
  resize(width?: number, height?: number): void;
  /** The canvas's size again, framed for a phone (camera.ts) or as everywhere else. */
  frame(framing?: Framing | Beyond): void;
  /** Asks for a frame (and so for `onFrame`), for a page whose own values changed. */
  wake(): void;
  start(): void;
  stop(): void;
  /** Draws now, whatever the clock says. */
  draw(): void;
  /** Lets go of the GPU and every listener. The canvas can open a scene again. */
  dispose(): void;
};

export type Opened = { ok: true; scene: Scene } | { ok: false; reason: "unsupported" | "failed"; error?: unknown };

/** A change of song takes this long, in seconds. */
const FADE_S = 0.86;
/** The levels show in the picture between these two moments, and move it 60 times a second at
 *  most (a millisecond short of it, so a frame on the beat isn't missed). */
const LEVELS = [0.49, 0.968];
const BEAT_MS = 1000 / 60 - 1;

/** At the top nothing moves until the visitor does. On a software renderer leave the
 *  matching still there until then. Input also releases a check that never answers. */
export async function waitForDevice(used: AbortSignal, scrolling: () => unknown) {
  if (!window.Worker || !window.OffscreenCanvas || (used.aborted && !scrolling())) return;
  let worker: Worker;
  try {
    worker = new Worker(new URL("./device.ts", import.meta.url), { type: "module" });
  } catch {
    return;
  }
  await new Promise<void>((done) => {
    let frame = 0;
    const start = () => {
      worker.terminate();
      used.removeEventListener("abort", input);
      cancelAnimationFrame(frame);
      done();
    };
    // Give the press its frame. Starting textures in the middle of the first glide on
    // software holds up the page. Only a hardware answer should cut that wait short.
    const rest = () => {
      if (scrolling()) frame = requestAnimationFrame(rest);
      else setTimeout(start);
    };
    const input = () => { frame = requestAnimationFrame(rest); };
    worker.onmessage = ({ data }) => data ? worker.terminate() : start();
    worker.onerror = start;
    if (used.aborted) input();
    else used.addEventListener("abort", input, { once: true });
  });
}

/** Opens the scene in `canvas`: loads it, and has it ready to draw. Never throws. */
export async function openScene(canvas: HTMLCanvasElement, options: SceneOptions): Promise<Opened> {
  const gl = canvas.getContext("webgl2", { alpha: false, antialias: false });
  if (!gl || gl.getParameter(gl.MAX_TEXTURE_SIZE) < widest) return { ok: false, reason: "unsupported" };
  const songs = options.songs.slice(0, SLOTS);
  const covers = songs.map((s) => s.cover);
  try {
    const renderer = await createRenderer(gl, loadAssets(covers));
    // (Dropped before anything here listens for it: nothing would ever be drawn.)
    if (gl.isContextLost()) {
      renderer.dispose();
      throw new Error("context lost");
    }
    return { ok: true, scene: drive(canvas, gl, renderer, songs, options, () => createRenderer(gl, loadAssets(covers))) };
  } catch (error) {
    return { ok: false, reason: "failed", error };
  }
}

function drive(
  canvas: HTMLCanvasElement,
  gl: WebGL2RenderingContext,
  first: Renderer,
  songs: SceneSong[],
  { onFrame, onLost, onRestored, onSlow, ...options }: SceneOptions,
  rebuild: () => Promise<Renderer>,
): Scene {
  let renderer: Renderer | null = first;
  let progress = clamp(options.progress ?? 0);
  let light = clamp(options.light ?? 0);
  let song = options.song ?? 0;
  let levels = heights.map((v) => 0.11 + 0.74 * v);
  let width = canvas.clientWidth;
  let height = canvas.clientHeight;
  let framing: Framing | Beyond | undefined;

  // The share of each cover, which a change of song moves from what shows to the new one.
  const only = (index: number) => Array.from({ length: SLOTS }, (_, i) => Number(i === index));
  let from = only(song);
  let weights = from;
  let fade = 1;

  let running = false;
  let inView = true;
  let disposed = false;
  /** Something in the picture changed; only the levels did. */
  let changed = true;
  let beating = false;
  let frame = 0;
  let last = 0;
  let drawn = -Infinity;
  const pace = createPace();
  /** The next look for finished frames where no tick is there to do it, or too seldom to tell how
   *  long a small one takes. */
  let peek = 0;
  /** The picture as it stays, on a machine that draws the moving ones smaller. */
  let sharper = 0;

  const blend = (pick: (s: SceneSong) => Vec3) =>
    [0, 1, 2].map((c) => songs.reduce((sum, s, i) => sum + weights[i] * pick(s)[c], 0)) as Vec3;

  function paint(now: number, whole = false) {
    if (!renderer || width <= 0 || height <= 0) return;
    const a = ease(0, 1, fade);
    weights = only(song).map((v, i) => mix(from[i], v, a));
    const palette: Palette = {
      weights,
      tone: blend((s) => s.ground.dark.map((v, c) => mix(v, s.ground.light[c], light)) as Vec3),
      dye: blend((s) => s.dye),
      glaze: blend((s) => s.glaze),
    };
    const pose = !framing ? camera(progress, width, height) : "stage" in framing ? beyond(progress, width, height, framing) : framed(progress, width, height, framing);
    renderer.draw({ pose, width, height, size: whole ? 1 : pace.size, light, levels, palette });
    pace.asked(performance.now(), renderer.fence(), !whole);
    if (pace.size < 1) watch();
    changed = beating = false;
    drawn = now;
  }

  function look() {
    peek = 0;
    pace.look(performance.now());
    watch();
  }
  function watch() {
    if (pace.busy && !document.hidden) peek ||= window.setTimeout(look, 2);
  }
  const awake = () => running && inView && renderer !== null && width > 0 && height > 0;
  function wake() {
    clearTimeout(sharper);
    if (frame || !awake()) return;
    last = performance.now();
    frame = requestAnimationFrame(tick);
  }
  function tick(now: number) {
    // `frame` stays set while the page's part runs, so its changes join this frame and ask for
    // no other. It differs afterwards only if the page stopped the scene.
    const asked = frame;
    const more = onFrame?.(now) === true;
    if (frame !== asked) return;
    frame = 0;
    if (fade < 1) {
      fade = Math.min(1, fade + Math.max(0, Math.min(0.075, (now - last) / 1000)) / FADE_S);
      changed = true;
    }
    last = now;
    pace.look(performance.now());
    const due = changed || (beating && now - drawn >= BEAT_MS);
    // Late, it draws nothing now and what is true by then on the next one.
    const ready = !due || pace.free(performance.now());
    if (due && ready) paint(now);
    if (pace.tick(now, ready)) onSlow?.();
    if (more || fade < 1 || beating || !ready) frame = requestAnimationFrame(tick);
    else {
      sleep();
      // (Not between two turns of a wheel.)
      if (pace.sharpen) sharper = window.setTimeout(() => paint(performance.now(), true), 300);
    }
  }
  function sleep() {
    clearTimeout(sharper);
    cancelAnimationFrame(frame);
    frame = 0;
    pace.rest();
    watch();
  }
  function change() {
    changed = true;
    wake();
  }

  const sight = new IntersectionObserver((entries) => {
    inView = entries[entries.length - 1].isIntersecting;
    if (inView) wake();
    else sleep();
  });
  sight.observe(canvas);
  /** A hidden tab has no timer running, and what its frames would seem to take there says nothing. */
  function hide() {
    if (!document.hidden) return wake();
    clearTimeout(peek);
    peek = 0;
    pace.forget();
    sleep();
  }
  document.addEventListener("visibilitychange", hide);

  function lost(event: Event) {
    // Without this the browser never gives the context back.
    event.preventDefault();
    renderer = null;
    pace.forget();
    sleep();
    onLost?.();
  }
  async function restored() {
    const made = await rebuild().catch(() => null);
    // Lost again meanwhile, or no longer wanted: the next restoring builds another.
    if (!made || disposed || renderer || gl.isContextLost()) return made?.dispose();
    renderer = made;
    paint(performance.now());
    wake();
    onRestored?.();
  }
  canvas.addEventListener("webglcontextlost", lost);
  canvas.addEventListener("webglcontextrestored", restored);

  return {
    get quick() {
      return pace.quick(performance.now());
    },
    setProgress(t) {
      const next = clamp(t);
      if (next === progress) return;
      progress = next;
      change();
    },
    setLight(value) {
      const next = clamp(value);
      if (next === light) return;
      light = next;
      change();
    },
    setSong(index, cut = false) {
      if (!songs[index] || (index === song && !cut)) return;
      from = weights;
      song = index;
      fade = cut ? 1 : 0;
      change();
    },
    setLevels(next) {
      if (levels.every((v, i) => v === next[i])) return;
      levels = Array.from({ length: levels.length }, (_, i) => clamp(next[i] ?? 0));
      if (progress <= LEVELS[0] || progress >= LEVELS[1]) return;
      beating = true;
      wake();
    },
    resize(w = canvas.clientWidth, h = canvas.clientHeight) {
      if (w === width && h === height) return;
      width = w;
      height = h;
      change();
    },
    frame(next) {
      const same =
        next === framing ||
        (!!next &&
          !!framing &&
          ("stage" in next && "stage" in framing
            ? next.left === framing.left && next.stage === framing.stage
            : "height" in next && "height" in framing && next.height === framing.height && next.mark === framing.mark && next.zoom === framing.zoom));
      framing = next;
      const w = canvas.clientWidth;
      const h = canvas.clientHeight;
      if (same && w === width && h === height) return;
      width = w;
      height = h;
      change();
    },
    wake,
    start() {
      if (running || disposed) return;
      running = true;
      // At once, so the canvas has a picture before the page puts it over the still.
      paint(performance.now());
      wake();
    },
    stop() {
      running = false;
      sleep();
    },
    draw() {
      paint(performance.now());
      watch();
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      running = false;
      pace.forget();
      sleep();
      sight.disconnect();
      document.removeEventListener("visibilitychange", hide);
      canvas.removeEventListener("webglcontextlost", lost);
      canvas.removeEventListener("webglcontextrestored", restored);
      renderer?.dispose();
      renderer = null;
      // The plain page keeps the canvas in the document.
      canvas.width = canvas.height = 1;
    },
  };
}
