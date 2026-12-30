import { expect, test } from "./test";
import { ready, withoutScene } from "./helpers";
import manifest from "../src/scene/manifest.json" with { type: "json" };

// The weight budget counts every picture the page names (scripts/budget.mjs). What a visitor really
// fetches of the opening's: the one for their theme and screen, and the plain page's small ones only
// without script, in every engine.
const named = (theme: "dark" | "light") =>
  Object.entries(manifest.markup[theme]).map(([name, { file }]) => [file, name] as const);
const names = new Map([...named("dark"), ...named("light")]);

const screens = {
  desktop: { viewport: { width: 1280, height: 720 }, first: "poster" },
  upright: { viewport: { width: 820, height: 1180 }, first: "phone" },
  phone: { viewport: { width: 390, height: 844 }, first: "hand" },
} as const;

for (const theme of ["dark", "light"] as const) {
  for (const [screen, { viewport, first }] of Object.entries(screens)) {
    test(`a ${theme} ${screen} fetches one opening picture, its own`, async ({ browser, baseURL }) => {
      const page = await browser.newPage({ baseURL, viewport, colorScheme: theme });
      const asked: string[] = [];
      page.on("request", (r) => asked.push(new URL(r.url()).pathname.split("/").pop()!));
      await withoutScene(page);
      await page.goto("/");
      await ready(page);
      expect(asked.filter((f) => names.has(f))).toEqual([manifest.markup[theme][first].file]);
      await page.close();
    });
  }

  test(`a ${theme} phone whose own style sheet comes late still fetches one opening picture`, async ({ browser, baseURL }) => {
    const page = await browser.newPage({ baseURL, viewport: screens.phone.viewport, colorScheme: theme });
    const asked: string[] = [];
    page.on("request", (r) => asked.push(new URL(r.url()).pathname.split("/").pop()!));
    await withoutScene(page);
    await page.route(/\/_astro\/phone\.[^/]+\.css$/, async (route) => {
      await new Promise((done) => setTimeout(done, 1500));
      await route.continue();
    });
    await page.goto("/");
    await ready(page);
    await expect(page.locator("html")).toHaveAttribute("data-journey-live", "");
    expect(asked.filter((f) => names.has(f))).toEqual([manifest.markup[theme].hand.file]);
    await page.close();
  });

  test(`without script a ${theme} desktop fetches its opening and its three small pictures`, async ({ browser, baseURL }) => {
    const page = await browser.newPage({ baseURL, viewport: screens.desktop.viewport, colorScheme: theme, javaScriptEnabled: false });
    const asked = new Set<string>();
    page.on("request", (r) => asked.add(new URL(r.url()).pathname.split("/").pop()!));
    await page.goto("/");
    for (const name of [/mark beside the volume control/, /ridges around a white play triangle/, /in among the icon/])
      await page.locator("[data-opening]").getByRole("img", { name }).scrollIntoViewIfNeeded();
    const { poster, ...rest } = manifest.markup[theme];
    const small = Object.entries(rest).filter(([name]) => name.startsWith("small-")).map(([, { file }]) => file);
    await expect.poll(() => [...asked].filter((f) => names.has(f)).sort()).toEqual([poster.file, ...small].sort());
    await page.close();
  });
}

// Deferred below-the-fold stylesheet holdback: Firefox and WebKit do not block rendering after an
// in-body <link rel="stylesheet">, so lower sections stay hidden until the deferred sheet lands,
// and deep links / scrolled reloads hold the body on the desk ground until the target can be placed.
const BELOW_CSS = /\/_astro\/below\.[^/]+\.css$/;

for (const [label, viewport, js] of [
  ["desktop", { width: 1440, height: 900 }, true],
  ["phone", { width: 390, height: 844 }, true],
  ["desktop without script", { width: 1440, height: 900 }, false],
  ["phone without script", { width: 390, height: 844 }, false],
] as const) {
  test(`while the below-the-fold stylesheet is held back, ${label} hides lower sections`, async ({ browser, baseURL, browserName }) => {
    const page = await browser.newPage({ baseURL, viewport, colorScheme: "dark", javaScriptEnabled: js });
    let release!: () => void;
    const held = new Promise<void>((r) => (release = r));
    await withoutScene(page);
    await page.route(BELOW_CSS, async (route) => {
      await held;
      await route.continue().catch(() => {});
    });
    await page.goto("/", { waitUntil: "commit" });
    // Poll from the test runner instead of page.waitForFunction (rAF does not fire with script off).
    await expect
      .poll(() =>
        page.evaluate(() =>
          !!document.getElementById("hero-title") &&
          getComputedStyle(document.documentElement).getPropertyValue("--bg").trim() !== "",
        ),
      )
      .toBe(true);
    // Chromium and WebKit paint the opening while the body stylesheet is held; Firefox holds initial
    // layout for any pending stylesheet until script flushes it or the sheet arrives.
    if (browserName !== "firefox") await expect(page.locator("#hero-title")).toBeVisible();
    const state = await page.evaluate(() => ({
      h1Vis: getComputedStyle(document.getElementById("hero-title")!).visibility,
      scrollH: document.documentElement.scrollHeight,
      unstyledVisible: [...document.querySelectorAll("main[data-split] > section:not([data-opening]), main[data-split] ~ footer")]
        .filter((el) => getComputedStyle(el).visibility !== "hidden")
        .map((el) => el.id || el.tagName),
    }));
    expect(state.h1Vis).toBe("visible");
    expect(state.unstyledVisible).toEqual([]);
    expect(state.scrollH).toBeLessThan(11_000);
    release();
    await expect(page.locator("#hero-title")).toBeVisible();
    await expect
      .poll(() =>
        page.evaluate(() => {
          const all = [...document.querySelectorAll("main[data-split] > section:not([data-opening]), main[data-split] ~ footer")];
          return all.length > 0 && all.every((el) => getComputedStyle(el).visibility === "visible");
        }),
      )
      .toBe(true);
    await page.close();
  });
}

for (const [label, viewport] of [
  ["desktop", { width: 1440, height: 900 }],
  ["phone", { width: 390, height: 844 }],
] as const) {
  test(`a deep link on ${label} hides the opening while below-the-fold styles are held back, then lands on the section`, async ({ browser, baseURL }) => {
    const page = await browser.newPage({ baseURL, viewport, colorScheme: "dark" });
    let release!: () => void;
    const held = new Promise<void>((r) => (release = r));
    await withoutScene(page);
    await page.route(BELOW_CSS, async (route) => {
      await held;
      await route.continue().catch(() => {});
    });
    await page.goto("/#lyrics", { waitUntil: "commit" });
    await expect.poll(() => page.evaluate(() => "waitBelow" in document.documentElement.dataset)).toBe(true);
    await expect.poll(() => page.evaluate(() => !!document.body && getComputedStyle(document.body).visibility === "hidden")).toBe(true);
    release();
    await expect.poll(() => page.evaluate(() => !("waitBelow" in document.documentElement.dataset) && getComputedStyle(document.body).visibility === "visible")).toBe(true);
    const offBy = await page.evaluate(() => {
      const root = document.documentElement;
      const el = document.getElementById("lyrics")!;
      const want = parseFloat(getComputedStyle(root).scrollPaddingTop) + parseFloat(getComputedStyle(el).scrollMarginTop);
      return Math.round(el.getBoundingClientRect().top - want);
    });
    expect(Math.abs(offBy)).toBeLessThanOrEqual(3);
    await page.close();
  });

  test(`a reload further down on ${label} hides the opening while below-the-fold styles are held back, then restores place`, async ({ browser, baseURL }) => {
    const page = await browser.newPage({ baseURL, viewport, colorScheme: "dark" });
    await withoutScene(page);
    await page.goto("/", { waitUntil: "load" });
    await page.evaluate(() => {
      document.querySelectorAll("main > section, body > footer").forEach((el) => el.setAttribute("data-released", ""));
      document.getElementById("questions")!.scrollIntoView({ behavior: "instant" });
    });
    await page.waitForTimeout(200);
    const beforeY = await page.evaluate(() => Math.round(scrollY));
    expect(beforeY).toBeGreaterThan(500);

    let release!: () => void;
    const held = new Promise<void>((r) => (release = r));
    await page.route(BELOW_CSS, async (route) => {
      await held;
      await route.continue().catch(() => {});
    });
    await page.reload({ waitUntil: "commit" });
    await expect.poll(() => page.evaluate(() => "waitBelow" in document.documentElement.dataset)).toBe(true);
    await expect.poll(() => page.evaluate(() => !!document.body && getComputedStyle(document.body).visibility === "hidden")).toBe(true);
    release();
    await expect.poll(() => page.evaluate(() => !("waitBelow" in document.documentElement.dataset) && getComputedStyle(document.body).visibility === "visible")).toBe(true);
    await page.waitForTimeout(200);
    const afterY = await page.evaluate(() => Math.round(scrollY));
    expect(Math.abs(afterY - beforeY)).toBeLessThanOrEqual(4);
    await page.close();
  });

  test(`going back to a scrolled page on ${label} restores place after below-the-fold styles arrive`, async ({ browser, baseURL }) => {
    const page = await browser.newPage({ baseURL, viewport, colorScheme: "dark" });
    await withoutScene(page);
    await page.goto("/", { waitUntil: "load" });
    await page.evaluate(() => {
      document.querySelectorAll("main > section, body > footer").forEach((el) => el.setAttribute("data-released", ""));
      document.getElementById("questions")!.scrollIntoView({ behavior: "instant" });
    });
    await page.waitForTimeout(200);
    const beforeY = await page.evaluate(() => Math.round(scrollY));
    expect(beforeY).toBeGreaterThan(500);

    await page.goto("/method", { waitUntil: "load" });
    let release!: () => void;
    const held = new Promise<void>((r) => (release = r));
    await page.route(BELOW_CSS, async (route) => {
      await held;
      await route.continue().catch(() => {});
    });
    await page.goBack({ waitUntil: "commit" });
    await expect.poll(() => page.evaluate(() => "waitBelow" in document.documentElement.dataset)).toBe(true);
    await expect.poll(() => page.evaluate(() => !!document.body && getComputedStyle(document.body).visibility === "hidden")).toBe(true);
    release();
    await expect.poll(() => page.evaluate(() => !("waitBelow" in document.documentElement.dataset) && getComputedStyle(document.body).visibility === "visible")).toBe(true);
    await page.waitForTimeout(200);
    const afterY = await page.evaluate(() => Math.round(scrollY));
    expect(Math.abs(afterY - beforeY)).toBeLessThanOrEqual(4);
    await page.close();
  });
}

test("a scrolled reload shows the page while the font is stalled and keeps its place when it arrives", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  let release!: () => void;
  const held = new Promise<void>((done) => (release = done));
  let reload = false;
  await page.route("**/fonts/manrope-*.woff2", async (route) => {
    if (reload) await held;
    const response = await route.fetch();
    await route.fulfill({ response, headers: { ...response.headers(), "cache-control": "no-store" } });
  });
  await page.goto("/");
  const before = await page.evaluate(async () => {
    await document.fonts.ready;
    document.querySelectorAll("main > section, body > footer").forEach((el) => el.setAttribute("data-released", ""));
    document.getElementById("questions")!.scrollIntoView({ behavior: "instant" });
    await new Promise(requestAnimationFrame);
    return scrollY;
  });
  expect(before).toBeGreaterThan(500);

  reload = true;
  try {
    await page.reload({ waitUntil: "domcontentloaded" });
    await expect(page.locator("body")).toBeVisible({ timeout: 2000 });
    await expect.poll(() => page.evaluate(() => document.fonts.status)).toBe("loading");
    await expect.poll(async () => Math.abs((await page.evaluate(() => scrollY)) - before)).toBeLessThanOrEqual(4);
  } finally {
    release();
  }
  await page.evaluate(async () => {
    await document.fonts.ready;
    await new Promise(requestAnimationFrame);
    await new Promise(requestAnimationFrame);
  });
  expect(Math.abs((await page.evaluate(() => scrollY)) - before)).toBeLessThanOrEqual(4);
});

test("a stalled page font cannot hide a section link or move the reader back later", async ({ page }) => {
  let release!: () => void;
  const held = new Promise<void>((done) => (release = done));
  await page.route("**/fonts/manrope-*.woff2", async (route) => {
    await held;
    await route.continue();
  });
  try {
    await page.goto("/#lyrics", { waitUntil: "domcontentloaded" });
    await expect(page.locator("body")).toBeVisible({ timeout: 2000 });
    await expect.poll(() => page.evaluate(() => document.fonts.status)).toBe("loading");
    expect(await page.evaluate(() => scrollY)).toBeGreaterThan(5000);
    // Take the page's link back up. WebKit follows the current fragment again on load.
    await page.evaluate(() => (location.hash = "top"));
    await expect.poll(() => page.evaluate(() => scrollY)).toBe(0);
  } finally {
    release();
  }
  await page.evaluate(async () => {
    await document.fonts.ready;
    await new Promise(requestAnimationFrame);
    await new Promise(requestAnimationFrame);
  });
  expect(await page.evaluate(() => scrollY)).toBe(0);
});

for (const again of ["reload", "back"] as const) {
  test(`at the top with a section in the address, ${again} stays at the top`, async ({ browser, baseURL, browserName }) => {
    test.skip(browserName === "webkit", "WebKit itself goes back to the section in the address");
    const page = await browser.newPage({ baseURL, viewport: { width: 1440, height: 900 } });
    await withoutScene(page);
    await page.goto("/#lyrics");
    await expect.poll(() => page.evaluate(() => scrollY)).toBeGreaterThan(5000);
    await page.evaluate(() => scrollTo({ top: 0, behavior: "instant" }));
    await expect.poll(() => page.evaluate(() => scrollY)).toBe(0);
    if (again === "reload") await page.reload();
    else {
      await page.goto("/method");
      await page.goBack();
    }
    await ready(page);
    await page.waitForTimeout(300);
    expect(await page.evaluate(() => scrollY)).toBeLessThan(5);
    await page.close();
  });
}

test("when the styles below the opening can't come, its sections show at once and a link still lands", async ({ browser, baseURL }) => {
  const page = await browser.newPage({ baseURL, viewport: { width: 1440, height: 900 } });
  await withoutScene(page);
  await page.route(BELOW_CSS, (route) => route.fulfill({ status: 404, body: "" }));
  const seen = () => page.evaluate(() => getComputedStyle(document.getElementById("lyrics")!).visibility === "visible" && getComputedStyle(document.body).visibility === "visible");
  await page.goto("/");
  await expect.poll(seen, { timeout: 4000 }).toBe(true);
  await page.goto("/method");
  await page.goto("/#lyrics");
  await expect.poll(seen, { timeout: 4000 }).toBe(true);
  await expect.poll(() => page.evaluate(() => Math.abs(document.getElementById("lyrics")!.getBoundingClientRect().top)), { timeout: 4000 }).toBeLessThan(300);
  await page.close();
});

test("a phone's link to a question leaves it in the middle, behind its sheet", async ({ browser, baseURL, browserName }) => {
  test.skip(browserName === "webkit", "WebKit moves the page by itself after the sheet has opened, on some loads");
  const page = await browser.newPage({ baseURL, viewport: { width: 390, height: 844 } });
  await withoutScene(page);
  await page.goto("/#uninstall");
  await expect(page.locator("dialog[open]")).toBeVisible();
  await page.waitForTimeout(500);
  const off = await page.evaluate(() => {
    const { top, bottom } = document.querySelector("#uninstall summary")!.getBoundingClientRect();
    return Math.abs((top + bottom) / 2 - innerHeight / 2);
  });
  expect(off).toBeLessThan(80);
  await page.close();
});

test("the plain page has its layout on wide paper too", async ({ browser, baseURL }) => {
  const page = await browser.newPage({ baseURL, viewport: { width: 1040, height: 760 }, reducedMotion: "reduce" });
  await page.goto("/");
  await page.emulateMedia({ media: "print", reducedMotion: "reduce" });
  const picture = page.locator("#top .stop:not(.opening, .inside) > img").first();
  await expect(picture).toHaveCSS("border-radius", "16px");
  await page.close();
});
