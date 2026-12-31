// The first screen's two handwritten notes, on a desktop (src/scripts/desk.ts): placed over the
// composition first.ts has laid out, whenever it is laid out again.

import { onFirst } from "./first";
import { hideNote, showNoteAt } from "./notes";

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

type Pt = { x: number; y: number };

/**
 * Draws a note's free arrow (Note.astro `free`): a pen stroke from `from` to `to` (viewport
 * px), bowed `bow` px to one side of the straight line (negative: the other side), with its
 * head at `to`. It is written in with the words (the same pen reveal).
 */
function penArrow(note: HTMLElement, from: Pt, to: Pt, bow: number): void {
  const path = note.querySelector<SVGPathElement>("svg.free path");
  if (!path) return;
  const o = note.getBoundingClientRect();
  const a = { x: from.x - o.left, y: from.y - o.top };
  const b = { x: to.x - o.left, y: to.y - o.top };
  const dx = b.x - a.x;
  const dy = b.y - a.y;
  const len = Math.hypot(dx, dy) || 1;
  const n = { x: -dy / len, y: dx / len };
  const c1 = { x: a.x + dx * 0.3 + n.x * bow, y: a.y + dy * 0.3 + n.y * bow };
  const c2 = { x: a.x + dx * 0.78 + n.x * bow * 0.55, y: a.y + dy * 0.78 + n.y * bow * 0.55 };
  // The head: two short strokes back from the point, along the curve's last direction.
  const tl = Math.hypot(b.x - c2.x, b.y - c2.y) || 1;
  const u = { x: (b.x - c2.x) / tl, y: (b.y - c2.y) / tl };
  const size = Math.min(14, Math.max(8, len * 0.12)) * (parseFloat(getComputedStyle(note).fontSize) / 30);
  const turn = (ang: number) => ({ x: b.x - size * (u.x * Math.cos(ang) - u.y * Math.sin(ang)), y: b.y - size * (u.y * Math.cos(ang) + u.x * Math.sin(ang)) });
  const h1 = turn(0.5);
  const h2 = turn(-0.5);
  const f = (p: Pt) => `${p.x.toFixed(1)} ${p.y.toFixed(1)}`;
  path.setAttribute("d", `M${f(a)} C${f(c1)}, ${f(c2)}, ${f(b)} M${f(h1)} L${f(b)} L${f(h2)}`);
}

export function startFirstNotes(): void {
  const first = document.querySelector<HTMLElement>("[data-first]");
  if (!first) return;
  const lines = [...first.querySelectorAll<HTMLElement>("[data-head] .line")];
  const col = first.querySelector<HTMLElement>("[data-col]")!;
  const noteWin = first.querySelector<HTMLElement>("[data-note='screenshot']");
  const noteShelf = first.querySelector<HTMLElement>("[data-note='sleeves']");

  /** The hand's size for the first screen's two notes, from the window's laid-out width: about
   *  36 px for the smallest desktop composition, 40 px at 1440 x 900, 50 px at the widest
   *  frame (beside a 92 px headline: an aside, not a second headline). */
  const PEN = [
    [526, 36],
    [804, 40],
    [1155, 42],
    [1295, 50],
  ] as const;
  const penFor = (w: number) => {
    if (w <= PEN[0][0]) return PEN[0][1];
    for (let i = 1; i < PEN.length; i++) {
      const [w1, s1] = PEN[i];
      const [w0, s0] = PEN[i - 1];
      if (w <= w1) return s0 + ((w - w0) / (w1 - w0)) * (s1 - s0);
    }
    return PEN[PEN.length - 1][1];
  };

  /** The notes, in free ground, each with its arrow drawn to the window. "not a screenshot"
   *  over the window's top, right of the headline, its first word underlined. "drop one on
   *  the player" where there is room: in the ground between the credit line and the sleeves,
   *  its arrow a shallow arc across to the window's left edge; else under the window's
   *  lower left beside the sleeves, its arrow rising into it; else on two lines in the gap
   *  between the sleeves and the window. Hidden where none is free (showNoteAt: never on the
   *  words, the sleeves, the window or the bar, never off the screen). */
  onFirst((p) => {
    if (!p) {
      if (noteWin) hideNote(noteWin);
      if (noteShelf) hideNote(noteShelf);
      return;
    }
    // Notes are translated inside the app frame, even when it is below the fold.
    const top = first.getBoundingClientRect().top;
    const l1 = lines[0].getBoundingClientRect();
    const colBox = col.getBoundingClientRect();
    const words = [l1, lines[1].getBoundingClientRect(), colBox];
    const [win, sh] = [p.win, p.shelf].map(({ x, y, w, h }) => ({ left: x, top: y + top, right: x + w, bottom: y + h + top }));
    const fs = Math.round(penFor(p.win.w));
    const size = (n: HTMLElement, wrap = false) => {
      n.style.fontSize = `${fs}px`;
      n.classList.toggle("wrap", wrap);
      const r = wordsOf(n);
      return { w: r.width, h: r.height };
    };
    // (Each arrow stops just short of the window: the window is drawn over the notes.)
    const wordsOf = (n: HTMLElement) => n.querySelector(":scope > span")!.getBoundingClientRect();

    if (noteWin) {
      const { w, h } = size(noteWin);
      // Clear of the headline, a little off the title bar, never flush with the window's edge.
      const y = win.top - h - fs * 0.95;
      const ww = win.right - win.left;
      const right = win.right - fs * 1.2 - w;
      // Right of the headline over the window's middle; else further right; else centred over
      // the window (a tall room, the headline above).
      const xs = [Math.max(l1.right + fs, win.left + ww * 0.48), win.left + ww * 0.6, win.left + (ww - w) / 2];
      if (p.kind === "tall") xs.unshift(colBox.right + (sh.left - colBox.right - w) / 2);
      if (!xs.some((x) => x <= right && showNoteAt(noteWin, x, y, [...words, win, sh], top))) hideNote(noteWin);
      else {
        const r = wordsOf(noteWin);
        // Just over the window (a tall room): a short stroke down; else a longer curve.
        const near = win.top - r.bottom < fs * 1.5;
        const tx = Math.min(r.right + fs * (near ? 0.7 : 1.5), win.right - fs * 0.8);
        penArrow(noteWin, { x: r.right + fs * 0.25, y: r.top + r.height * 0.55 }, { x: tx, y: win.top - fs * 0.12 }, -fs * 0.55);
      }
    }

    if (noteShelf && p.shelf.off) hideNote(noteShelf);
    else if (noteShelf) {
      // (Clear of the other note too.)
      const other = noteWin?.hasAttribute("data-on") ? wordsOf(noteWin) : null;
      const avoid = [...words, sh, win, ...(other ? [other] : [])];
      let placed = false;
      // 1. Above the sleeves, in the ground under the credit line (optically nearer the sleeves).
      {
        const { w, h } = size(noteShelf);
        const gap = sh.top - colBox.bottom;
        if (gap >= h + fs * 0.9) {
          // Over the middle of the sleeves, or as far left of it as its arrow needs.
          const x = Math.max(sh.left, Math.min((sh.left + sh.right - w) / 2, win.left - fs * 1.5 - w));
          const y = colBox.bottom + (gap - h) * 0.6;
          if (x + w + fs * 1.5 <= win.left + 0.5 && showNoteAt(noteShelf, x, y, avoid, top)) {
            const r = wordsOf(noteShelf);
            // A shallow arc across to the window, its head pointing at the window (not down).
            const from = { x: r.right + fs * 0.3, y: r.top + r.height * 0.55 };
            const to = { x: win.left - fs * 0.15, y: clamp(from.y + fs * 0.3, win.top + fs, win.bottom - fs) };
            penArrow(noteShelf, from, to, -fs * 0.28);
            placed = true;
          }
        }
      }
      // 2. Under the window's lower left, beside the sleeves; the arrow rises into it.
      if (!placed) {
        const { w, h } = size(noteShelf);
        const x = sh.right + fs * 0.7;
        const row = (sh.bottom - sh.top) / 2;
        const y = Math.max(win.bottom + fs * 1.4, sh.bottom - row / 2 - h / 2);
        if (x + w < document.documentElement.clientWidth - 8 && y + h < top + innerHeight - 8 && showNoteAt(noteShelf, x, y, avoid, top)) {
          const r = wordsOf(noteShelf);
          const from = { x: r.left + r.width * 0.32, y: r.top - fs * 0.12 };
          penArrow(noteShelf, from, { x: from.x + fs * 0.7, y: win.bottom + fs * 0.15 }, fs * 0.35);
          placed = true;
        }
      }
      // 3. On two lines in the gap between the sleeves and the window.
      if (!placed) {
        const { w, h } = size(noteShelf, true);
        const x = win.left - w - fs * 1.4;
        const row = (sh.bottom - sh.top) / 2;
        const y = sh.bottom - row / 2 - h / 2;
        if (x > sh.right + fs * 0.4 && showNoteAt(noteShelf, x, y, avoid, top)) {
          const r = wordsOf(noteShelf);
          penArrow(noteShelf, { x: r.right + fs * 0.2, y: r.top + r.height * 0.4 }, { x: win.left - fs * 0.15, y: r.top - fs * 0.2 }, -fs * 0.6);
          placed = true;
        }
      }
      // 4. A tall room (the window under the words and the sleeves): on two lines left of the
      //    sleeves, the arrow down into the window.
      if (!placed) {
        const { w, h } = size(noteShelf, true);
        const x = sh.left - w - fs;
        // Above "not a screenshot" where that sits in the same gap.
        const y = Math.min(sh.bottom - h, other ? other.top - fs * 0.7 - h : Infinity);
        if (win.top > sh.bottom && x > colBox.right + fs * 0.4 && showNoteAt(noteShelf, x, y, avoid, top)) {
          const r = wordsOf(noteShelf);
          const from = { x: r.right + fs * 0.1, y: r.bottom - fs * 0.2 };
          // Stacked over "not a screenshot" in the same gap, the two share this one arrow (two
          // heads landing side by side read as a slip of the pen).
          const shared = !!other && other.right > r.left && other.left < from.x + fs * 2;
          if (shared) noteWin!.querySelector("svg.free path")?.setAttribute("d", "M0 0");
          const tx = Math.max(from.x + fs * 0.6, (other?.right ?? 0) + fs * (shared ? 1 : 2));
          penArrow(noteShelf, from, { x: tx, y: win.top - fs * 0.15 }, -fs * 0.35);
          placed = true;
        }
      }
      if (!placed) {
        noteShelf.classList.remove("wrap");
        hideNote(noteShelf);
      }
    }
  });
}
