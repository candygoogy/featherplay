// The small moving pieces mockup 10 played with Lottie, as Web Animations with the Lottie files'
// own timings and curves (their keyframes at 60 fps: frame f is f / 60 s; each segment's curve
// is the key's out tangent and the next key's in tangent). No player, nothing loops, nothing
// runs at rest; under reduced motion none of them plays.
// - The bar's mark comes together once at load (mark-intro) and answers a song starting
//   (mark-play): layers of TriVane.astro, transforms only.
// - The bar's App, Numbers, Lyrics and Features icons move once when their section becomes the
//   current one, and when the pointer comes to them (icon-app, icon-numbers, icon-lyrics; the
//   Features tile is ours, on the same clock).
// - The download arrow drops into its tray on hover and on press (download-arrow).
// The theme toggle's turn (icon-theme) and the scrobble ring's tick (scrobble-tick) are CSS
// transitions where they are drawn (Bar.astro, pieces.css).

const reduced = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
const ms = (frames: number) => (frames * 1000) / 60;
const bez = (e?: [number, number, number, number] | string) =>
  !e ? "linear" : typeof e === "string" ? e : `cubic-bezier(${e.join(",")})`;

type Step = [at: number, v: Keyframe, ease?: [number, number, number, number] | string];
const last = new WeakMap<Element, Animation>();

function play(el: Element | null | undefined, steps: Step[]): Animation | undefined {
  if (!el) return;
  const s0 = steps[0][0], span = steps.at(-1)![0] - s0 || 1;
  const a = el.animate(
    steps.map(([at, v, e]) => ({ ...v, offset: (at - s0) / span, easing: bez(e) })),
    { duration: ms(span), delay: ms(s0), fill: "backwards" },
  );
  last.set(el, a);
  return a;
}
const running = (el: Element | null | undefined) => {
  const a = el ? last.get(el) : undefined;
  return !!a && (a.playState === "running" || a.pending);
};
const tr = (t: string) => ({ transform: t });

function markIntro(mark: HTMLElement): void {
  if (reduced()) return;
  ["t1", "t2", "t3"].forEach((id, i) => {
    const el = mark.querySelector(`[data-tv="${id}"]`), f = i * 6;
    play(el, [[f, { opacity: 0 }, [.2, 0, .6, 1]], [f + 6, { opacity: 1 }]]);
    play(el, [[f, { rotate: "-44deg" }, [.33, 0, .1, 1]], [f + 26, { rotate: "0deg" }]]);
    play(el, [[f, { scale: "0.82" }, [.22, 0, .12, 1]], [f + 22, { scale: "1" }]]);
  });
  for (const id of ["play", "ring"]) {
    const el = mark.querySelector(`[data-tv="${id}"]`);
    play(el, [[24, { opacity: 0 }, [.2, 0, .6, 1]], [31, { opacity: 1 }]]);
    play(el, [[24, { translate: "-3.9% 0" }, [.2, 0, 0, 1]], [44, { translate: "0 0" }]]);
    play(el, [[24, { scale: "0.4" }, [.25, 0, .25, 1]], [38, { scale: "1.012" }, [.45, 0, .4, 1]], [50, { scale: "1" }]]);
  }
}

function markPlay(mark: HTMLElement): void {
  if (reduced() || running(mark.querySelector('[data-tv="play"]'))) return;
  for (const id of ["play", "ring"]) {
    play(mark.querySelector(`[data-tv="${id}"]`), [
      [0, { scale: "1" }, [.4, 0, .6, 1]],
      [6, { scale: "0.84" }, [.2, 0, .1, 1]],
      [20, { scale: "1.01" }, [.45, 0, .4, 1]],
      [30, { scale: "1" }],
    ]);
  }
  ["t1", "t2", "t3"].forEach((id, i) => {
    play(mark.querySelector(`[data-tv="${id}"]`), [
      [2 + 2 * i, { rotate: "0deg" }, [.3, 0, .2, 1]],
      [13 + 2 * i, { rotate: "12deg" }, [.45, 0, .3, 1]],
      [32, { rotate: "0deg" }],
    ]);
  });
}

const ICONS: Record<string, [string, Step[]]> = {
  app: ["titlebar", [[0, tr("translate(0px,0px) scale(1,1)"), [.5, 0, .7, 1]], [7, tr("translate(0px,-4.3px) scale(.75,1)"), [.22, 0, 0, 1]], [38, tr("translate(0px,0px) scale(1,1)")]]],
  light: ["needle", [[0, tr("rotate(0deg)"), [.45, 0, .6, 1]], [10, tr("rotate(-96deg)"), [.2, 0, .1, 1]], [32, tr("rotate(2.5deg)"), [.4, 0, .4, 1]], [43, tr("rotate(0deg)")]]],
  kept: ["tile", [[0, tr("translate(0px,0px) scale(1)"), [.5, 0, .7, 1]], [8, tr("translate(1.7px,1.7px) scale(.78)"), [.22, 0, 0, 1]], [30, tr("translate(-.25px,-.25px) scale(1.03)"), [.4, 0, .4, 1]], [40, tr("translate(0px,0px) scale(1)")]]],
  lyrics: ["bubble", [[0, tr("translate(0px,0px)"), [.3, 0, .2, 1]], [12, tr("translate(0px,-1.3px)")], [20, tr("translate(0px,-1.3px)"), [.45, 0, .2, 1]], [42, tr("translate(0px,0px)")]]],
};

function iconMove(svg: SVGElement): void {
  if (reduced() || [...svg.querySelectorAll("[data-ip]")].some(running)) return;
  const id = svg.dataset.icon ?? "", def = ICONS[id];
  if (!def) return;
  play(svg.querySelector(`[data-ip="${def[0]}"]`), def[1]);
}

function arrowDrop(glyph: SVGElement): void {
  if (reduced()) return;
  const arrow = glyph.querySelector(".dl-arrow-part");
  if (!arrow || running(arrow)) return;
  play(arrow, [
    [0, { ...tr("translate(0px,0px)"), opacity: 1 }, [.55, 0, .9, .55]],
    [13, { ...tr("translate(0px,15px)"), opacity: 1 }, "step-end"],
    [14, { ...tr("translate(0px,-3.5px)"), opacity: 0 }, [.2, 0, 0, 1]],
    [37, { ...tr("translate(0px,0px)"), opacity: 1 }],
  ]);
  play(glyph.querySelector(".dl-tray-part"), [
    [8, tr("translate(0px,0px)"), [.4, 0, .3, 1]],
    [14, tr("translate(0px,.9px)"), [.3, 0, .1, 1]],
    [32, tr("translate(0px,0px)")],
  ]);
}

export function bindMoves(onStart?: (fn: () => void) => void): void {
  const mark = document.querySelector<HTMLElement>("[data-site-bar] [data-trivane]");
  if (mark) {
    requestAnimationFrame(() => requestAnimationFrame(() => markIntro(mark)));
    onStart?.(() => markPlay(mark));
  }
  let moved = false;
  addEventListener("scroll", () => (moved = true), { once: true, passive: true });
  for (const svg of document.querySelectorAll<SVGElement>("[data-site-bar] svg[data-icon]")) {
    const link = svg.closest("a");
    if (!link) continue;
    link.addEventListener("pointerenter", (e) => e.pointerType === "mouse" && iconMove(svg));
    new MutationObserver(() => {
      if (!moved || link.getAttribute("aria-current") !== "true" || link.hasAttribute("data-moved")) return;
      link.toggleAttribute("data-moved", true);
      iconMove(svg);
    }).observe(link, { attributes: true, attributeFilter: ["aria-current"] });
  }
  for (const glyph of document.querySelectorAll<SVGElement>("[data-dl-glyph]")) {
    const host = glyph.closest("a, button");
    if (!host) continue;
    host.addEventListener("pointerenter", (e) => (e as PointerEvent).pointerType === "mouse" && arrowDrop(glyph));
    host.addEventListener("pointerdown", () => arrowDrop(glyph));
  }
}
