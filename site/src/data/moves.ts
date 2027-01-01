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

const ms = (frames: number) => (frames * 1000) / 60;
const bez = (e?: [number, number, number, number] | string) =>
  !e ? "linear" : typeof e === "string" ? e : `cubic-bezier(${e.join(",")})`;

type Step = [at: number, v: Keyframe, ease?: [number, number, number, number] | string];
const tr = (t: string) => ({ transform: t });


// Only the target depends on the page. Resolve the 60 fps timeline once at build time.
export type Move = [string, Keyframe[], KeyframeAnimationOptions];
function move(target: string, steps: Step[]): Move {
  const start = steps[0][0], span = steps.at(-1)![0] - start;
  return [
    target,
    steps.map(([at, v, e]) => ({ ...v, offset: (at - start) / span, easing: bez(e) })),
    { duration: ms(span), delay: ms(start), fill: "backwards" },
  ];
}

const ICONS: Record<string, [string, Step[]]> = {
  app: ["titlebar", [[0, tr("translate(0px,0px) scale(1,1)"), [.5, 0, .7, 1]], [7, tr("translate(0px,-4.3px) scale(.75,1)"), [.22, 0, 0, 1]], [38, tr("translate(0px,0px) scale(1,1)")]]],
  light: ["needle", [[0, tr("rotate(0deg)"), [.45, 0, .6, 1]], [10, tr("rotate(-96deg)"), [.2, 0, .1, 1]], [32, tr("rotate(2.5deg)"), [.4, 0, .4, 1]], [43, tr("rotate(0deg)")]]],
  kept: ["tile", [[0, tr("translate(0px,0px) scale(1)"), [.5, 0, .7, 1]], [8, tr("translate(1.7px,1.7px) scale(.78)"), [.22, 0, 0, 1]], [30, tr("translate(-.25px,-.25px) scale(1.03)"), [.4, 0, .4, 1]], [40, tr("translate(0px,0px) scale(1)")]]],
  lyrics: ["bubble", [[0, tr("translate(0px,0px)"), [.3, 0, .2, 1]], [12, tr("translate(0px,-1.3px)")], [20, tr("translate(0px,-1.3px)"), [.45, 0, .2, 1]], [42, tr("translate(0px,0px)")]]],
};

const intro: Move[] = [];
["t1", "t2", "t3"].forEach((id, i) => {
  const el = `[data-tv="${id}"]`, f = i * 6;
  intro.push(move(el, [[f, { opacity: 0 }, [.2, 0, .6, 1]], [f + 6, { opacity: 1 }]]));
  intro.push(move(el, [[f, { rotate: "-44deg" }, [.33, 0, .1, 1]], [f + 26, { rotate: "0deg" }]]));
  intro.push(move(el, [[f, { scale: "0.82" }, [.22, 0, .12, 1]], [f + 22, { scale: "1" }]]));
});
for (const id of ["play", "ring"]) {
  const el = `[data-tv="${id}"]`;
  intro.push(move(el, [[24, { opacity: 0 }, [.2, 0, .6, 1]], [31, { opacity: 1 }]]));
  intro.push(move(el, [[24, { translate: "-3.9% 0" }, [.2, 0, 0, 1]], [44, { translate: "0 0" }]]));
  intro.push(move(el, [[24, { scale: "0.4" }, [.25, 0, .25, 1]], [38, { scale: "1.012" }, [.45, 0, .4, 1]], [50, { scale: "1" }]]));
}

const start: Move[] = [];
for (const id of ["play", "ring"]) {
  start.push(move(`[data-tv="${id}"]`, [
    [0, { scale: "1" }, [.4, 0, .6, 1]],
    [6, { scale: "0.84" }, [.2, 0, .1, 1]],
    [20, { scale: "1.01" }, [.45, 0, .4, 1]],
    [30, { scale: "1" }],
  ]));
}
["t1", "t2", "t3"].forEach((id, i) => {
  start.push(move(`[data-tv="${id}"]`, [
    [2 + 2 * i, { rotate: "0deg" }, [.3, 0, .2, 1]],
    [13 + 2 * i, { rotate: "12deg" }, [.45, 0, .3, 1]],
    [32, { rotate: "0deg" }],
  ]));
});

const download = [
  move(".dl-arrow-part", [
    [0, { ...tr("translate(0px,0px)"), opacity: 1 }, [.55, 0, .9, .55]],
    [13, { ...tr("translate(0px,15px)"), opacity: 1 }, "step-end"],
    [14, { ...tr("translate(0px,-3.5px)"), opacity: 0 }, [.2, 0, 0, 1]],
    [37, { ...tr("translate(0px,0px)"), opacity: 1 }],
  ]),
  move(".dl-tray-part", [
    [8, tr("translate(0px,0px)"), [.4, 0, .3, 1]],
    [14, tr("translate(0px,.9px)"), [.3, 0, .1, 1]],
    [32, tr("translate(0px,0px)")],
  ]),
];

export const moves: Record<string, Move[]> = { intro, start, download };
for (const [id, [part, steps]] of Object.entries(ICONS)) moves[id] = [move(`[data-ip="${part}"]`, steps)];
