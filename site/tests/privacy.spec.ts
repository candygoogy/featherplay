import { expect, test } from "@playwright/test";
import { ready } from "./helpers";
import { useStage } from "./stage";

// The privacy rule: no trackers, no cookies, nothing fetched from anywhere else.
for (const path of ["/", "/method", "/no-such-page"]) {
  test(`${path} makes no requests to other origins and sets no cookies`, async ({ page, context, baseURL }) => {
    const origin = new URL(baseURL!).origin;
    const foreign: string[] = [];
    page.on("request", (r) => {
      const u = new URL(r.url());
      if (u.protocol.startsWith("http") && u.origin !== origin) foreign.push(r.url());
    });
    await page.goto(path);
    await ready(page);
    if (path === "/") {
      // The scene and its files too.
      await useStage(page);
      await expect(page.locator("canvas.drawn")).toHaveCount(1, { timeout: 20_000 });
      // Play with the demo a little: still nothing leaves the page.
      await page.locator("[data-window] .bar .fp-play").click();
      await page.evaluate(() => scrollTo({ top: document.body.scrollHeight, behavior: "instant" }));
      await ready(page);
    }
    expect(foreign).toEqual([]);
    expect(await context.cookies()).toEqual([]);
    expect(await page.evaluate(() => document.cookie)).toBe("");
  });
}
