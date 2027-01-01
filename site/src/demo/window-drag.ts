// The app's window moved by the visitor's hand, on a desktop (src/scripts/desk.ts): dragged by its
// title bar, always wholly in view; pushed on against the screen's side it offers to snap to that
// half, against the top to maximise (the place shows under it; let go there and it takes it), as on
// Windows; a double-click on the title bar maximises and restores it.

import { clampInto } from "./fit";
import type { Side, WindowController } from "./window";

/** The title bar's row, in the app's px (replica.css --top-h). */
const TOP_ROW = 48;
/** How far past the screen's side the pointer pushes the window before it offers to snap. */
const PUSH = 40;
/** The gap round the shown place a snap would take. */
const SNAP_GAP = 8;

export function bindDrag(win: WindowController): void {
  const { el, grip } = win;
  // The title bar is a row of controls over the app (Replica.astro): the window is dragged by the
  // row's free space, whatever lies under it there (the sidebar's top, the page, Now playing's
  // field), as the app answers Windows' hit test (title_bar.rs).
  const replica = el.querySelector<HTMLElement>("[data-replica]")!;
  const snapEl = el.parentElement!.querySelector<HTMLElement>("[data-win-snap]");
  const inRow = (e: MouseEvent) => {
    if ((e.target as Element).closest("button, summary, input, label, a, [role='tab']")) return false;
    const r = replica.getBoundingClientRect();
    const k = r.height / (replica.offsetHeight || 1);
    return e.clientY - r.top < TOP_ROW * k;
  };
  replica.addEventListener("dblclick", (e) => {
    if (inRow(e)) grip.maximise(!win.maximised);
  });

  let from: { px: number; py: number; x: number; y: number; held: boolean } | null = null;
  let aimed: Side | "max" | null = null;
  const aim = (to: Side | "max" | null) => {
    if (to === aimed) return;
    aimed = to;
    if (!snapEl) return;
    if (to) {
      const b = grip.snapBox(to);
      const off = grip.slotOff;
      snapEl.style.width = `${(b.w - 2 * SNAP_GAP).toFixed(1)}px`;
      snapEl.style.height = `${(b.h - 2 * SNAP_GAP).toFixed(1)}px`;
      snapEl.style.translate = `${(b.x + SNAP_GAP - off.x).toFixed(1)}px ${(b.y + SNAP_GAP - off.y).toFixed(1)}px`;
      snapEl.dataset.on = to;
    } else delete snapEl.dataset.on;
  };
  replica.addEventListener("pointerdown", (e) => {
    if (e.button !== 0 || !grip.free || !inRow(e)) return;
    e.preventDefault();
    replica.setPointerCapture(e.pointerId);
    grip.take();
    // A maximised or snapped window stays as it is until the pointer moves (a press alone,
    // or the first of a double-click, isn't a drag).
    from = { px: e.clientX, py: e.clientY, ...grip.offset, held: grip.held };
    el.setAttribute("data-dragging", "");
  });
  let frame = 0;
  replica.addEventListener("pointermove", (e) => {
    // The story took the window over (the page scrolled under the drag): it draws it now.
    if (!from || grip.driven) return;
    if (from.held) {
      if (Math.hypot(e.clientX - from.px, e.clientY - from.py) < 4) return;
      // It comes back to its size under the pointer, as Windows does.
      const f = win.frame;
      const { home } = win;
      const x = e.clientX - el.closest("[data-pin]")!.getBoundingClientRect().left;
      const k = (x - f.x) / (f.w * f.s);
      grip.loose();
      grip.offset = { x: x - k * home.w * home.s - home.x, y: f.y - home.y };
      grip.draw(true);
      from = { px: e.clientX, py: e.clientY, ...grip.offset, held: false };
    }
    const want = { x: from.x + e.clientX - from.px, y: from.y + e.clientY - from.py };
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(() => {
      const { home } = win;
      const raw = { x: home.x + want.x, y: home.y + want.y };
      const at = clampInto({ ...raw, w: home.w * home.s, h: home.h * home.s }, grip.viewportBox());
      grip.offset = { x: at.x - home.x, y: at.y - home.y };
      grip.draw();
      aim(at.y - raw.y > PUSH ? "max" : at.x - raw.x > PUSH ? "left" : raw.x - at.x > PUSH ? "right" : null);
    });
  });
  /** The drag ends: let go, the window takes the place it was offered; taken away (by the
   *  story, a cancelled pointer), it stays where it is. */
  const end = (letGo = false) => {
    if (!from) return;
    cancelAnimationFrame(frame);
    from = null;
    el.removeAttribute("data-dragging");
    const to = aimed;
    aim(null);
    if (!letGo || !to) return;
    if (to === "max") grip.maximise(true);
    else grip.snapTo(to);
  };
  replica.addEventListener("pointerup", () => end(true));
  replica.addEventListener("pointercancel", () => end());
  grip.taken = () => end();
}
