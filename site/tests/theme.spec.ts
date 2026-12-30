import { expect, test, type Page } from "@playwright/test";
import { laidOut } from "./helpers";

const theme = (page: import("@playwright/test").Page) =>
  page.locator("html").getAttribute("data-theme");

test("defaults to dark when the system has no preference", async ({ page }) => {
  // Chromium reports an emulated "no-preference" as light, so a browser that states no
  // preference is modelled directly: neither scheme query matches.
  await page.addInitScript(() => {
    const real = window.matchMedia.bind(window);
    window.matchMedia = (q: string) => {
      const m = real(q);
      if (!q.includes("prefers-color-scheme")) return m;
      return {
        matches: false,
        media: q,
        addEventListener: m.addEventListener.bind(m),
        removeEventListener: m.removeEventListener.bind(m),
      } as unknown as MediaQueryList;
    };
  });
  await page.goto("/");
  expect(await theme(page)).toBe("dark");
});

test("follows prefers-color-scheme: light", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "light" });
  await page.goto("/");
  expect(await theme(page)).toBe("light");
});

test("the toggle persists across reloads", async ({ page }) => {
  await page.goto("/");
  expect(await theme(page)).toBe("dark");
  await page.getByRole("button", { name: "Theme: auto. Switch to light" }).click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  expect(await page.evaluate(() => localStorage.getItem("fp-theme"))).toBe("light");
  await page.reload();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await expect(page.getByRole("button", { name: "Theme: light. Switch to dark" })).toBeVisible();
});

// One button, three choices: auto (the system's), light and dark. Its icon is the choice made (a half
// filled circle, the sun, the moon), its name and tooltip say it and what a press does.
const toggle = "[data-site-bar] [data-theme-toggle]";
const mode = (page: import("@playwright/test").Page) =>
  page.locator(toggle).evaluate((b) => {
    const o = (s: string) => Number(getComputedStyle(b.querySelector(s)!).opacity);
    return {
      name: b.getAttribute("aria-label"),
      stored: localStorage.getItem("fp-theme"),
      theme: document.documentElement.dataset.theme,
      icons: { auto: o(".auto"), sun: o(".sun"), moon: o(".moon") },
    };
  });

/** What the bar's tooltip says once the pointer rests on the toggle (src/scripts/bar.ts). */
async function tip(page: import("@playwright/test").Page) {
  await page.mouse.move(5, 500);
  await expect(page.locator("[data-bar-tip]")).not.toHaveAttribute("data-on", /.*/);
  await page.waitForTimeout(600);
  await page.locator(toggle).hover();
  await expect(page.locator("[data-bar-tip]")).toHaveAttribute("data-on", "");
  return page.locator("[data-bar-tip]").textContent();
}

test("the button goes from auto to light, dark and back to auto, and says each", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "dark" });
  await page.goto("/");
  await page.waitForTimeout(400);
  const steps = [
    { name: "Theme: auto. Switch to light", stored: null, theme: "dark", icons: { auto: 1, sun: 0, moon: 0 } },
    { name: "Theme: light. Switch to dark", stored: "light", theme: "light", icons: { auto: 0, sun: 1, moon: 0 } },
    { name: "Theme: dark. Switch to auto", stored: "dark", theme: "dark", icons: { auto: 0, sun: 0, moon: 1 } },
    { name: "Theme: auto. Switch to light", stored: null, theme: "dark", icons: { auto: 1, sun: 0, moon: 0 } },
  ];
  for (const [i, step] of steps.entries()) {
    if (i) await page.locator(toggle).click();
    await expect.poll(() => mode(page)).toEqual(step);
    // The tooltip says the same as the name.
    expect(await tip(page)).toBe(step.name);
  }
  // The choice is remembered over a reload.
  await page.locator(toggle).click();
  await page.reload();
  await expect.poll(() => mode(page)).toEqual(steps[1]);
});

test("the page follows the system live on auto, and keeps a choice until it is auto again", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "dark" });
  await page.goto("/");
  await page.emulateMedia({ colorScheme: "light" });
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await expect(page.locator(toggle)).toHaveAttribute("aria-label", "Theme: auto. Switch to dark");
  expect(await page.evaluate(() => localStorage.getItem("fp-theme"))).toBeNull();
  await page.locator(toggle).click();
  for (const colorScheme of ["dark", "light"] as const) {
    await page.emulateMedia({ colorScheme });
    await page.waitForTimeout(100);
    expect(await theme(page)).toBe("dark");
  }
  await page.locator(toggle).click(); // light, the system's
  await page.locator(toggle).click(); // auto
  await page.emulateMedia({ colorScheme: "dark" });
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
});

test("the tooltip shows on hover and keyboard focus, and Escape puts it away", async ({ page }) => {
  await page.goto("/");
  await page.waitForTimeout(400);
  const tip = page.locator("[data-bar-tip]");
  await expect(tip).not.toHaveAttribute("data-on", /.*/);
  await page.locator(toggle).hover();
  await expect(tip).toHaveAttribute("data-on", "");
  await expect(tip).toHaveText("Theme: auto. Switch to light");
  await page.keyboard.press("Escape");
  await expect(tip).not.toHaveAttribute("data-on", /.*/);
  await page.mouse.move(0, 400);
  await page.locator(toggle).focus();
  await page.keyboard.press("Shift+Tab");
  await page.keyboard.press("Tab");
  await expect(page.locator(toggle)).toBeFocused();
  await expect(tip).toHaveAttribute("data-on", "");
});

for (const [label, viewport] of [
  ["the docked bar", { width: 1440, height: 900 }],
  ["the compact bar", { width: 390, height: 844 }],
] as const) {
  test(`the toggle works as ${label}`, async ({ page }) => {
    await page.setViewportSize(viewport);
    await page.emulateMedia({ colorScheme: "dark" });
    await page.goto("/");
    await page.waitForTimeout(400);
    await page.locator(toggle).click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
    await expect(page.locator(toggle)).toHaveAttribute("aria-label", "Theme: light. Switch to dark");
    // Its tooltip stays inside the window.
    await page.mouse.move(0, viewport.height - 10);
    await page.locator(toggle).hover();
    await expect(page.locator("[data-bar-tip]")).toHaveAttribute("data-on", "");
    const r = await page.locator("[data-bar-tip]").evaluate((el) => el.getBoundingClientRect().toJSON());
    expect(r.left).toBeGreaterThanOrEqual(0);
    expect(r.right).toBeLessThanOrEqual(viewport.width);
  });
}

test("a stored choice ignores the system", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "dark" });
  await page.goto("/");
  await page.evaluate(() => localStorage.setItem("fp-theme", "dark"));
  await page.reload();
  await page.emulateMedia({ colorScheme: "light" });
  await page.waitForTimeout(100);
  expect(await theme(page)).toBe("dark");
});

// The switch eases live, through the colour tokens: every theme colour is a registered
// <color> on :root that transitions (160 ms, ease-out), so every surface, text and edge
// moves together and nothing is snapshotted. No View Transition, no element easing a colour
// on its own clock.
const rgb = (s: string) => (s.match(/[\d.]+/g) ?? []).slice(0, 3).map(Number);
const between = (s: string) => {
  expect(rgb(s)).toHaveLength(3);
  for (const c of rgb(s)) {
    expect(c).toBeGreaterThan(40);
    expect(c).toBeLessThan(230);
  }
};

/** Read the real transitions before the first paint. A late frame can jump straight from
 *  the start to the end of the switch, even when theme.ts never takes its slow-device path.
 *  Seek to the middle in the same task, then let the transitions play from the start. */
async function switchAndWatch(page: import("@playwright/test").Page, trigger: "toggle" | "system" = "toggle") {
  await expect(page.locator("html")).not.toHaveClass(/\bbooting\b/);
  // What was easing before the switch (the bar's button, after a scroll) isn't the switch's.
  await expect.poll(() => page.evaluate(() => document.getAnimations().filter((a) => a instanceof CSSTransition && a.playState === "running").length)).toBe(0);
  const probe = await page.evaluateHandle(() => {
    const root = document.documentElement;
    const button = document.querySelector<HTMLElement>("[data-theme-toggle]")!;
    const opacity = (el: Element) => Number(getComputedStyle(el).opacity);
    const read = () => ({
      bg: getComputedStyle(root).getPropertyValue("--bg").trim(),
      light: Number(getComputedStyle(root).getPropertyValue("--light")),
      sun: opacity(button.querySelector(".sun")!),
      auto: opacity(button.querySelector(".auto")!),
      art: [".only-dark", ".only-light"].map((s) => opacity(document.querySelector("#kept [data-piece=tray] " + s)!)),
    });

    const start = read();
    let vt = 0;
    const real = document.startViewTransition?.bind(document);
    if (real) (document as any).startViewTransition = (cb: any) => (vt++, real(cb));

    // Arm the listener before changing the emulated OS setting: Playwright's next call
    // can arrive after the whole switch has finished.
    const changed = new Promise<void>((resolve) => {
      window.addEventListener("themechange", () => resolve(), { once: true });
    });
    const result = changed.then(async () => {
      const transitions = [...root.getAnimations(), ...button.getAnimations({ subtree: true })]
        .filter((a) => a instanceof CSSTransition && a.playState === "running");
      for (const t of transitions) t.currentTime = 80;
      const mid = read();
      for (const t of transitions) t.currentTime = 0;

      // Watch the live switch too. No element should trail the root colours.
      let elementColour = 0;
      do {
        const colours = document.getAnimations().filter(
          (a) =>
            a instanceof CSSTransition &&
            (a.effect as KeyframeEffect).target !== root &&
            a.playState === "running" &&
            // (One of no length only waits, and eases nothing: the still behind the scene as it leaves.)
            Number(a.effect!.getComputedTiming().activeDuration) > 0 &&
            /color|background|border|shadow|fill|stroke(?!-dash)/.test(a.transitionProperty),
        );
        elementColour = Math.max(elementColour, colours.length);
        await new Promise((resolve) => requestAnimationFrame(resolve));
      } while (transitions.some((t) => t.playState === "running"));
      if (real) document.startViewTransition = real;
      return { vt, start, mid, end: read(), elementColour, theme: root.dataset.theme };
    });
    return { result };
  });
  try {
    if (trigger === "system") await page.emulateMedia({ colorScheme: "light" });
    else await page.locator(toggle).evaluate((b: HTMLElement) => b.click());
    return await probe.evaluate((p) => p.result);
  } finally {
    await probe.dispose();
  }
}

// A slow first switch makes the rest of that visit instant. Start a fresh visit for each
// direction so both midpoints are always checked. The slow-device test covers the next press.
for (const from of ["dark", "light"] as const) {
  test(`the header's toggle eases the page from ${from} with nothing on a clock of its own`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: from });
    await page.goto("/");
    const r = await switchAndWatch(page);
    expect(r.vt).toBe(0);
    expect(r.theme).toBe(from === "dark" ? "light" : "dark");
    expect(r.elementColour).toBe(0);
    between(r.mid.bg);
    expect(r.mid.light).toBeGreaterThan(0.1);
    expect(r.mid.light).toBeLessThan(0.9);
    expect(rgb(r.end.bg)).toEqual(from === "dark" ? [255, 255, 255] : [15, 15, 15]);
  });
}

test("the download outline and media controls follow the theme colours", async ({ page }) => {
  await page.goto("/#download");
  for (const id of ["download", "kept"]) {
    await page.locator("#" + id).evaluate((el) => el.scrollIntoView());
    await page.waitForTimeout(600);
    const change = await switchAndWatch(page);
    expect(change.elementColour, id).toBe(0);
  }
});

test("the header's toggle eases the page and turns its icon over with it", async ({ page }) => {
  await page.goto("/");
  const r = await switchAndWatch(page);
  expect(r.vt).toBe(0);
  between(r.mid.bg);
  // Auto's icon turns away as the sun turns in, with the colours.
  expect(r.mid.auto).toBeGreaterThan(0.05);
  expect(r.mid.auto).toBeLessThan(0.95);
  expect(r.mid.sun).toBeGreaterThan(0.05);
  expect(r.mid.sun).toBeLessThan(0.95);
  expect(r.end).toMatchObject({ sun: 1, auto: 0 });
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
});

test("a system change eases the page too", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "dark" });
  await page.goto("/");
  const r = await switchAndWatch(page, "system");
  between(r.mid.bg);
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
});

test("the art drawn per theme cross-fades with the colours, both copies in one box", async ({ page }) => {
  await page.goto("/#kept");
  await page.locator("#kept [data-piece=tray]").scrollIntoViewIfNeeded();
  const r = await switchAndWatch(page);
  expect(r.start.art).toEqual([1, 0]);
  for (const opacity of r.mid.art) {
    expect(opacity).toBeGreaterThan(0.05);
    expect(opacity).toBeLessThan(0.95);
  }
  expect(r.end.art).toEqual([0, 1]);
  const same = await page.evaluate(() => {
    const a = document.querySelector("#kept [data-piece=tray] .only-dark")!.getBoundingClientRect();
    const b = document.querySelector("#kept [data-piece=tray] .only-light")!.getBoundingClientRect();
    return a.width > 0 && a.x === b.x && a.y === b.y;
  });
  expect(same).toBe(true);
});

// A frame of the switch restyles only what's on screen: the blocks out of view sit it out
// (content-visibility: hidden at their own size, so nothing moves) and come back in the new
// theme afterwards, a block at a time; every block is quiet only while it takes the switch.
test("the blocks out of view sit out the switch at their size and come back in the new theme", async ({ page }) => {
  await page.goto("/");
  // (Until then a section below the screen has an estimated height, and gets its own with the switch.)
  await laidOut(page);
  const r = await page.evaluate(async () => {
    const blocks = [...document.querySelectorAll<HTMLElement>("body > header, main > *, body > footer")];
    const height = document.documentElement.scrollHeight;
    const footer = document.querySelector<HTMLElement>("body > footer")!;
    document.querySelector<HTMLElement>("[data-theme-toggle]")!.click();
    const during = {
      height: document.documentElement.scrollHeight,
      footer: getComputedStyle(footer).contentVisibility,
      hero: getComputedStyle(document.querySelector("[data-opening]")!).contentVisibility,
      quiet: blocks.every((b) => b.classList.contains("theme-quiet")),
    };
    // Until the last block is back (one a frame, after the switch's own time).
    const waiting = () => blocks.some((b) => b.classList.contains("theme-quiet") || b.style.contentVisibility);
    for (let i = 0; i < 100 && waiting(); i++) await new Promise((r) => setTimeout(r, 100));
    await new Promise((r) => setTimeout(r, 200));
    return {
      height,
      during,
      after: {
        height: document.documentElement.scrollHeight,
        inline: blocks.filter((b) => b.style.contentVisibility || b.style.containIntrinsicSize || b.style.padding).length,
        quiet: blocks.filter((b) => b.classList.contains("theme-quiet")).length,
        faq: getComputedStyle(document.querySelector("#questions")!).getPropertyValue("--bg").trim(),
      },
    };
  });
  expect(r.during.footer).toBe("hidden");
  expect(r.during.hero).toBe("visible");
  expect(r.during.quiet).toBe(true);
  expect(r.during.height).toBe(r.height);
  expect(r.after).toEqual({ height: r.height, inline: 0, quiet: 0, faq: "rgb(255, 255, 255)" });
});

test("without content-visibility the switch leaves offscreen boxes alone", async ({ page }) => {
  await page.addInitScript(() => {
    const supports = CSS.supports.bind(CSS);
    CSS.supports = (property: string, value?: string) =>
      property.includes("content-visibility") ? false : value === undefined ? supports(property) : supports(property, value);
  });
  await page.goto("/#download");
  await laidOut(page);
  const result = await page.evaluate(() => {
    const root = document.documentElement;
    const boxes = [...document.querySelectorAll<HTMLElement>("main > *, body > footer, .lyrics li, .lc-view li")];
    const sizes = () => boxes.map((b) => [b.style.padding, b.style.containIntrinsicSize, b.style.contentVisibility]);
    const before = sizes();
    document.querySelector<HTMLElement>("[data-theme-toggle]")!.click();
    return { theme: root.dataset.theme, before, during: sizes() };
  });
  expect(result.theme).toBe("light");
  expect(result.during).toEqual(result.before);
});

// A device too slow for the eased switch (its frames near the hero run long) gets the new
// theme at once instead: every token to its end, the art's cross-fades done, and later
// switches in the visit are instant from the start (sessionStorage).
/** Clicks `selector` and records the ground's colour on each frame for ~600 ms, and for eight
 *  frames at least: held up, the browser may draw no more than one in that time. */
async function switchFrames(page: import("@playwright/test").Page, selector: string) {
  return page.evaluate(async (selector) => {
    const root = document.documentElement;
    const start = getComputedStyle(root).getPropertyValue("--bg").trim();
    document.querySelector<HTMLElement>(selector)!.click();
    const t0 = performance.now();
    const bgs: string[] = [];
    while (performance.now() - t0 < 600 || bgs.length < 8) {
      await new Promise((r) => requestAnimationFrame(r));
      bgs.push(getComputedStyle(root).getPropertyValue("--bg").trim());
    }
    const end = bgs.at(-1)!;
    return {
      start,
      end,
      // The frames that showed a colour between the two themes.
      between: bgs.filter((c) => c !== start && c !== end).length,
      light: getComputedStyle(root).getPropertyValue("--light").trim(),
      flag: sessionStorage.getItem("fp-theme-instant"),
    };
  }, selector);
}

test("on a slow device the switch ends at once, and the visit's later switches are instant", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "dark" });
  await page.goto("/");
  await page.waitForTimeout(600);
  // The slow device: every frame from here on spends 70 ms in script, so each one runs past
  // FIRST_FRAME and LONG_FRAME (theme.ts) whatever this machine's speed. (A CPU throttle
  // made a device that's only just slow: its frames landed on 33 and 50 ms, at the limits.)
  await page.evaluate(() => {
    const busy = () => {
      const t = performance.now();
      while (performance.now() - t < 70);
      requestAnimationFrame(busy);
    };
    requestAnimationFrame(busy);
  });

  // Near the hero: the first long frame ends it.
  const first = await switchFrames(page, "[data-theme-toggle]");
  expect(first.flag).toBe("1");
  expect(rgb(first.end)).toEqual([255, 255, 255]);
  expect(first.light).toBe("1");
  // The switch ends on its second frame, as the first one runs over FIRST_FRAME (theme.ts):
  // only the first can show a colour between the two.
  expect(first.between).toBeLessThanOrEqual(1);

  // Later switches skip the easing from the first frame, wherever the page is.
  await page.evaluate(() =>
    document.querySelector("body > footer")!.scrollIntoView({ behavior: "instant", block: "center" }),
  );
  await page.waitForTimeout(800);
  const later = await switchFrames(page, "[data-theme-toggle]");
  expect(rgb(later.end)).toEqual([15, 15, 15]);
  expect(later.light).toBe("0");
  expect(later.between).toBe(0);
});

test("one late first frame ends this switch but the next one still eases", async ({ page }) => {
  const start = new Date("2026-01-01T00:00:00Z");
  await page.clock.install({ time: start });
  await page.clock.pauseAt(new Date(start.getTime() + 60_000));
  await page.goto("/#app");
  await page.clock.runFor(400);
  const press = () => page.locator(toggle).evaluate((b: HTMLElement) => {
    b.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
    b.click();
    const fade = document.documentElement.getAnimations().filter((a) => a instanceof CSSTransition);
    // The browser's CSS clock runs independently of the frame times below.
    for (const a of fade) a.pause();
    return fade.length;
  });
  expect(await press()).toBeGreaterThan(0);
  await page.clock.runFor(16);
  await page.clock.fastForward(176);
  await page.clock.runFor(64);
  await expect(page.locator("html")).not.toHaveClass(/\btheme-fade\b/);
  expect(await page.evaluate(() => sessionStorage.getItem("fp-theme-instant"))).toBeNull();
  expect(await press()).toBeGreaterThan(0);
});

test("at full speed the switch eases and nothing is remembered", async ({ page }) => {
  // Give the slow-device detector regular frame timestamps. CSS transitions still run on
  // the browser's own timeline, so check the colours at fixed points on that timeline.
  const start = new Date("2026-01-01T00:00:00Z");
  await page.clock.install({ time: start });
  await page.clock.pauseAt(new Date(start.getTime() + 60_000));
  await page.emulateMedia({ colorScheme: "dark" });
  await page.goto("/");
  await page.clock.runFor(400);
  const samples = await page.evaluate(() => {
    const root = document.documentElement;
    const bg = () => getComputedStyle(root).getPropertyValue("--bg").trim();
    const first = bg();
    document.querySelector<HTMLElement>("[data-theme-toggle]")!.click();
    const t = root.getAnimations().find((a) => a instanceof CSSTransition && a.transitionProperty === "--bg");
    if (!t || t.playState !== "running") throw new Error("The background didn't start easing");
    const colours = [15, 30, 50, 70, 90, 115, 140].map((ms) => {
      t.currentTime = ms;
      return bg();
    });
    t.currentTime = 0;
    return [first, ...colours];
  });
  await page.clock.runFor(400);
  const end = await page.evaluate(async () => {
    const root = document.documentElement;
    await Promise.all(root.getAnimations().map((a) => a.finished));
    return {
      bg: getComputedStyle(root).getPropertyValue("--bg").trim(),
      flag: sessionStorage.getItem("fp-theme-instant"),
    };
  });
  const values = [...samples, end.bg].map((c) => rgb(c)[0]);
  expect(values[0]).toBe(15);
  expect(values.at(-1)).toBe(255);
  for (let i = 1; i < values.length; i++) expect(values[i]).toBeGreaterThan(values[i - 1]);
  expect(end.flag).toBeNull();
});

test("a second press in the middle of the fade ends in the theme pressed last and leaves html clean", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "dark" });
  await page.goto("/#app");
  await laidOut(page);
  await expect(page.locator("html")).not.toHaveClass(/\bbooting\b/);

  const beforeStyle = await page.evaluate(() => document.documentElement.getAttribute("style") ?? "");
  const mid = await page.evaluate(async () => {
    sessionStorage.removeItem("fp-theme-instant");
    const root = document.documentElement;
    const btn = [...document.querySelectorAll<HTMLButtonElement>("[data-theme-toggle]")].find((e) => e.getClientRects().length)!;
    btn.click();
    await new Promise((r) => setTimeout(r, 50));
    const fading = root.classList.contains("theme-fade");
    const first = root.dataset.theme;
    // Second press mid-fade: reverse back to dark.
    btn.click();
    return { fading, first };
  });
  expect(mid).toEqual({ fading: true, first: "light" });

  await expect.poll(() =>
    page.evaluate(() => {
      const root = document.documentElement;
      const busy =
        root.classList.contains("theme-fade") ||
        root.classList.contains("theme-quiet") ||
        document.querySelectorAll(".theme-quiet").length > 0 ||
        [...document.querySelectorAll<HTMLElement>("*")].some((e) => e.style.contentVisibility);
      return {
        busy,
        theme: root.dataset.theme,
        stored: localStorage.getItem("fp-theme"),
        light: getComputedStyle(root).getPropertyValue("--light").trim(),
        bg: getComputedStyle(root).getPropertyValue("--bg").trim(),
        rootStyle: root.getAttribute("style") ?? "",
      };
    }),
  ).toEqual({
    busy: false,
    theme: "dark",
    stored: "dark",
    light: "0",
    bg: "rgb(15, 15, 15)",
    rootStyle: beforeStyle,
  });
  await expect(page.locator(toggle)).toHaveAttribute("aria-label", "Theme: dark. Switch to auto");
});

// ---- The app's window sits the switch out under a still of its old colours (src/scripts/window-fade.ts) ----

/** Presses the toggle at the app and holds the switch half-way: what the window is made of there. A real press is
 *  the pointer going down, then the click. `during` runs in the page once it is held. */
async function atTheWindow(page: Page, during: () => unknown = () => null, before: () => unknown = () => null) {
  await page.goto("/#app");
  await laidOut(page);
  await expect(page.locator("html")).not.toHaveClass(/\bbooting\b/);
  await expect.poll(() => page.evaluate(() => Math.round(document.querySelector("[data-window]")!.getBoundingClientRect().top))).toBeLessThan(400);
  await page.evaluate(before);
  return page.evaluate(async (during) => {
    sessionStorage.removeItem("fp-theme-instant");
    const root = document.documentElement;
    const win = document.querySelector<HTMLElement>("[data-window]")!;
    const button = [...document.querySelectorAll<HTMLButtonElement>("[data-theme-toggle]")].find((e) => e.getClientRects().length)!;
    const ground = (el: Element | undefined) => el && getComputedStyle(el).getPropertyValue("--bg").trim();
    const kids = () => [...win.children] as HTMLElement[];
    button.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
    const down = { bodies: kids().length, opacity: kids()[1] && getComputedStyle(kids()[1]).opacity, pinned: win.dataset.theme };
    // The page's fade and the still's, held together, and each frame 16 ms after the last as far as the
    // page can tell, for as long as it's open: a slow machine's frames say nothing here. (They end the
    // switch early, with the colours it was going to. That has tests of its own above.)
    const real = requestAnimationFrame;
    let at = 0, clock = document.timeline.currentTime as number;
    window.requestAnimationFrame = (fn) => real((now) => {
      if (now !== at) clock += 16;
      at = now;
      fn(clock);
    });
    addEventListener("themechange", () => {
      for (const a of [...root.getAnimations(), ...win.getAnimations({ subtree: true })]) {
        const e = a.effect as KeyframeEffect;
        if (e.target !== root && !/^win-/.test((a as CSSAnimation).animationName)) continue;
        a.pause();
        a.currentTime = 80;
      }
    }, { once: true });
    button.click();
    await new Promise(requestAnimationFrame);
    const [live, still] = kids();
    const mid = {
      page: ground(root),
      live: ground(live),
      still: ground(still),
      pinned: win.dataset.theme,
      inert: still?.inert,
      opacity: still && Number(getComputedStyle(still).opacity),
      light: Number(getComputedStyle(root).getPropertyValue("--light")),
    };
    const said = await new Function(`return (${during})()`)();
    return { down, mid, said, left: { bodies: kids().length, pinned: win.dataset.theme } };
  }, `${during}`);
}

test("the app's window has its new colours at once, under a still of the old ones that goes with the page's fade", async ({ page }) => {
  const { down, mid, said } = await atTheWindow(page, () => {
    // (The app's own layers are the window's: the still lies over the highest of them.)
    const [live, still] = [...document.querySelectorAll("[data-window] > *")];
    const z = (e: Element) => Number(getComputedStyle(e).zIndex) || 0;
    return z(still) - Math.max(...[live, ...live.querySelectorAll("*")].map(z));
  });
  expect(said).toBeGreaterThan(0);
  expect(down).toEqual({ bodies: 2, opacity: "0.004", pinned: undefined });
  expect([rgb(mid.live!), rgb(mid.still!), mid.pinned, mid.inert]).toEqual([[255, 255, 255], [15, 15, 15], "light", true]);
  between(mid.page!);
  // On one clock and one curve: as much of the still has gone as the page has come.
  expect(mid.opacity).toBeCloseTo(1 - mid.light, 1);
  await page.evaluate(() => document.getAnimations().forEach((a) => a.playState === "paused" && a.play()));
  await expect.poll(() => page.evaluate(() => [document.querySelectorAll("[data-window] > *").length, document.querySelector<HTMLElement>("[data-window]")!.dataset.theme ?? ""])).toEqual([1, ""]);
});

test("a page of the app scrolled down stays under its still, where it was", async ({ page }) => {
  const { mid, said } = await atTheWindow(page, () => [...document.querySelectorAll('[data-window] [data-pane="explore"]')].map((e) => {
    const shelf = e.querySelector(".song-shelf")!;
    return [e.scrollTop, shelf.scrollLeft, shelf.scrollWidth - shelf.clientWidth];
  }), async () => {
    const press = (s: string) => document.querySelector<HTMLElement>(`[data-window] ${s}`)!.click();
    press('[data-act="back"]');
    press('.side-nav [data-page="explore"]');
    const pane = document.querySelector<HTMLElement>('[data-window] [data-pane="explore"]')!;
    pane.style.height = "300px";
    // Let the shelf fit its covers to the newly opened page before scrolling it.
    for (let i = 0; i < 2; i++) await new Promise(requestAnimationFrame);
    pane.scrollTop = 90;
    const shelf = pane.querySelector(".song-shelf")!;
    shelf.scrollTo({ left: shelf.scrollWidth, behavior: "instant" });
    for (let i = 0; i < 3; i++) await new Promise(requestAnimationFrame);
  });
  expect(mid.inert).toBe(true);
  const edge = (said as number[][])[0][2];
  expect(edge).toBeGreaterThan(0);
  expect(said).toEqual([[90, edge, edge], [90, edge, edge]]);
});

test("what the app does while the theme switches is done in the still too, and where it moves it moves with it", async ({ page }) => {
  const { said } = await atTheWindow(page, async () => {
    const [live, still] = document.querySelectorAll<HTMLElement>("[data-window] > *");
    const same = (s: string) => [live.querySelector(s)!, still.querySelector(s)!];
    const [title, copy] = same(".bar-song b, .bar-song strong, .bar-song span");
    live.querySelector<HTMLElement>(".seek-line")!.style.setProperty("--tried", "1");
    live.querySelector(".queue")!.toggleAttribute("data-tried", true);
    title.textContent = "Another";
    await new Promise(requestAnimationFrame);
    const clocks = (el: Element) => JSON.stringify(el.querySelector(".bar-song")!.getAnimations().map((a) => a.startTime));
    return {
      seek: still.querySelector<HTMLElement>(".seek-line")!.style.getPropertyValue("--tried"),
      queue: still.querySelector(".queue")!.hasAttribute("data-tried"),
      title: copy.textContent,
      clocks: [clocks(live), clocks(still)],
    };
  }, async () => {
    const move = document.querySelector("[data-window] .bar-song")!.animate([{ translate: "0" }, { translate: "4px" }], { duration: 9000 });
    await move.ready;
  });
  const { clocks, ...rest } = said as { clocks: string[] };
  expect(rest).toEqual({ seek: "1", queue: true, title: "Another" });
  expect(clocks[0]).toMatch(/^\[\d/);
  expect(clocks[1]).toBe(clocks[0]);
});

for (const [what, during] of [
  ["a second press", () => [...document.querySelectorAll<HTMLElement>("[data-theme-toggle]")].find((e) => e.getClientRects().length)!.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }))],
  ["a key", () => document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Shift", bubbles: true }))],
  ["a scroll", async () => {
    scrollBy({ top: 40, behavior: "instant" });
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
  }],
  ["another song's lines in the app", async () => {
    document.querySelector("[data-window] .lyrics ol, [data-window] [data-lines]")!.append(document.createElement("li"));
    await new Promise(requestAnimationFrame);
  }],
] as const)
  test(`${what} in the middle of the switch leaves the window with the page's own colours, where they have got to`, async ({ page }) => {
    const { mid, left } = await atTheWindow(page, during);
    expect(mid.pinned).toBe("light");
    expect(left).toEqual({ bodies: 1, pinned: undefined });
    const [page_, window_] = await page.evaluate(() => [document.documentElement, document.querySelector(".replica")!].map((e) => getComputedStyle(e).getPropertyValue("--bg").trim()));
    expect(window_).toBe(page_);
    between(window_);
  });

test("the still cancels its own animations on interruption and on completion", async ({ page }) => {
  await page.goto("/#app");
  await laidOut(page);
  await expect(page.locator("html")).not.toHaveClass(/\bbooting\b/);
  const probe = await page.locator(toggle).evaluateHandle(async (button: HTMLElement) => {
    const win = document.querySelector("[data-window]")!;
    const song = win.querySelector(".bar-song")!;
    const live = song.animate({ opacity: [1, 0.9] }, { duration: 900, iterations: Infinity });
    await live.ready;
    const key = (key: string) => button.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true }));
    const copy = () => win.children[1].querySelector(".bar-song")!.getAnimations()
      .find((a) => a.effect!.getTiming().iterations === Infinity)!;
    key("Tab");
    const tab = win.childElementCount;
    key(" ");
    const interrupted = copy();
    const first = interrupted.startTime;
    key("Shift");
    key("Enter");
    const completed = copy();
    const started = [first, completed.startTime];
    button.click();
    return { tab, started, live, interrupted, completed };
  });
  await expect.poll(() => page.locator("[data-window] > *").count()).toBe(1);
  const result = await probe.evaluate(({ tab, started, live, interrupted, completed }) => ({
    tab, started, start: live.startTime, states: [live.playState, interrupted.playState, completed.playState],
  }));
  expect(result.start).not.toBeNull();
  expect(result.started).toEqual([result.start, result.start]);
  expect(result.states).toEqual(["running", "idle", "idle"]);
  expect(result.tab).toBe(1);
});

test("a press on the toggle that never becomes one leaves no still behind", async ({ page }) => {
  await page.goto("/#app");
  await laidOut(page);
  await expect(page.locator("html")).not.toHaveClass(/\bbooting\b/);
  const bodies = () => page.locator("[data-window] > *").count();
  await page.locator(toggle).evaluate((b) => b.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true })));
  expect(await bodies()).toBe(2);
  await expect.poll(bodies).toBe(1);
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
});

test("every property the window or what it lies in names is named on the page too", async ({ page }) => {
  // (One that isn't costs the window a restyle on every frame of the switch, on some loads: system.css.)
  await page.goto("/");
  await laidOut(page);
  const missing = await page.evaluate(() => {
    const root = document.documentElement;
    const own = (el: Element) => {
      const names = new Set<string>();
      const add = (style: CSSStyleDeclaration) => [...style].forEach((n) => n.startsWith("--") && names.add(n));
      const walk = (rules: CSSRuleList) => {
        for (const rule of rules) {
          if (rule instanceof CSSStyleRule && el.matches(rule.selectorText.replace(/::[\w-]+(\([^)]*\))?/g, ":not(*)"))) add(rule.style);
          else if (rule instanceof CSSMediaRule && !matchMedia(rule.conditionText).matches) continue;
          else if ("cssRules" in rule && !(rule instanceof CSSStyleRule)) walk(rule.cssRules as CSSRuleList);
        }
      };
      for (const sheet of document.styleSheets) walk(sheet.cssRules);
      add((el as HTMLElement).style);
      return names;
    };
    const page = own(root);
    const out: string[] = [];
    for (let el = document.querySelector("[data-window]")!; el !== root; el = el.parentElement!) out.push(...[...own(el)].filter((n) => !page.has(n)));
    return out;
  });
  expect(missing).toEqual([]);
});

test.describe("reduced motion", () => {
  test.use({ reducedMotion: "reduce" });
  test("the switch is instant", async ({ page }) => {
    await page.goto("/");
    const r = await page.evaluate(async () => {
      const root = document.documentElement;
      let used = false;
      const real = document.startViewTransition?.bind(document);
      if (real) (document as any).startViewTransition = (cb: any) => ((used = true), real(cb));
      document.querySelector<HTMLButtonElement>("[data-theme-toggle]")!.click();
      const bg = getComputedStyle(root).getPropertyValue("--bg").trim();
      const running = document
        .getAnimations()
        .filter((a) => a instanceof CSSTransition && (a.effect as KeyframeEffect).target === root).length;
      return { used, theme: root.dataset.theme, bg, running };
    });
    expect(r.used).toBe(false);
    expect(r.theme).toBe("light");
    expect(rgb(r.bg)).toEqual([255, 255, 255]);
    expect(r.running).toBe(0);
  });
});

test.describe("on a light system", () => {
  test.use({ colorScheme: "light" });
  test("the first press gives dark, the next light, then auto again", async ({ page }) => {
    await page.goto("/");
    const button = page.locator(toggle);
    await expect(button).toHaveAttribute("aria-label", "Theme: auto. Switch to dark");
    await button.click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
    await expect(button).toHaveAttribute("aria-label", "Theme: dark. Switch to light");
    await button.click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
    await expect(button).toHaveAttribute("aria-label", "Theme: light. Switch to auto");
  });
});
