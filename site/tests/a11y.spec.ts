import { expect, test, type Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";
import { writeFileSync, mkdirSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { ready, withoutScene } from "./helpers";
import { stops } from "../src/scene/path";

// axe, WCAG 2.2 A and AA and its best practice, on every page in both themes. Each page's results are also written
// as JSON to $A11Y_REPORT_DIR, else to site/test-results/a11y/ (gitignored).
const tags = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa", "best-practice"];
const out = process.env.A11Y_REPORT_DIR || fileURLToPath(new URL("../test-results/a11y", import.meta.url));

for (const theme of ["dark", "light"] as const) {
  for (const path of ["/", "/method", "/credits", "/join#ABCD-2345", "/404"]) {
    test(`axe finds no violations on ${path} (${theme})`, async ({ page }) => {
      await page.emulateMedia({ colorScheme: theme, reducedMotion: "reduce" });
      await page.goto(path);
      await ready(page);
      // The app's windows are the app at its own size, scaled down: their targets shrink with
      // them (WCAG 2.5.8's "essential" presentation). Every other rule runs on them; target size
      // runs on the rest of the page.
      const all = await new AxeBuilder({ page }).withTags(tags).disableRules(["target-size"]).analyze();
      const sizes = await new AxeBuilder({ page }).withRules(["target-size"]).exclude("[data-replica]").analyze();
      const results = { violations: [...all.violations, ...sizes.violations], passes: [...all.passes, ...sizes.passes] };
      try {
        mkdirSync(out, { recursive: true });
        const name = `axe-${path === "/" ? "home" : path.slice(1)}-${theme}.json`;
        writeFileSync(`${out}/${name}`, JSON.stringify({ url: path, theme, violations: results.violations, passes: results.passes.length }, null, 2));
      } catch {}
      const summary = results.violations.map((v) => `${v.id}: ${v.nodes.length} (${v.nodes[0]?.target.join(" ")})`);
      expect(summary).toEqual([]);
    });
  }
}

// Above, reduced motion makes the opening the plain page. Here it's the pinned stage, at each stop.
// (Its words' contrast over the running scene is measured in journey.spec.ts: axe can't see a canvas.)
for (const theme of ["dark", "light"] as const) {
  test(`axe finds no violations on the pinned opening at any stop (${theme})`, async ({ page }) => {
    test.setTimeout(60_000);
    await page.emulateMedia({ colorScheme: theme });
    await withoutScene(page);
    await page.goto("/");
    await expect(page.locator("html")).toHaveAttribute("data-journey-live", "");
    const found: string[] = [];
    for (const [i, t] of stops.entries()) {
      await rest(page, t);
      const { violations, passes } = await new AxeBuilder({ page }).include("[data-opening]").withTags(tags).analyze();
      expect(passes.length, `stop ${i}`).toBeGreaterThan(10);
      found.push(...violations.map((v) => `stop ${i}: ${v.id}: ${v.nodes.length} (${v.nodes[0]?.target.join(" ")})`));
    }
    expect(found).toEqual([]);
  });
}

// A phone's opening has its own words and player (src/styles/phone.css).
test.describe("on a phone", () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
  for (const theme of ["dark", "light"] as const) {
    test(`axe finds no violations anywhere on the page (${theme})`, async ({ page }) => {
      await page.emulateMedia({ colorScheme: theme, reducedMotion: "reduce" });
      await page.goto("/");
      await ready(page);
      await expect(page.locator(".shapes [data-seg]")).toHaveAttribute("data-glide-on", "");
      // (The row of cards is turned with the buttons under it, which axe can't know: below.spec.ts presses them.)
      const all = await new AxeBuilder({ page }).withTags(tags).disableRules(["target-size", "scrollable-region-focusable"]).analyze();
      const scrolled = await new AxeBuilder({ page }).withRules(["scrollable-region-focusable"]).exclude("[data-cards]").analyze();
      expect([...all.violations, ...scrolled.violations].map((v) => `${v.id}: ${v.nodes.length} (${v.nodes[0]?.target.join(" ")})`)).toEqual([]);
    });
    test(`axe finds no violations on the opening at any stop, its player, its sheet or its list of sections (${theme})`, async ({ page }) => {
      test.setTimeout(60_000);
      await page.emulateMedia({ colorScheme: theme });
      await withoutScene(page);
      await page.goto("/");
      await expect(page.locator("html")).toHaveAttribute("data-journey-live", "");
      const found: string[] = [];
      const check = async (at: string, part: string) => {
        const { violations, passes } = await new AxeBuilder({ page }).include(part).withTags(tags).analyze();
        expect(passes.length, at).toBeGreaterThan(8);
        found.push(...violations.map((v) => `${at}: ${v.id}: ${v.nodes.length} (${v.nodes[0]?.target.join(" ")})`));
      };
      for (const [i, t] of stops.entries()) {
        await rest(page, t);
        await check(`stop ${i}`, "[data-opening]");
      }
      await page.locator("[data-secs]").tap();
      await check("the sections", "[data-site-bar]");
      await page.keyboard.press("Escape");
      await page.getByRole("button", { name: /^Open player/ }).last().tap();
      // Once it has come up: half-way its words lie over the page.
      await expect(page.locator("#player")).toBeVisible();
      await expect.poll(() => page.locator("#player").evaluate((e) => e.getAnimations({ subtree: true }).filter((a) => !(a instanceof CSSAnimation) && a.playState === "running").length)).toBe(0);
      await check("the sheet", "#player");
      await page.getByRole("button", { name: "Song credits" }).tap();
      await check("the credits", "#player-credit");
      expect(found).toEqual([]);
    });
  }
});

/** Goes to a place in the journey, 0 to 1, and waits until the stage rests there. */
async function rest(page: Page, t: number) {
  await page.evaluate((t) => {
    const el = document.querySelector<HTMLElement>(".journey")!;
    scrollTo(0, el.offsetTop + t * (el.offsetHeight - innerHeight));
  }, t);
  await expect.poll(() => page.evaluate(async () => {
    const read = () => [...document.querySelectorAll(".j-stage > *")].map((e) => e.getAttribute("style")).join();
    const before = read();
    for (let i = 0; i < 5; i++) await new Promise(requestAnimationFrame);
    return read() === before;
  })).toBe(true);
}
