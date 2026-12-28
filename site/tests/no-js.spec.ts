import { expect, test } from "@playwright/test";
import { readFileSync } from "node:fs";
import { memoryHeading } from "./stage";

/** The scene's files by name (scripts/scene-assets.mjs). */
const { markup } = JSON.parse(readFileSync(new URL("../src/scene/manifest.json", import.meta.url), "utf8"));

// Review Focus 1: with JavaScript off (or failing to load) the page still says what it is,
// still offers the download, and every section is there to read.
test.use({ javaScriptEnabled: false });

const sectionHeadings = [
  "Light, and it shows",
  "What featherplay leaves out",
  "Lyrics, up close",
  "Make it yours",
  "Everything you’d miss, kept",
  "Questions",
  "Download featherplay",
];

test("the headline, the download link and every section heading are there", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator("h1")).toHaveText("Light enough to forget it’s running.");
  await expect(page.locator("[data-opening] .promise")).toContainText("A free, native YouTube");
  await expect(page.getByRole("link", { name: /download/i }).first()).toBeVisible();
  for (const name of sectionHeadings) {
    await expect(page.getByRole("heading", { level: 2, name, exact: true })).toBeVisible();
  }
});

test("the opening's stops are pictures with their words, one under the other, and its ways to the download work", async ({ page }) => {
  for (const size of [{ width: 1440, height: 900 }, { width: 390, height: 844 }]) {
    await page.setViewportSize(size);
    await page.goto("/");
    const opening = page.locator("[data-opening]");
    for (const name of ["Tuck it in the tray.", memoryHeading]) await expect(opening.getByRole("heading", { level: 2, name })).toBeVisible();
    await expect(opening.getByRole("img", { name: /mark beside the volume control/ })).toBeVisible();
    await expect(opening.getByRole("img", { name: /ridges around a white play triangle/ })).toBeVisible();
    await expect(opening.getByRole("img", { name: /in among the icon/ })).toBeVisible();
    // (A phone's way to the download is the one under the pictures: phone.css.)
    if (size.width < 761) await expect(opening.locator(".deck")).toBeHidden();
    // (A phone has one: what runs on a computer is a link to send there.)
    const links = opening.getByRole("link", { name: size.width < 761 ? "Get the desktop link" : "Download" });
    await expect(links).toHaveCount(size.width < 761 ? 1 : 2);
    for (const link of await links.all()) await link.click({ trial: true });
  }
});

test("the opening offers nothing that would need script: no player, no songs to choose, no notes about them", async ({ page }) => {
  for (const size of [{ width: 1600, height: 900 }, { width: 390, height: 844 }, { width: 360, height: 740 }]) {
    await page.setViewportSize(size);
    await page.goto("/");
    const opening = page.locator("[data-opening]");
    for (const gone of [".unit", ".transport", ".wave", ".clock", ".picks", ".pencil", ".btn.glassy", ".album svg", "[data-journey-skip]"])
      await expect(opening.locator(gone).filter({ visible: true }), `${size.width}: ${gone}`).toHaveCount(0);
    // The covers are pictures there: none is marked as the one that plays.
    await expect(opening.locator(".sleeve .album").first()).toBeVisible();
    expect(await opening.locator(".sleeve .album").evaluateAll((all) => all.map((e) => getComputedStyle(e).outlineStyle))).toEqual(Array(6).fill("none"));
    // (Credits last: without script WebKit follows even a trial click, and that one leaves the page.)
    for (const name of [/Try the app/, "Credits"]) await opening.getByRole("link", { name }).click({ trial: true });
  }
});

test("the opening's pictures are the system theme's without script", async ({ page }) => {
  for (const [scheme, theme] of [["light", "light"], ["dark", "dark"]] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    await page.goto("/");
    const pictures = page.locator("[data-opening] noscript img");
    await expect(pictures).toHaveCount(3);
    for (const [i, name] of (["small-tray", "small-icon", "small-inside"] as const).entries()) {
      await pictures.nth(i).scrollIntoViewIfNeeded();
      await expect.poll(() => pictures.nth(i).evaluate((e: HTMLImageElement) => e.complete && e.naturalWidth > 0 && new URL(e.currentSrc).pathname)).toBe(`/scene/${markup[theme][name].file}`);
    }
  }
});

test("a phone can still reach the footer links without script", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 800 });
  await page.goto("/credits");
  const nav = page.locator("footer nav");
  await expect(nav.getByRole("button")).toHaveCount(0);
  await expect(nav.getByRole("link", { name: "Features" })).toBeVisible();
  await expect(nav.getByRole("link", { name: "MIT licence" })).toBeVisible();
});

test("the theme and scrolling follow system preferences without JavaScript", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "light", reducedMotion: "reduce" });
  await page.goto("/");
  const root = page.locator("html");
  // The light desk's ground (under the frosted glass): warm paper, not a plain white.
  await expect(root).toHaveCSS("background-color", "rgb(242, 238, 232)");
  await expect(root).toHaveCSS("scroll-behavior", "auto");
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await expect(root).toHaveCSS("scroll-behavior", "smooth");
});

test("the app's window is a still to look at, not controls that do nothing; the bar offers nothing that needs script", async ({ page }) => {
  for (const width of [1440, 390]) {
    await page.setViewportSize({ width, height: 844 });
    await page.goto("/");
    // Nothing in the window or the pieces takes the keys (but a download, which works).
    const focusable = await page.evaluate(
      () =>
        [...document.querySelectorAll<HTMLElement>("[data-replica] :is(a, button, input), [data-piece] :is(a, button, input)")].filter((el) => !el.closest("[inert], [data-pick]") && el.getClientRects().length).length,
    );
    expect(focusable, `${width}`).toBe(0);
    await expect(page.locator("[data-site-bar] [data-np]")).toBeHidden();
    // What featherplay leaves out: the names are words to read, not buttons that do nothing,
    // and nothing asks to point at them.
    await expect(page.locator("#leaves button").filter({ visible: true })).toHaveCount(0);
    await expect(page.locator("#leaves .hint").first()).toBeHidden();
  }
});

test("a tablet shows the window under the words, wide enough for its controls", async ({ page }) => {
  await page.setViewportSize({ width: 768, height: 768 });
  await page.goto("/");
  expect((await page.locator("[data-window]").boundingBox())!.width).toBeGreaterThan(600);
  expect((await page.locator("[data-window] [data-bar-title]").boundingBox())!.width).toBeGreaterThan(80);
  // A phone on its side shows no window, and keeps no room for one.
  await page.setViewportSize({ width: 667, height: 375 });
  const head = (await page.locator(".first > .head").boundingBox())!;
  const next = (await page.locator(".steps-in").boundingBox())!;
  expect(next.y - head.y - head.height).toBeLessThan(150);
});

test("the bar stays docked and solid over the sections, so nothing reads through its words", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  for (const scheme of ["dark", "light"] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    await page.goto("/");
    await page.evaluate(() => scrollTo(0, 4000));
    const alpha = await page.locator("[data-site-bar] [data-ground]").evaluate((d) => {
      const c = getComputedStyle(d).backgroundColor;
      const m = c.match(/[\d.]+/g)!.map(Number);
      return m[3] ?? 1;
    });
    expect(alpha, scheme).toBeGreaterThanOrEqual(0.97);
  }
});

test.describe("with the page's scripts failing to load (boot.js ran)", () => {
  test.use({ javaScriptEnabled: true });
  test("the first screen is the page without script: no pinned stage, the window shown, the steps to read", async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    // The page's module scripts fail; the small boot script in the head still runs.
    await page.route(/\/_astro\/.*\.js$/, (r) => (/\/boot\./.test(r.request().url()) ? r.continue() : r.abort()));
    await page.goto("/", { waitUntil: "load" });
    await expect(page.locator("html")).not.toHaveAttribute("data-story", /.*/);
    const win = page.locator("[data-window]");
    await expect(win).toBeVisible();
    expect((await win.boundingBox())!.width).toBeGreaterThan(400);
    for (const h of ["A whole player when you want one.", "Narrow, beside your work.", "Or nothing at all."]) {
      await expect(page.getByRole("heading", { level: 2, name: h })).toBeVisible();
    }
    // No pinned stretch of empty page: the stage is about a screen tall.
    expect(await page.locator("[data-stage]").evaluate((s) => s.getBoundingClientRect().height)).toBeLessThan(1400);
  });
});

test.describe("with one of the page's scripts failing", () => {
  test.use({ javaScriptEnabled: true });
  test("the page's own script failing leaves the page without script, not an empty first screen", async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.route(/\/_astro\/index\.astro.*\.js$/, (r) => r.abort());
    await page.goto("/", { waitUntil: "load" });
    await expect(page.locator("html")).not.toHaveClass(/\bjs\b/);
    await expect(page.locator("[data-first]")).toBeVisible();
    await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
  });
  test("with every script running, the page keeps its script look after it has loaded", async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto("/", { waitUntil: "load" });
    await page.waitForTimeout(600);
    await expect(page.locator("html")).toHaveClass(/\bjs\b/);
    await expect(page.locator("html")).toHaveAttribute("data-story", "");
  });
});
