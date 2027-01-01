// The opening's journey into the tray (Journey.astro, journey.css): the player's controls on every
// stop and, where the stage is pinned (boot.js: data-journey), where everything on it is for a
// place in the scroll. The words, the glass player and the picture all come from one number, `t`
// (0 the opening, 1 the player at the end), so the way back is the way there.
//
// The 3D scene is asked for once the page has painted. Until it's here, and while the GPU has
// dropped it, the stage shows the stop's still and the rest works the same. If it can't come, or it
// is more than the machine can draw, the page is the plain one from then on (`unpin`).
//
// A phone (under 761 px) has its own composition over the same scene (phone.css): its own moments
// and its own framing here (`posePhone`, `fit`), the player's sheet and the covers in phone.ts, which
// only a phone loads. Turned, or too short for the composition, it has the plain page until there
// is room again (`settle`).
import { journeyNotes } from "../data/notes";
import { songs, type Song } from "./page-songs";
import { formatTime, lineNow, moving, short, type Player } from "../demo/player";
import { clamp, ease, heights, mix, stops } from "../scene/path";
import type { Scene } from "../scene/scene";
import { stills } from "../scene/stills";
import { easeTurn, nextPlace, sceneWheel, turnTime } from "./smooth";
import { fadeClock } from "./theme";

/** Matches --ease-theme: cubic-bezier(0.35, 0.4, 0.3, 1). */
const easeTheme = (u: number) => {
  let s = u;
  for (let i = 0; i < 4; i++) s -= (((1.15 * s - 1.2) * s + 1.05) * s - u) / ((3.45 * s - 2.4) * s + 1.05);
  return ((-0.8 * s + 0.6) * s + 1.2) * s;
};

/** How quickly the picture catches up with the scroll (a critically damped spring's rate). */
const FOLLOW = 23;
const NARROW = "(aspect-ratio <= 1/1), (width <= 800px) and (height > 620px)";
const PHONE = "(width < 761px)";
/** The least height a phone's composition fits in, by the width: for the player at the end, for the
 *  opening's words over the monitor, and no wider than 4:5. It is what the system's own parts leave
 *  with the browser's bars out, so their coming and going changes nothing. (boot.js has the same.) */
const room = (w: number) => Math.max(584, 0.76 * w + 291, 1.25 * w - 12);
/** Before this the song shows nowhere on the stage but in its times. */
const LEVELS_FROM = 0.49;
const PLAYER_FROM = 0.69;

/** How long (ms) one turn of a wheel takes from each stop to the next. The last way has the most on it: the
 *  glass becomes the bar. After it the page itself goes on, to the app. */
const GLIDE = [1300, 1250, 1250, 2100, 1000];

/** Where the traced peaks lie on the moving glass, in percent of it: x, y, width, height. */
type Track = [number, number, number, number];

/** What a phone's own script (phone.ts) works with. */
export type OnPhone = {
  section: HTMLElement;
  player: Player;
  /** Whether the stage is pinned, and to the stop with this link, where it isn't. */
  live(): boolean;
  stop(hash: string): HTMLElement | undefined;
  /** Draws the peaks and the levels for this moment, and says the place in the song. */
  draw(now: number): void;
};

export function bindJourney(player: Player): void {
  const section = document.querySelector<HTMLElement>(".journey");
  if (!section) return;
  const root = document.documentElement;
  const get = <T extends Element = HTMLElement>(selector: string) => section.querySelector<T>(selector)!;
  const all = <T extends Element = HTMLElement>(selector: string) => [...section.querySelectorAll<T>(selector)];
  const rect = (el: Element) => el.getBoundingClientRect();
  const stage = get(".j-stage");
  const view = get(".view");
  const canvas = get<HTMLCanvasElement>("canvas");
  const parts = all("[data-stop]");
  const inside = get(".inside");
  const lines = get(".lines");
  const face = get<HTMLImageElement>(".face img");
  const landing = get(".landing");
  const allStops = [...parts, landing];
  const shade = get(".shade");
  /** The page below. On a tall screen it begins a little before the stage has gone (Stage.astro): by `lap`. */
  const below = document.getElementById("app")!;
  let lap = 0;
  const collection = get(".collection");
  const deck = get(".deck");
  const trace = get(".trace");
  const nav = get("nav");
  const mini = get(".mini");
  const speck = get(".speck");
  const ticks = all<HTMLAnchorElement>(".ticks a");
  const fills = all(".ticks i");
  const names = all(".names span");
  const onward = get<HTMLAnchorElement>(".onward");
  const title = get(".mini b");
  const heard = get(".heard");
  const waves = all(".wave");
  const sliders = all<HTMLInputElement>(".wave input");
  const meters = all(":is(.levels, .meter) i");
  const sheet = get<HTMLDialogElement>(".sheet");
  const bar = document.querySelector<HTMLElement>("[data-site-bar]")!;
  const tinted = [stage, ...all(".join, .dock, .sheet"), bar];
  const reduced = matchMedia("(prefers-reduced-motion: reduce)");
  const narrow = matchMedia(NARROW);
  const phone = matchMedia(PHONE);
  /** The small viewport's height (phone.css), wherever the page is. */
  const probe = get(".small-screen");
  // (Asked anew: Safari tells of a turned screen's new size before `phone` has its new answer.)
  const roomy = () => matchMedia(phone.media).matches
    ? parseFloat(getComputedStyle(probe).height) >= room(innerWidth)
    : matchMedia("(height >= 360px)").matches;
  const isLight = () => +(root.dataset.theme === "light");
  const theme = () => (isLight() ? "light" : "dark");

  // The controls wait for this script. (The players: bind-pieces.ts.)
  for (const el of all(".picks, .collection, .deck [inert]")) el.inert = false;

  let live = root.hasAttribute("data-journey");
  let scene: Scene | null = null;
  let drawn = false;
  /** The stage is off the screen: nothing moves on it. */
  let away = false;

  // ---- The song: what plays, where it is, its line and its levels ----
  const s = player.state;
  let song: Song | null = null;
  let index = 0;
  let peaks: number[] = [];
  let playing: boolean | null = null;
  let since = 0;
  let second = -1;
  let line = -2;
  let levels = heights;
  /** The player speaks four times a second: where the song is in between. */
  const place = (now: number) => clamp((s.positionMs + (moving(s) ? Math.max(0, now - since) * s.speed : 0)) / song!.durationMs);

  /** The heard part of the peaks and the nine levels. */
  function music(now: number) {
    const f = place(now);
    const going = moving(s) && (live || sheet.open) && !reduced.matches;
    const ms = f * song!.durationMs;
    const len = peaks.length;
    levels = heights.map((v, i) => {
      const x = (f * len + i - 4 + len) % len;
      const n = Math.floor(x);
      const loud = mix(peaks[n], peaks[(n + 1) % len], x - n) / 100;
      if (!going) return 0.11 + 0.74 * v + 0.14 * loud;
      const phase = ms * 0.0045 + Math.sin(i * 1.93);
      const pulse = 0.5 + 0.3 * Math.sin(phase * 1.82 + i) + 0.2 * Math.sin(phase * 3.1 - i * 2.65);
      return Math.min(1, 0.205 + (0.18 + 0.41 * v + 0.51 * loud) * pulse);
    });
    if (live && t < PLAYER_FROM && !sheet.open) return;
    for (const w of waves) w.style.setProperty("--played", `${(f * 100).toFixed(3)}%`);
    meters.forEach((bar, i) => (bar.style.transform = `scaleY(${levels[i % levels.length].toFixed(3)})`));
  }

  /** The line being sung and the next one. */
  function words() {
    const at = lineNow(s);
    if (line === at) return;
    line = at;
    const all = song!.lyrics;
    const sung = lines.querySelector(".sung");
    const focused = lines.contains(document.activeElement) ? (document.activeElement as HTMLElement).className : "";
    const onward = !!sung && !!all[at] && sung.nextElementSibling?.textContent === all[at].line;
    const made = [at, at + 1].flatMap((n) => {
      if (!all[n]) return [];
      const b = document.createElement("button");
      b.type = "button";
      b.className = n === at ? "sung" : "next";
      b.dataset.at = String(all[n].atMs);
      b.lang = song!.lyricsLang ?? "";
      b.textContent = all[n].line;
      b.title = `Play from ${formatTime(all[n].atMs)}`;
      return b;
    });
    lines.classList.toggle("tall", made.some((b) => b.textContent!.length > 44));
    lines.replaceChildren(...(at < 0 ? [Object.assign(document.createElement("span"), { className: "sung", textContent: "•••" })] : []), ...made);
    if (focused) (lines.querySelector<HTMLElement>(`button.${focused}`) ?? lines.querySelector("button"))?.focus({ preventScroll: true });
    if (live && !away && !reduced.matches && t > 0.715 && t < 0.935) {
      for (const move of lines.getAnimations()) move.cancel();
      lines.animate([{ transform: `translateY(${onward ? 14 : 4}px)`, opacity: 0.43 }, { transform: "none", opacity: 1 }], { duration: 320, easing: "cubic-bezier(.22,.82,.26,1)" });
    }
  }

  function change(next: Song) {
    song = next;
    index = songs.indexOf(next);
    line = -2;
    second = -1;
    for (const el of tinted) el.dataset.song = next.id;
    inside.classList.toggle("instrumental", !next.lyrics.length);
    for (const use of all("use")) use.setAttribute("href", `#wave-${next.id}`);
    // The peaks are the drawing's own: each a stroke this tall.
    peaks = document.getElementById(`wave-${next.id}`)!.getAttribute("d")!.match(/v[\d.]+/g)!.map((v) => Number(v.slice(1)));
    for (const input of sliders) input.max = String(next.durationMs);
    title.textContent = short(next.title);
    for (const b of all("[aria-pressed][data-song]")) b.setAttribute("aria-pressed", String(b.dataset.song === next.id));
    if (face.getAttribute("src") !== next.cover) {
      inside.querySelector(".former")?.remove();
      if (live && !away && !reduced.matches && t > 0.73 && t < 0.93) {
        const old = face.cloneNode() as HTMLImageElement;
        old.className = "former";
        face.after(old);
        old.animate([{ clipPath: "inset(0)" }, { clipPath: "inset(0 0 100%)" }], { duration: 540, easing: "cubic-bezier(.44,0,.2,1)" }).onfinish = () => old.remove();
      }
      face.src = next.cover;
    }
    scene?.setSong(index, away);
    dock = null;
    dirty = true;
  }

  // ---- Where everything on the stage is ----
  let t = 0;
  let target = 0;
  /** Where the page was when it last moved. */
  let y = 0;
  let velocity = 0;
  let dirty = true;
  let top = 0;
  let distance = 1;
  let height = 0;
  /** From the glass inside the icon to the bar it becomes. Measured when it's next needed. */
  let dock: { y: number; wide: number; flat: number; from: Track; to: Track } | null = null;
  let still = -1;
  let current = 0;

  // (All of this runs on every frame, so each value is written on the very element whose rule reads it, and none
  // of them inherits (journey.css): on the stage or the player, hundreds of elements were styled anew each time.)
  const set = (el: HTMLElement, values: Record<string, string | number>) => {
    for (const [name, value] of Object.entries(values)) if (el.style.getPropertyValue(name) !== String(value)) el.style.setProperty(name, String(value));
  };
  const seen = (amount: number, ...els: HTMLElement[]) => {
    for (const el of els) set(el, { "--seen": amount });
  };
  const setInert = (el: HTMLElement, v: boolean) => {
    if (el.inert !== v) el.inert = v;
  };
  function show(el: HTMLElement, amount: number, shift = 0, from = 0.2) {
    set(el, { opacity: amount, "--move": `${shift}px`, visibility: amount ? "visible" : "hidden" });
    setInert(el, amount < from);
  }
  let shadeDark = 0;
  let shadeLight = 0;
  let shadeFade = 0;
  const within = all(".inside :is(.details, .face)");
  const [guide, unit, foot] = [get(".guide"), get(".unit"), get(".deck-foot")];
  const [wave, seat] = waves;
  waves.push(trace);
  const arrived = all(".deck :is(.meter, img)");

  /** What is left of the way from `from` to the end, 1 to 0. The last things to come go on rising with the
   *  scroll until the stage lets go and all of it does: there is no stretch where nothing moves. */
  const ending = (from: number) => clamp((1 - t) / (1 - from));

  /** Layout alone, so the transforms on the way don't matter. */
  function measure() {
    const track = (box: HTMLElement, el: HTMLElement): Track => {
      let x = 0;
      let y = 0;
      for (let cur = el; cur !== box; cur = cur.offsetParent as HTMLElement) {
        x += cur.offsetLeft + cur.offsetParent!.clientLeft;
        y += cur.offsetTop + cur.offsetParent!.clientTop;
      }
      const w = 100 / box.offsetWidth;
      const h = 100 / box.offsetHeight;
      const peak = parseFloat(getComputedStyle(el.querySelector("svg")!).height);
      return [(x + el.offsetWidth / 2) * w, (y + el.offsetHeight / 2) * h, el.offsetWidth * w, peak * h];
    };
    const centre = rect(deck).top - rect(stage).top + deck.offsetHeight / 2;
    dock = { y: centre - inside.offsetTop, wide: deck.offsetWidth / inside.offsetWidth, flat: deck.offsetHeight / inside.offsetHeight, from: track(inside, wave), to: track(deck, seat) };
  }

  const band = (a: number, b: number, c: number, d: number) => ease(a, b, t) * (1 - ease(c, d, t));
  const stopAt = () => stops.findLastIndex((stop, i) => !i || t >= (stop + stops[i - 1]) / 2);

  /** A phone's: each stop's words come and go in the same place, the player lies over them all. */
  function posePhone() {
    const amounts = [
      1 - ease(0.005, 0.054, t),
      band(0.18, 0.263, 0.369, 0.441),
      band(0.459, 0.555, 0.66, 0.723),
      band(0.733, 0.81, 0.887, 0.935),
      ease(0.924, 0.983, t),
    ];
    allStops.forEach((el, i) => show(el, amounts[i], el === landing ? 38 * ending(0.924) : (t > stops[i] ? -1 : 1) * 16 * (1 - amounts[i]), 0.45));
    speck.style.opacity = String(1 - ease(0.002, 0.032, t));
    set(stage, { "--wash": Math.max(amounts[1] * 0.83, amounts[3] * 0.74), "--join": amounts[4] });
    view.classList.remove("ends");
    picture(stopAt());
  }

  function pose() {
    if (phone.matches) return posePhone();
    const amounts = [
      // (Beside the screen it's gone before the screen turns into it.)
      1 - ease(0.017, narrow.matches ? 0.079 : 0.055, t),
      // (Gone before the monitor's edge crosses it.)
      band(0.204, 0.285, 0.33, 0.383),
      band(0.492, 0.574, 0.654, 0.724),
      band(0.724, 0.795, 0.947, 0.957),
    ];
    parts.forEach((el, i) => show(el, amounts[i], (t > stops[i] ? -1 : 1) * 27 * (1 - amounts[i])));

    // The glass rises with the pixels, then flattens into the bar.
    const rise = ease(0.715, 0.839, t);
    const lock = ease(0.877, 0.945, t);
    const bridge = ease(0.88, 0.888, t);
    const actual = ease(0.947, 0.953, t);
    if (t > PLAYER_FROM) {
      if (!dock) measure();
      const { y, wide, flat, from, to } = dock!;
      setInert(inside, t < 0.786 || t > 0.892);
      set(inside, {
        "--tilt": `${(1 - rise) * 36}deg`,
        "--turn": 1 - lock,
        "--dock": `${y * lock}px`,
        "--wide": mix(1, wide, lock),
        "--flat": mix(1, flat, lock),
        "--risen": `${(1 - rise) * 28}%`,
        "--zoom": 0.62 + 0.38 * rise,
      });
      seen(band(0.739, 0.796, 0.881, 0.899), ...within);
      seen(band(0.79, 0.836, 0.87, 0.884), guide);
      seen(1 - ease(0.935, 0.946, t), unit);
      seen(1 - bridge, wave);
      seen(bridge * (1 - actual), trace);
      // The peaks open out over the glass, then take their place in the bar.
      if (t > 0.879 && t < 0.955) {
        const open = ease(0.888, 0.913, t);
        const seated = ease(0.914, 0.945, t);
        const [left, top, width, height] = [50, 50, 76, 31].map((m, i) => `${mix(mix(from[i], m, open), to[i], seated)}%`);
        Object.assign(trace.style, { left, top, width, height });
      }
    }
    show(landing, ease(0.925, 0.939, t));
    setInert(landing, t < 0.945);
    setInert(collection, t < 0.95);
    if (t > 0.92) {
      set(collection, { "--drift": `${ending(0.928) * Math.min(90, height * 0.1)}px` });
      seen(ease(0.937, 0.978, t), collection, foot);
      seen(ease(0.929, 0.945, t), deck);
      seen(ease(0.94, 0.954, t), ...arrived);
      seen(actual, seat);
    }
    // The picture's foot gives way to the page below as the player comes to rest.
    const ends = ease(0.955, 1, t);
    view.classList.toggle("ends", ends > 0);
    set(view, { "--foot": ends });
    quieten();

    speck.style.opacity = String(1 - ease(0.007, 0.039, t));
    const here = stopAt();
    if (here !== current) {
      ticks[current].removeAttribute("aria-current");
      ticks[(current = here)].setAttribute("aria-current", "step");
      onward.href = ticks[Math.min(here + 1, 4)].hash;
      names.forEach((name, i) => {
        name.classList.toggle("on", i === here);
        name.classList.toggle("was", i < here);
      });
    }
    // Each stop's part of the line is full once the stop is reached. (The opening's is from the start.)
    fills.forEach((part, i) => {
      if (i) set(part, { "--full": `${100 * clamp((t - stops[i - 1]) / (stops[i] - stops[i - 1]))}%` });
    });
    nav.style.opacity = String(1 - ease(0.874, 0.951, t));
    setInert(nav, t > 0.93);
    const hideMini = t < 0.035 || t > 0.731;
    if (mini.hidden !== hideMini) mini.hidden = hideMini;
    setInert(mini, t < 0.045 || t > 0.714);
    mini.style.opacity = String(band(0.035, 0.088, 0.687, 0.731));

    // The ground behind the words, and nothing on the picture when there are none.
    const wordy = Math.max(...amounts.slice(0, 3));
    const across = band(0.115, 0.19, 0.431, 0.521);
    shadeDark = 0.09 + 0.38 * wordy;
    shadeLight = 0.04 + 0.81 * wordy - 0.71 * across * amounts[1];
    shadeFade = 1 - ease(0.68, 0.796, t);
    const cover = narrow.matches ? 0.09 + 0.91 * wordy : mix(shadeDark, shadeLight, light);
    seen(shadeFade * cover, shade);
    picture(here);
  }
  /** Without the scene, the stop's own picture. The player at the end has a plain ground. */
  function picture(here: number) {
    // Keep the last still's crop underneath the canvas as it fades in. The stylesheet
    // drops the image once the canvas is opaque.
    if (drawn) return;
    view.classList.toggle("dyed", index > 0 && (here === 2 || here === 3));
    if (here !== still) {
      still = here;
      view.classList.toggle("still", still > 0);
      const name = (["", "tray", "icon", "inside"] as const)[still];
      if (still > 0) view.style.setProperty("--still", name ? `url(${stills[theme()][name].src})` : "none");
    }
  }

  // While the player's own Download is there to press, the bar's capsule keeps its quiet one.
  let offered = false;
  const quieten = () => bar?.toggleAttribute("data-quiet", offered && (!live || t > 0.937));
  new IntersectionObserver(
    (all) => {
      offered = all[all.length - 1].isIntersecting;
      quieten();
    },
    // (Under the capsule it's gone.)
    { rootMargin: "-60px 0px 0px", threshold: 0.5 },
  ).observe(deck.querySelector(".btn")!);

  // ---- The clock: only while something moves ----
  let raf = 0;
  let last = 0;
  /** The theme as the page's eases: 0 dark, 1 light. */
  let light = isLight();
  let lightFrom = light;
  let lightAt = 0;
  let lightMs = 0;
  /** One step. True when there is another to come. */
  function step(now: number): boolean {
    if (glide) advance(now);
    const dt = last ? Math.max(0, Math.min(75, now - last)) / 1000 : 0.016;
    last = now;
    const past = t;
    if (t !== target || velocity) {
      const gap = t - target;
      const pull = velocity + FOLLOW * gap;
      const decay = Math.exp(-FOLLOW * dt);
      t = clamp(target + (gap + pull * dt) * decay);
      velocity = (velocity - pull * FOLLOW * dt) * decay;
      if (Math.abs(t - target) < 0.000022 && Math.abs(velocity) < 0.001) {
        t = target;
        velocity = 0;
      }
    }
    // Follow :root's --light transition by timestamp so reading it never forces a style recalc.
    if (lightAt) {
      const u = clamp((now - lightAt) / lightMs);
      light = mix(lightFrom, isLight(), easeTheme(u));
      if (u >= 1) lightAt = 0;
      if (!phone.matches && !narrow.matches && t < 0.796) seen(shadeFade * mix(shadeDark, shadeLight, light), shade);
    }
    const beating = t > LEVELS_FROM && moving(s) && !reduced.matches;
    if (t !== past || dirty) pose();
    if (beating || dirty || t !== past) music(now);
    dirty = false;
    if (scene) {
      scene.setLight(light);
      scene.setProgress(t);
      // (Under a phone's sheet the picture rests: the sheet has the levels then.)
      if (!sheet.open) scene.setLevels(levels);
    }
    const more = !!glide || t !== target || velocity !== 0 || beating || lightAt > 0;
    if (!more) {
      last = 0;
      // At rest again: on with what an early scroll stopped (warm). Not where the scene is work enough: it would
      // take the next move's frames, and the scene be given up for it.
      if (scene?.quick && warmGo && !warmTimer && !warmClean && idleWarm()) warmTimer = window.setTimeout(warmGo, 40);
    }
    return more;
  }
  function wake() {
    if (!live || away) return;
    if (scene && drawn) scene.wake();
    else raf ||= requestAnimationFrame((now) => {
      raf = 0;
      if (live && step(now)) wake();
    });
  }
  /** There at once, without the way in between. */
  function arrive() {
    t = target;
    velocity = 0;
    dirty = false;
    pose();
    music(performance.now());
    scene?.setProgress(t);
  }
  // ---- A turn of the wheel: all the way to the next stop ----
  // A single turn keeps each leg's time and curve. With another waiting, ease
  // into the stop at zero speed and out of it again on the very next frame.
  const onwardMs = 560;
  let glide: { from: number; to: number; y: number; at: number; ms: number; by: number; speed: number; carry: number } | null = null;
  const wheel = {
    move(way: number, quick: boolean) {
      if (!live || away) return false;
      const from = scrollY;
      const places = [...stops.map((stop) => top + distance * stop), Math.round(rect(below).top + from)];
      // Only a reversal can interrupt this leg. Go back to its start, even
      // before its first frame, and drop any turn that was waiting.
      const to = nextPlace(places, glide?.to ?? from, way);
      if (to === undefined) return false;
      stopWarm();
      const ms = quick ? onwardMs : turnTime(places, GLIDE, from, to);
      const by = quick || glide || Math.max(from, to) > top + distance + 1 ? 1 : 0.4;
      const speed = glide?.speed ?? 0;
      glide = { from, to, y: from, at: performance.now(), ms, by, speed, carry: speed };
      wake();
      return true;
    },
    hurry() {
      if (!glide || glide.ms <= onwardMs) return;
      const now = performance.now();
      const left = Math.max(0, 1 - (now - glide.at) / glide.ms);
      glide = { ...glide, from: glide.y, at: now, ms: Math.max(1, onwardMs * left), by: 1, carry: glide.speed };
    },
    stop() {
      glide = null;
    },
  };
  function advance(now: number) {
    const { from, to, y: left, at, ms, by, carry } = glide!;
    // Another scroll can arrive before its scroll event. Never overwrite it.
    if (Math.abs(scrollY - left) > 1) return sceneWheel.cancel(wheel);
    const u = clamp((now - at) / ms);
    // Keep the incoming velocity when changing pace. On reversal shed it
    // over the first 120 ms (its contribution changes sign at 40 ms).
    const v = clamp((now - at) / (carry * (to - from) < 0 ? Math.min(ms, 120) : ms));
    const pos = mix(from, to, easeTurn(u, by)) + carry * Math.max(0, now - at) * (1 - v) ** 2;
    glide!.speed = (to - from) / ms * (1 - by + by * 6 * u * (1 - u)) + carry * (1 - v) * (1 - 3 * v);
    scrollTo({ top: pos, behavior: "instant" });
    glide!.y = scrollY;
    follow();
    if (u === 1) {
      glide = null;
      sceneWheel.finish(wheel);
    }
  }
  /** A jump (a link, a restored place, anything while the page still loads) isn't a move. */
  function follow() {
    if (!live) {
      if (!over) read = reading();
      return;
    }
    y = scrollY;
    // A scrollbar jump can put the stage offscreen, with no next frame to cancel on.
    if (glide && Math.abs(y - glide.y) > 1) sceneWheel.cancel(wheel);
    const next = clamp((y - top) / distance);
    if (next === target) return;
    stopWarm();
    const jump = Math.abs(next - target) * distance > 1.25 * height || document.readyState !== "complete";
    target = next;
    if (away || jump) arrive();
    if (!away) wake();
  }
  /** How the scene is framed on a phone: what the words, the link and the dock leave of the first
   *  picture (phone.css places all three; the icon is 12 px over the note's arrow). */
  function fit() {
    // (On a turned phone the picture goes on under the notch, past the stage: system.css, journey.css.)
    if (!phone.matches) {
      const [left, wide] = [-view.offsetLeft, stage.offsetWidth];
      return scene?.frame(canvas.clientWidth > wide ? { left, stage: wide } : undefined);
    }
    const height = probe.offsetHeight;
    const mark = speck.offsetTop - 12;
    const copy = parts[0].offsetTop + parts[0].offsetHeight;
    scene?.frame({ height, mark, zoom: Math.max(0.48, Math.min(1, (mark - copy - 32) / (0.91 * stage.offsetWidth))) });
  }
  /** Given up for good: the scene can't come, or can't be drawn here, or motion isn't wanted. */
  let over = !live && (reduced.matches || !window.WebGL2RenderingContext || "plain" in root.dataset);
  /** Pinned where there is room, plain where there isn't. */
  function settle() {
    if (!over && live !== roomy()) (live ? unpin : pin)(false);
    keepFirst();
  }
  /** Where the scene failed an upright phone keeps its first screen as it was (phone.css), here and in boot.js. */
  const keepFirst = () => root.toggleAttribute("data-held", "plain" in root.dataset && matchMedia(phone.media).matches && roomy());
  function measureStage() {
    height = stage.offsetHeight;
    const box = rect(section!);
    top = box.top + scrollY;
    distance = Math.max(1, section!.offsetHeight - height);
    lap = box.bottom - rect(below).top;
  }
  /** Chrome moves a page itself as a touch screen is turned: to the pinned stage's new place at the
   *  journey's end, or as far down the whole page as it was. In the journey neither is the visitor's. */
  const turns = "userAgentData" in navigator && matchMedia("(pointer: coarse)").matches;
  function resize() {
    sceneWheel.cancel(wheel);
    settle();
    if (!live) return;
    const [before, tall] = [distance, height - lap];
    /** How much of the stage has gone up, once the journey is over. */
    const gone = clamp((y - top - before) / tall);
    measureStage();
    // The narrow layout's journey is shorter: a turned screen keeps its place in it, or on the page
    // below, unless the visitor has moved on since. (A browser may have moved it already: WebKit's
    // anchoring nearly all the way, some px short.)
    const place = y + (distance - before) * target + (height - lap - tall) * gone;
    if (target && distance !== before && ((turns && gone < 1) || Math.min(Math.abs(scrollY - y), Math.abs(scrollY - place)) < tall / 2)) scrollTo(0, place);
    dock = null;
    dirty = true;
    fit();
    follow();
    wake();
  }

  // ---- The plain page ----
  function pictures() {
    for (const el of parts) {
      const name = el.dataset.still as "tray" | "icon" | "inside" | undefined;
      if (!name) continue;
      const img = el.querySelector<HTMLImageElement>(":scope > img") ?? el.appendChild(Object.assign(new Image(1600, 900), { alt: el.dataset.alt, loading: "lazy" }));
      img.src = stills[theme()][name].src;
    }
    // The first paint's picture is a small one. A larger window gets the whole of it.
    if (!narrow.matches && innerWidth > 1120) {
      const { src } = stills[theme()].work;
      Object.assign(new Image(), { src }).decode().then(() => !narrow.matches && src === stills[theme()].work.src && stage.style.setProperty("--picture", `url(${src})`), () => {});
    } else stage.style.removeProperty("--picture");
  }
  /** The stop on screen, on the plain page: past them all, none. */
  const reading = () => {
    const at = allStops.findLastIndex((el) => rect(el).top < innerHeight * 0.46);
    return rect(section!).bottom < innerHeight * 0.46 ? -1 : Math.max(0, at);
  };
  /** The stop a link goes to. */
  const stopOf = (hash: string): HTMLElement | undefined => allStops[ticks.findIndex((a) => a.hash === hash)];
  /** What was read before a phone was turned: by the time that is told the page has a new shape. */
  let read = 0;
  /** The plain page. `forGood`: not only until a phone's screen has room again. */
  function unpin(forGood: unknown = true) {
    over ||= forGood !== false;
    // (For good while a phone is on its side too.)
    if (over) {
      used();
      scene?.dispose();
      scene = null;
      // (For a reload or a step back to it: boot.js.)
      try {
        if (!reduced.matches) sessionStorage.setItem("fp-plain", "1");
      } catch {}
      if (!reduced.matches) root.dataset.plain = "";
      keepFirst();
    }
    if (!live) return;
    sceneWheel.cancel(wheel);
    stopWarm();
    live = drawn = away = false;
    scene?.stop();
    canvas.classList.remove("drawn");
    view.classList.remove("still", "dyed", "ends");
    speck.removeAttribute("style");
    for (const name of ["--wash", "--join"]) stage.style.removeProperty(name);
    cancelAnimationFrame(raf);
    raf = last = 0;
    const [end, on] = [section!, below].map((el, i) => rect(el)[i ? "top" : "bottom"]);
    read = t > 0.93 ? 4 : stopAt();
    const here = parts[read] ?? landing;
    // The page keeps its place, whichever part of it is on screen.
    root.style.overflowAnchor = "none";
    delete root.dataset.journey;
    delete root.dataset.journeyLive;
    for (const el of [...allStops, collection, inside]) {
      el.inert = false;
      const kept = el.style.getPropertyValue("--song");
      el.removeAttribute("style");
      if (kept) el.style.setProperty("--song", kept);
    }
    pictures();
    if (end <= innerHeight) {
      read = -1;
      scrollBy(0, rect(below).top - on);
    } else if (here !== parts[0]) here.scrollIntoView({ block: phone.matches ? "start" : "center" });
    else if (phone.matches) scrollTo(0, 0);
    requestAnimationFrame(() => (root.style.overflowAnchor = ""));
    music(performance.now());
    // The parts below measure where they are on a resize.
    dispatchEvent(new Event("resize"));
  }
  /** The pinned stage again, at the stop that was being read. */
  function pin() {
    const at = read;
    const on = rect(below).top;
    root.style.overflowAnchor = "none";
    live = true;
    away = at < 0;
    root.dataset.journey = root.dataset.journeyLive = "";
    still = -1;
    measureStage();
    scrollTo(0, at < 0 ? scrollY + rect(below).top - on : top + distance * stops[at]);
    y = scrollY;
    target = clamp((y - top) / distance);
    arrive();
    requestAnimationFrame(() => (root.style.overflowAnchor = ""));
    if (scene) begin();
    else near.observe(stage);
    dispatchEvent(new Event("resize"));
  }

  // ---- The scene ----
  const firstUse = new AbortController();
  const used = () => firstUse.abort();
  let asked = false;
  /** How long a dropped scene is waited for. */
  let wait: ReturnType<typeof setTimeout> | undefined;
  const arm = () => {
    clearTimeout(wait);
    wait = setTimeout(giveUp, 6000);
  };
  async function load() {
    if (asked || !live) return;
    asked = true;
    // Firefox and Safari cancel what's on its way as soon as the visitor follows a link: no failure
    // of the scene's, and the page is still to be seen, and to be come back to.
    let leaving = false;
    const leave = () => (leaving = true);
    addEventListener("beforeunload", leave);
    try {
      const { openScene, sceneSongs, waitForDevice } = await import("../scene/scene");
      // Nothing is loading while the still waits. Keep the page eligible for the back cache.
      removeEventListener("beforeunload", leave);
      await waitForDevice(firstUse.signal, () => live && !away && (glide || t !== target));
      used();
      if (over) return;
      addEventListener("beforeunload", leave);
      const opened = await openScene(canvas, {
        songs: sceneSongs(),
        song: index,
        progress: t,
        light,
        onFrame: step,
        onLost() {
          drawn = false;
          canvas.classList.remove("drawn");
          dirty = true;
          wake();
          arm();
        },
        onRestored: ready,
        // (Once this frame is over.)
        onSlow: () => setTimeout(unpin),
      });
      if (over) return void (opened.ok && opened.scene.dispose());
      if (!opened.ok) throw opened.error;
      scene = opened.scene;
      // (Turned meanwhile: it waits for the page to be pinned again.)
      if (live) begin();
    } catch {
      if (!leaving) return unpin();
      // (Firefox takes a download for a link, and the visitor is still here: once more, then.)
      asked = false;
      setTimeout(() => live && near.observe(stage), 3000);
    } finally {
      removeEventListener("beforeunload", leave);
    }
  }
  /** The scene goes on from here, with all that changed while it loaded or the page was plain. */
  function begin() {
    fit();
    scene!.setSong(index, true);
    scene!.setLight(light);
    scene!.setProgress(t);
    scene!.start();
    ready();
  }
  /** A dropped scene that hasn't come back. (While the page is hidden its timers are too slow for
   *  that: the wait starts again as it's seen.) */
  function giveUp() {
    if (!document.hidden) return unpin();
    document.addEventListener("visibilitychange", () => !drawn && arm(), { once: true });
  }
  function ready() {
    clearTimeout(wait);
    drawn = true;
    cancelAnimationFrame(raf);
    raf = 0;
    view.classList.remove("dyed");
    canvas.classList.add("drawn");
    dirty = true;
    wake();
    if (!warmed) warmTimer = window.setTimeout(warm, 350);
  }
  let warmed = false, warmTimer = 0;
  let warmClean: (() => void) | null = null;
  let warmGo: (() => void) | null = null;
  const idleWarm = () => live && !away && !glide && t === target && !phone.matches;
  const stopWarm = () => {
    // (Before it had begun: it begins at the next rest.)
    if (warmTimer && !warmed) warmGo = warm;
    clearTimeout(warmTimer);
    warmTimer = 0;
    warmClean?.();
    warmClean = null;
  };
  /** What comes on the way is drawn once while the opening rests, too faint to see: a browser's first drawing of
   *  the glass or the player takes it up to 400 ms, and came in the middle of the move. One part at a time, in the
   *  order a visitor meets them; an early scroll stops it cleanly and what is still ahead finishes at the next rest. */
  function warm() {
    warmTimer = 0;
    if (warmed || !idleWarm()) return;
    warmed = true;
    seen(1, deck, collection, foot, seat, ...arrived);
    const app = below.querySelector<HTMLElement>("[data-pin]")!;
    const setSeen = (els: HTMLElement[], v: string) => els.forEach((e) => (e.style.visibility = v));
    const peek = (el: HTMLElement) => set(el, { opacity: 0.004, visibility: "visible" });
    const inG = [face.parentElement!, ...all(".details > *"), guide];
    // (Its window a part at a time: all of it at once is one frame of 250 ms. From the last to the first, so its bar
    // comes while it is empty: from the round icons on a GPU draws the whole window another way, all of it anew.)
    const appG = [...app.querySelectorAll<HTMLElement>(".app > *, .bar > *, .lyrics, .shelf")].reverse();
    const allB = [...inG, deck, ...appG];
    const stages: [number, HTMLElement, HTMLElement[]?][] = [
      // (With it the page's bar, which becomes its capsule as the first move begins: its glass and shadow, with the
      // corners on their way. They go as `mini` has its own opacity again.)
      [0.03, mini, all(".ahead")],
      [0.68, inside, inG],
      [0.9, landing, [deck]],
      [0.94, view],
      // (What the app's section holds, never the section: links, the bar and the stops ask where that is.)
      [1.1, app, appG],
    ];
    let on: HTMLElement | null = null;
    const reset = () => {
      on = null;
      setSeen([...allB, mini], "");
      delete app.dataset.warming;
      app.inert = false;
      app.style.translate = "";
      dirty = true;
      if (live && !away) pose();
      wake();
    };
    warmGo = () => {
      warmTimer = 0;
      if (!idleWarm()) return stopWarm();
      // What the visitor has come past already is drawn.
      while (stages.length && t >= stages[0][0]) {
        if (on) reset();
        stages.shift();
      }
      if (!stages.length || (stages[0][1] === app && rect(below).top < innerHeight)) {
        warmGo = null;
        stopWarm();
        // (The story draws its own first change after that: story.ts.)
        app.dataset.warmed = scene?.quick ? "quick" : "";
        dispatchEvent(new Event("warmed"));
        return;
      }
      const [, el, bits] = stages[0];
      if (on !== el) {
        if (on) reset();
        on = el;
        warmClean = reset;
        if (bits) setSeen(bits, "hidden");
        if (el === view) view.classList.add("ends");
        else if (el === app) {
          app.dataset.warming = "";
          app.inert = true;
          app.style.translate = `0 ${Math.round(-rect(app).top)}px`;
        } else {
          if (el === mini) {
            mini.hidden = false;
            peek(parts[1]);
            peek(parts[2]);
          }
          peek(el);
        }
      } else {
        // (Said for itself: some of them come before what holds them.)
        setSeen([bits!.shift()!], "visible");
      }
      if (!bits?.length) stages.shift();
      requestAnimationFrame(() => warmClean && (idleWarm() ? (warmTimer = window.setTimeout(warmGo!, 35)) : stopWarm()));
    };
    warmGo();
  }

  // ---- The controls ----
  lines.addEventListener("click", (e) => {
    const at = (e.target as Element).closest<HTMLElement>("[data-at]")?.dataset.at;
    if (at === undefined) return;
    player.seek(Number(at));
    if (!s.playing) player.resume();
  });
  for (const input of sliders) {
    input.addEventListener("input", () => player.seek(input.valueAsNumber));
    input.addEventListener("keydown", (e) => {
      const way = { ArrowRight: 1, ArrowUp: 1, ArrowLeft: -1, ArrowDown: -1 }[e.key];
      if (!way) return;
      e.preventDefault();
      player.seek(s.positionMs + way * 5000);
    });
  }
  /** To the player at the end, with nothing on the way. */
  function toPlayer() {
    sceneWheel.cancel();
    scrollTo(0, top + distance);
    follow();
    arrive();
    wake();
  }
  get("[data-journey-skip]").addEventListener("click", (e) => {
    if (!live) return;
    e.preventDefault();
    toPlayer();
    landing.focus({ preventScroll: true });
  });

  // A sleeve dragged to the icon it's about, or to the player at the end, plays there.
  let dragged = "";
  let drop: HTMLElement | null = null;
  const dropTarget = get(".drop-target");
  const says = [speck.querySelector("span")!, collection.querySelector(".pencil span")!];
  function letGo() {
    drop?.classList.remove("ready");
    stage.classList.remove("aim", "carried");
    dragged = "";
    drop = null;
    says[0].textContent = journeyNotes.down;
    says[1].textContent = journeyNotes.sleeves;
  }
  for (const b of all(".pick, .sleeve")) {
    const small = b.matches(".pick");
    b.addEventListener("dragstart", (e) => {
      if ((small && !live) || !e.dataTransfer) return e.preventDefault();
      dragged = b.dataset.song!;
      e.dataTransfer.effectAllowed = "copy";
      e.dataTransfer.setData("text/plain", b.querySelector("b")?.textContent ?? b.title);
      const img = b.querySelector("img")!;
      e.dataTransfer.setDragImage(img, img.width / 2, img.height / 2);
      drop = small ? dropTarget : deck;
      stage.classList.add(small ? "aim" : "carried");
      says[0].textContent = journeyNotes.drop;
      says[1].textContent = journeyNotes.dropPlayer;
    });
    b.addEventListener("dragend", letGo);
  }
  for (const place of [dropTarget, deck]) {
    place.addEventListener("dragover", (e) => {
      if (drop !== place) return;
      e.preventDefault();
      e.dataTransfer!.dropEffect = "copy";
      place.classList.add("ready");
    });
    place.addEventListener("dragleave", () => place.classList.remove("ready"));
    place.addEventListener("drop", (e) => {
      if (drop !== place) return;
      e.preventDefault();
      player.play(dragged);
      letGo();
    });
  }

  // ---- Under way ----
  player.subscribe(() => {
    if (!s.song) return;
    since = performance.now();
    const changed = song !== s.song;
    if (changed) change(s.song);
    if (playing !== s.playing) {
      playing = s.playing;
      if (playing) used();
      for (const note of all(".guide span, [data-guide]")) note.textContent = playing ? journeyNotes.playing : journeyNotes.paused;
      dirty = true;
    }
    if (!away || sheet.open) tell();
    if (!live) music(since);
    else if (dirty || t > LEVELS_FROM) {
      dirty = true;
      wake();
    }
  });
  /** What's written: the line, and the place in the song on the sliders. Off the screen it waits. */
  function tell() {
    words();
    const now = Math.floor(s.positionMs / 1000);
    if (second === now) return;
    second = now;
    const said = `${formatTime(s.positionMs)} of ${formatTime(song!.durationMs)}`;
    for (const input of sliders) {
      input.value = String(s.positionMs);
      input.setAttribute("aria-valuetext", said);
    }
    heard.setAttribute("aria-valuenow", String(Math.round((100 * s.positionMs) / song!.durationMs)));
    heard.setAttribute("aria-valuetext", said);
  }
  addEventListener("themechange", async () => {
    still = -1;
    lightFrom = light;
    const done = () => ((lightAt = 0), scene?.setLight((light = isLight())), (dirty = true), wake());
    if (away || !live) return (done(), live ? undefined : pictures());
    lightAt = 0;
    await 0;
    if (away || !live) return;
    const { start, ms, done: settled } = fadeClock;
    if (!ms) return done();
    lightMs = ms;
    const at = (lightAt = start || performance.now());
    settled?.then(() => lightAt === at && done());
    dirty ||= !drawn;
    wake();
  });
  reduced.addEventListener("change", () => reduced.matches && unpin());
  narrow.addEventListener("change", () => !live && pictures());
  const again = "again" in root.dataset;
  // A phone's own script, once there is a phone. What was pressed before it's here (the player, the link, a choice,
  // a row) is answered once it is, unless something else was pressed since. (Where it couldn't come, that press asks again.)
  let pressed: HTMLElement | null = null;
  let coming = false;
  /** The place on the page asked for meanwhile, until the reader moves on. */
  let wanted = again ? "" : location.hash;
  addEventListener("click", ask);
  for (const type of ["touchmove", "wheel", "keydown"]) addEventListener(type, () => (wanted = ""), { passive: true });
  phone.addEventListener("change", onPhone);
  // The scene once the page has painted, when the stage is on screen or a screen away.
  const near = new IntersectionObserver(
    ([entry]) => {
      if (!entry.isIntersecting || !live) return;
      near.disconnect();
      const idle = () => (window.requestIdleCallback?.(load, { timeout: 600 }) ?? setTimeout(load, 60));
      // A drawn frame may still be on its way to the screen: the browser's own record says when it's there.
      // (Half a second at most: Firefox keeps none for a page opened further down.)
      const painted = (looks = 10) => (looks && !performance.getEntriesByName("first-contentful-paint").length ? setTimeout(painted, 50, looks - 1) : idle());
      requestAnimationFrame(() => setTimeout(painted));
    },
    { rootMargin: "100%" },
  );
  onPhone();
  // A link to a stop, where the plain page has no way to put its place there (journey.css, `anchor()`).
  if (!live && !again && !CSS.supports("top: anchor(--a top)")) stopOf(location.hash)?.scrollIntoView({ behavior: "instant" });

  if (!live) pictures();
  else root.dataset.journeyLive = "";
  if (over) return;
  // Remember input even while the scene's script is on its way.
  if (scrollY) used();
  for (const type of ["scroll", "pointermove", "pointerdown", "keydown"])
    addEventListener(type, used, { signal: firstUse.signal });
  new ResizeObserver(resize).observe(stage);
  addEventListener("resize", resize);
  // (Turned right round, a phone has its notch on the other side and its size as it was.)
  screen.orientation?.addEventListener("change", () => requestAnimationFrame(resize));
  document.fonts.ready.then(resize);
  new IntersectionObserver(([entry]) => {
    away = live && !entry.isIntersecting;
    if (!live) return;
    if (away) arrive();
    else {
      if (song) tell();
      dirty = true;
      wake();
    }
  }).observe(stage);
  addEventListener("scroll", follow, { passive: true });
  sceneWheel.bind(wheel, section, below, bar);
  // (Nothing unseen lies over the page while it is used.)
  for (const type of ["keydown", "click"]) addEventListener(type, stopWarm, { capture: true });
  resize();
  if (!live) return;
  // On a slow start this runs before the browser has gone to the link's place.
  if (location.hash.startsWith("#journey-") && !again && !scrollY) {
    document.getElementById(location.hash.slice(1))?.scrollIntoView({ behavior: "instant" });
    follow();
  }
  if (location.hash === "#song-player" && !again) toPlayer();
  arrive();
  near.observe(stage);
  // As the page opens the way on shows which way that is: its arrow dips twice, or as often as it has
  // begun to when the page is first scrolled.
  if (!scrollY && !phone.matches) {
    const dips = onward.firstElementChild!.animate({ transform: ["none", "translateY(4px)", "none"], easing: "cubic-bezier(.45, 0, .55, 1)" }, { delay: 1100, duration: 720, iterations: 2 });
    addEventListener("scroll", () => {
      const begun = dips.effect!.getComputedTiming().currentIteration;
      if (begun === null) dips.cancel();
      else dips.effect!.updateTiming({ iterations: begun! + 1 });
    }, { once: true, passive: true });
  }

  /** On a phone the page's dock has the player's controls, not the windows on it, whether its own script comes or not. */
  function onPhone() {
    // (A press from before a turn has nothing to open after it.)
    pressed = null;
    player.setTransport(phone.matches ? "external" : "own");
    if (phone.matches) come();
  }
  function ask(e: MouseEvent) {
    if (!phone.matches) return;
    // (By a finger: phone.ts, `data-hand`.)
    if (e.detail) root.dataset.hand = "";
    pressed = (e.target as Element).closest<HTMLElement>("[data-player], [data-send], [data-shape-switch] input, [data-detail], [data-all-rows]");
    wanted = (e.target as Element).closest<HTMLAnchorElement>("a[href^='#']")?.hash ?? "";
    if (pressed) come();
  }
  /** Something above what is being read changes its height: the page goes to `to`, or keeps what is read where it is.
   *  (By hand: Safari doesn't, and no engine does just after a jump.) */
  function hold(change: () => void, to?: Element | null) {
    const read = [...document.querySelectorAll("main > section:not(.journey) :is(h2, h3, p, li, a, summary, button)")]
      .filter((el) => el.getClientRects().length && rect(el).top > innerHeight * 0.3)
      .map((el) => ({ el, top: rect(el).top }));
    root.style.overflowAnchor = "none";
    change();
    const kept = read.find(({ el }) => el.getClientRects().length);
    if (to) to.scrollIntoView({ behavior: "instant" });
    else if (kept) scrollBy({ top: rect(kept.el).top - kept.top, behavior: "instant" });
    requestAnimationFrame(() => (root.style.overflowAnchor = ""));
  }
  function come() {
    if (coming) return;
    coming = true;
    import("./phone").then(({ bindPhone }) => {
      const bind = () => bindPhone({
        section: section!,
        player,
        live: () => live,
        stop: (hash) => (live ? undefined : stopOf(hash)),
        draw: (now) => (music(now), tell()),
      });
      "phoneLess" in root.dataset ? hold(bind) : bind();
      removeEventListener("click", ask);
      if (phone.matches) pressed?.click();
    }, () => {
      coming = false;
      // What only the sheet or one of its choices would show stands in its place then: the files, the questions, the
      // figures. A place asked for is gone to, if a step back hasn't left it since.
      const place = wanted === location.hash && document.getElementById(wanted.slice(1));
      const to = place && phone.matches && !section!.contains(place) ? place : null;
      if (to instanceof HTMLDetailsElement) to.open = true;
      hold(() => (root.dataset.phoneLess = ""), to);
    });
  }
}
