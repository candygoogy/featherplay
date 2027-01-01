import type { Move } from "../data/moves";

export function bindMoves(onStart?: (fn: () => void) => void): void {
  const mark = document.querySelector<HTMLElement>("[data-site-bar] [data-trivane]");
  const data = document.querySelector<HTMLTemplateElement>("template[data-moves]");
  if (!data) return;
  const moves: Record<string, Move[]> = JSON.parse(data.content.textContent!);
  const reduced = matchMedia("(prefers-reduced-motion: reduce)");
  const last = new WeakMap<Element, Animation>();
  function play(root: Element, id: string) {
    if (reduced.matches || !moves[id]) return;
    const tracks = moves[id].map(([sel, keys, timing]) => ({ el: root.querySelector(sel)!, keys, timing }));
    const current = last.get(tracks[0].el);
    if (current?.playState === "running" || current?.pending) return;
    for (const { el, keys, timing } of tracks) last.set(el, el.animate(keys, timing));
  }

  if (mark) {
    requestAnimationFrame(() => requestAnimationFrame(() => play(mark, "intro")));
    onStart?.(() => play(mark, "start"));
  }
  let moved = false;
  addEventListener("scroll", () => (moved = true), { once: true, passive: true });
  for (const svg of document.querySelectorAll<SVGElement>("[data-site-bar] svg[data-icon]")) {
    const link = svg.closest("a");
    if (!link) continue;
    link.addEventListener("pointerenter", (e) => e.pointerType === "mouse" && play(svg, svg.dataset.icon!));
    new MutationObserver(() => {
      if (!moved || link.getAttribute("aria-current") !== "true" || link.hasAttribute("data-moved")) return;
      link.toggleAttribute("data-moved", true);
      play(svg, svg.dataset.icon!);
    }).observe(link, { attributes: true, attributeFilter: ["aria-current"] });
  }
  for (const glyph of document.querySelectorAll<SVGElement>("[data-dl-glyph]")) {
    const host = glyph.closest("a, button");
    if (!host) continue;
    host.addEventListener("pointerenter", (e) => (e as PointerEvent).pointerType === "mouse" && play(glyph, "download"));
    host.addEventListener("pointerdown", () => play(glyph, "download"));
  }
}
