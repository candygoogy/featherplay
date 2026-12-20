import { expect, test } from "@playwright/test";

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
  await page.getByRole("button", { name: "Theme: System. Switch to Light" }).click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  expect(await page.evaluate(() => localStorage.getItem("fp-theme"))).toBe("light");
  await page.reload();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await expect(page.getByRole("button", { name: "Theme: Light. Switch to Dark" })).toBeVisible();
});

// One button, three modes: System (follow Windows), Light, Dark, and round again. Its icon is
// the mode it's in (a monitor, the sun, the moon), its name and tooltip say the mode and what a
// click does next.
const toggle = "[data-site-bar] [data-theme-toggle]";
const mode = (page: import("@playwright/test").Page) =>
  page.locator(toggle).evaluate((b) => {
    const o = (s: string) => Number(getComputedStyle(b.querySelector(s)!).opacity);
    return {
      name: b.getAttribute("aria-label"),
      stored: localStorage.getItem("fp-theme"),
      theme: document.documentElement.dataset.theme,
      icons: { system: o(".system"), sun: o(".sun"), moon: o(".moon") },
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

test("the toggle cycles System, Light, Dark and back to System, saying each", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "dark" });
  await page.goto("/");
  await page.waitForTimeout(400);
  const steps = [
    { name: "Theme: System. Switch to Light", stored: null, theme: "dark", icons: { system: 1, sun: 0, moon: 0 } },
    { name: "Theme: Light. Switch to Dark", stored: "light", theme: "light", icons: { system: 0, sun: 1, moon: 0 } },
    { name: "Theme: Dark. Switch to System", stored: "dark", theme: "dark", icons: { system: 0, sun: 0, moon: 1 } },
    { name: "Theme: System. Switch to Light", stored: null, theme: "dark", icons: { system: 1, sun: 0, moon: 0 } },
  ];
  for (const [i, step] of steps.entries()) {
    if (i) await page.locator(toggle).click();
    await expect.poll(() => mode(page)).toEqual(step);
    // The tooltip says the same as the name.
    expect(await tip(page)).toBe(step.name);
  }
  // Dark is remembered over a reload, and says so.
  await page.locator(toggle).click();
  await page.locator(toggle).click();
  await page.reload();
  await expect.poll(() => mode(page)).toEqual(steps[2]);
});

test("back on System the page follows the OS live again; on Light or Dark it doesn't", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "dark" });
  await page.goto("/");
  await page.locator(toggle).click(); // Light
  await page.emulateMedia({ colorScheme: "dark" });
  await page.waitForTimeout(100);
  expect(await theme(page)).toBe("light");
  await page.locator(toggle).click(); // Dark
  await page.emulateMedia({ colorScheme: "light" });
  await page.waitForTimeout(100);
  expect(await theme(page)).toBe("dark");
  // (The next press depends on the system: from its own theme, back to System.)
  await page.emulateMedia({ colorScheme: "dark" });
  await page.locator(toggle).click(); // System
  await page.emulateMedia({ colorScheme: "light" });
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await page.emulateMedia({ colorScheme: "dark" });
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
  await page.emulateMedia({ colorScheme: "light" });
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  expect(await page.evaluate(() => localStorage.getItem("fp-theme"))).toBeNull();
  // The system light now, the next press gives Dark.
  await expect(page.locator(toggle)).toHaveAttribute("aria-label", "Theme: System. Switch to Dark");
});

test("the tooltip shows on hover and keyboard focus, and Escape puts it away", async ({ page }) => {
  await page.goto("/");
  await page.waitForTimeout(400);
  const tip = page.locator("[data-bar-tip]");
  await expect(tip).not.toHaveAttribute("data-on", /.*/);
  await page.locator(toggle).hover();
  await expect(tip).toHaveAttribute("data-on", "");
  await expect(tip).toHaveText("Theme: System. Switch to Light");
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
    await expect(page.locator(toggle)).toHaveAttribute("aria-label", "Theme: Light. Switch to Dark");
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
// <color> on :root that transitions (320 ms, one curve), so every surface, text and edge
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
  const probe = await page.evaluateHandle(() => {
    const root = document.documentElement;
    const button = document.querySelector<HTMLElement>("[data-theme-toggle]")!;
    const opacity = (el: Element) => Number(getComputedStyle(el).opacity);
    const read = () => ({
      bg: getComputedStyle(root).getPropertyValue("--bg").trim(),
      light: Number(getComputedStyle(root).getPropertyValue("--light")),
      system: opacity(button.querySelector(".system")!),
      sun: opacity(button.querySelector(".sun")!),
      moon: opacity(button.querySelector(".moon")!),
      art: [".only-dark", ".only-light"].map((s) => opacity(document.querySelector("header [data-tray] " + s)!)),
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
      for (const t of transitions) t.currentTime = 160;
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
  // System's monitor turns away as Light's sun turns in, with the colours.
  expect(r.mid.system).toBeGreaterThan(0.05);
  expect(r.mid.system).toBeLessThan(0.95);
  expect(r.mid.sun).toBeGreaterThan(0.05);
  expect(r.mid.sun).toBeLessThan(0.95);
  expect(r.end).toMatchObject({ system: 0, sun: 1, moon: 0 });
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
  await page.goto("/#app");
  const r = await switchAndWatch(page);
  expect(r.start.art).toEqual([1, 0]);
  for (const opacity of r.mid.art) {
    expect(opacity).toBeGreaterThan(0.05);
    expect(opacity).toBeLessThan(0.95);
  }
  expect(r.end.art).toEqual([0, 1]);
  const same = await page.evaluate(() => {
    const a = document.querySelector("header [data-tray] .only-dark")!.getBoundingClientRect();
    const b = document.querySelector("header [data-tray] .only-light")!.getBoundingClientRect();
    return a.width > 0 && a.x === b.x && a.y === b.y;
  });
  expect(same).toBe(true);
});

// A frame of the switch restyles only what's on screen: the blocks out of view sit it out
// (content-visibility: hidden at their own size, so nothing moves) and come back in the new
// theme afterwards, a block at a time; every block is quiet only while it takes the switch.
test("the blocks out of view sit out the switch at their size and come back in the new theme", async ({ page }) => {
  await page.goto("/");
  await page.waitForTimeout(400);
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
    await new Promise((r) => setTimeout(r, 1500));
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

// A device too slow for the eased switch (its frames near the hero run long) gets the new
// theme at once instead: every token to its end, the art's cross-fades done, and later
// switches in the visit are instant from the start (sessionStorage).
/** Clicks `selector` and records the ground's colour on each frame for ~600 ms. */
async function switchFrames(page: import("@playwright/test").Page, selector: string) {
  return page.evaluate(async (selector) => {
    const root = document.documentElement;
    const start = getComputedStyle(root).getPropertyValue("--bg").trim();
    document.querySelector<HTMLElement>(selector)!.click();
    const t0 = performance.now();
    const bgs: string[] = [];
    while (performance.now() - t0 < 600) {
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
    const colours = [40, 80, 120, 160, 200, 240, 280].map((ms) => {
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
  test("the toggle's first press changes what shows: System, Dark, Light, System", async ({ page }) => {
    await page.goto("/");
    const toggle = page.locator("[data-site-bar] [data-theme-toggle]");
    await expect(toggle).toHaveAttribute("aria-label", "Theme: System. Switch to Dark");
    await toggle.click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
    await expect(toggle).toHaveAttribute("aria-label", "Theme: Dark. Switch to Light");
    await toggle.click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
    await expect(toggle).toHaveAttribute("aria-label", "Theme: Light. Switch to System");
  });
});
