// The desktop app's window sits a theme switch out: it has its new colours at once, and a still of the
// old ones over it fades away on the page's own clock (Window.astro), which costs no style and no
// painting. Drawn anew on every frame, as the rest of the page is, the app alone took two thirds of
// one. A playing song goes on in both. Whatever else happens on the way (a press, a key, a scroll)
// ends it there: without its own theme the window has the page's colours, which have been on the same
// way all along.

export function bindWindowFade(): void {
  const root = document.documentElement;
  const win = document.querySelector<HTMLElement>("[data-window]")!;
  const live = win.firstElementChild as HTMLElement;
  /** The app's elements, and after them the still's, in the same order. */
  let all: Element[] = [];
  const copies: Animation[] = [];
  const twin = (el: EventTarget | null) => all[all.indexOf(el as Element) + all.length / 2];
  const end = () => {
    seen.disconnect();
    // Removing the still leaves its scripted animations running, even the infinite ones.
    for (const copy of copies) copy.cancel();
    copies.length = all.length = 0;
    live.nextSibling?.remove();
    delete win.dataset.theme;
  };
  const seen = new MutationObserver((changes) => {
    for (const change of changes) {
      const el = change.target as Element, name = change.attributeName, to = twin(el);
      if (name) to.toggleAttribute(name, el.hasAttribute(name)) && to.setAttribute(name, el.getAttribute(name)!);
      else if (el.children.length) return end();
      else to.textContent = el.textContent;
    }
  });
  /** The still is drawn as the button goes down, before that is a press, and too faint to see until the switch.
   *  (Not of a window out of view, in the tray or changing shape, nor half-way through a switch.) */
  const press = (event: Event) => {
    // (The still's own lists, put where the app's are.)
    if (live.nextSibling?.contains(event.target as Node)) return;
    end();
    if (
      !(event.target as Element).closest?.("[data-theme-toggle]") ||
      (event instanceof KeyboardEvent && event.key !== "Enter" && event.key !== " ") ||
      document.querySelector(".theme-fade, [data-morph], [data-minimised], [data-window] [data-away]")
    ) return;
    const still = live.cloneNode(true) as HTMLElement;
    still.inert = true;
    still.dataset.theme = root.dataset.theme;
    still.onanimationend = end;
    win.append(still);
    all = [...win.querySelectorAll("*")];
    // The page can be partway down and a shelf partway across. The copy
    // must appear there immediately, even when the shelf scrolls smoothly.
    for (const el of live.querySelectorAll("*")) {
      const { scrollLeft: left, scrollTop: top } = el;
      if (left || top) twin(el).scrollTo({ left, top, behavior: "instant" });
    }
    // What moves in the app is where it is in the still too.
    for (const a of live.getAnimations({ subtree: true })) {
      const effect = new KeyframeEffect(a.effect as KeyframeEffect);
      effect.target = twin(effect.target);
      const copy = new Animation(effect);
      copy.startTime = a.startTime;
      copies.push(copy);
    }
    seen.observe(live, { subtree: true, childList: true, attributes: true });
  };
  for (const type of ["scroll", "pointerdown", "keydown"]) addEventListener(type, press, true);
  addEventListener("themechange", () => {
    if (live.nextSibling && !win.dataset.theme) win.dataset.theme = root.dataset.theme;
    else end();
  });
  addEventListener("transitionend", ({ target }) => target === root && end());
}
