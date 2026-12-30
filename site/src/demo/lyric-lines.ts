// A song's synced lines as buttons in a list, and which of them is sung now: one module for
// the replica's lyrics (and its side panel) and the lyric card. Each line
// is a button that seeks to it (its time in data-at); its state is "past", "current" or "next".

import type { Song } from "../data/songs";

/** The song's lines as list items, each holding its button, all "next" to start with. */
export function lineItems(song: Song, className: string): HTMLLIElement[] {
  return song.lyrics.map((l, i) => {
    const li = document.createElement("li");
    const b = document.createElement("button");
    b.type = "button";
    b.className = className;
    b.tabIndex = i ? -1 : 0;
    b.dataset.at = String(l.atMs);
    b.dataset.state = "next";
    b.dataset.d = "0";
    const jp = document.createElement("span");
    jp.className = "jp";
    jp.lang = song.lyricsLang;
    jp.textContent = l.line;
    b.append(jp);
    if (l.ro) {
      const ro = document.createElement("span");
      ro.className = "ro";
      ro.textContent = l.ro;
      b.append(" ", ro);
    }
    li.append(b);
    return li;
  });
}

/** How far line `i` is from the one sung (`index`), for the lyrics' depth blur: 0 to 3, three
 *  and more alike, 0 for every line before the first is sung (lyrics.slint `distance`). */
export const lineDistance = (i: number, index: number): number => (index < 0 ? 0 : Math.min(3, Math.abs(i - index)));

/** Marks line `index` the current one in `list` (one button per line), the ones before
 *  it past, the rest next, each with its distance from it (data-d); the current one is
 *  aria-current. -1: none sung yet. */
export function markLines(list: HTMLElement, index: number): void {
  const browsing = list.contains(document.activeElement);
  list.querySelectorAll("button").forEach((b, i) => {
    const tab = i === Math.max(0, index) ? 0 : -1;
    if (!browsing && b.tabIndex !== tab) b.tabIndex = tab;
    const state = i < index ? "past" : i === index ? "current" : "next";
    const distance = String(lineDistance(i, index));
    if (b.dataset.state !== state) b.dataset.state = state;
    if (b.dataset.d !== distance) b.dataset.d = distance;
    if (i === index) b.setAttribute("aria-current", "true");
    else b.removeAttribute("aria-current");
  });
}

/** One Tab stop per view. While reading, keep it on the chosen line even as the song advances.
 *  On leaving, the next visit starts at the line sung (or the first during the intro). */
export function lineKeys(list: HTMLElement, leave?: () => void): void {
  const stop = (button: HTMLElement) => {
    const old = list.querySelector<HTMLElement>('[tabindex="0"]');
    if (old) old.tabIndex = -1;
    button.tabIndex = 0;
  };
  list.addEventListener("focusin", (e) => stop(e.target as HTMLElement));
  list.addEventListener("focusout", (e) => {
    if (list.contains(e.relatedTarget as Node | null)) return;
    const line = list.querySelector<HTMLElement>("[aria-current]") ?? list.querySelector("button");
    if (line) stop(line);
    leave?.();
  });
  list.addEventListener("keydown", (e) => {
    if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || e.isComposing) return;
    const buttons = [...list.querySelectorAll("button")];
    const i = buttons.indexOf(e.target as HTMLButtonElement);
    const next = { ArrowUp: i - 1, ArrowDown: i + 1, Home: 0, End: buttons.length - 1 }[e.key];
    if (typeof next !== "number") return;
    e.preventDefault();
    buttons[next]?.focus({ preventScroll: !!leave });
  });
}
