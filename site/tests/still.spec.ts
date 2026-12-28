import { expect, test, type Page } from "@playwright/test";
import { withoutScene } from "./helpers";
import { live, useStage } from "./stage";

// The opening's first picture is a still until its 3D scene is there, and the scene draws the same
// one: whatever the window's shape, nothing in it moves when the scene takes over (camera.ts,
// journey.css --picture-at). Both are photographed with only the picture showing, made small and
// slid over each other: they lie exactly on each other, or one is somewhere else.
const bare = "body > *:not(main), .j-stage > *:not(.view, canvas), .j-stage .view > :not(canvas) { visibility: hidden !important }";

async function photograph(page: Page) {
  await page.addStyleTag({ content: bare });
  return (await page.screenshot()).toString("base64");
}

/** How far the second picture has to be moved to lie on the first, in px of the window, by parts of
 *  it: the most any part with something in it has to. */
const apart = (page: Page, shots: string[]) =>
  page.evaluate(async (shots) => {
    const wide = 640;
    const [a, b] = await Promise.all(shots.map(async (shot) => {
      const image = new Image();
      image.src = `data:image/png;base64,${shot}`;
      await image.decode();
      const c = new OffscreenCanvas(wide, Math.round((wide * image.height) / image.width)).getContext("2d")!;
      c.filter = "blur(0.8px)";
      c.drawImage(image, 0, 0, c.canvas.width, c.canvas.height);
      const { data, height } = c.getImageData(0, 0, wide, c.canvas.height);
      return { height, light: Float32Array.from({ length: wide * height }, (_, i) => data[i * 4] + data[i * 4 + 1] + data[i * 4 + 2]) };
    }));
    const size = 64, reach = 12;
    const off: number[] = [];
    for (let y = reach; y + size + reach <= a.height; y += size) for (let x = reach; x + size + reach <= wide; x += size) {
      let [sum, squares] = [0, 0];
      for (let j = 0; j < size; j++) for (let i = 0; i < size; i++) {
        const v = a.light[(y + j) * wide + x + i];
        sum += v;
        squares += v * v;
      }
      // (A part of the wall alone has nothing to go by.)
      if (squares / size ** 2 - (sum / size ** 2) ** 2 < 900) continue;
      let least = Infinity, best = 0;
      for (let dy = -reach; dy <= reach; dy++) for (let dx = -reach; dx <= reach; dx++) {
        let d = 0;
        for (let j = 0; j < size; j += 2) for (let i = 0; i < size; i += 2) d += Math.abs(a.light[(y + j) * wide + x + i] - b.light[(y + dy + j) * wide + x + dx + i]);
        if (d < least) [least, best] = [d, Math.hypot(dx, dy)];
      }
      off.push(best);
    }
    off.sort((p, q) => p - q);
    return { parts: off.length, middle: (off[off.length >> 1] * innerWidth) / wide };
  }, shots);

for (const [width, height, colorScheme] of [[2560, 1270, "dark"], [1280, 1024, "light"], [1600, 900, "light"], [3440, 1440, "dark"]] as const)
  test(`the still and the scene are one picture at ${width}x${height} (${colorScheme})`, async ({ browser, baseURL }) => {
    test.setTimeout(90_000);
    const shots: string[] = [];
    for (const kind of ["still", "scene"]) {
      const context = await browser.newContext({ baseURL, viewport: { width, height }, colorScheme, bypassCSP: true });
      const page = await context.newPage();
      if (kind === "still") await withoutScene(page);
      await page.goto("/");
      await live(page);
      if (kind === "scene") {
        await useStage(page);
        await expect(page.locator(".journey canvas")).toHaveClass(/drawn/, { timeout: 40_000 });
        // (It comes in over the still, and its last drawing is the sharp one.)
        await page.waitForTimeout(2000);
      } else await expect.poll(() => page.evaluate(() => performance.getEntriesByType("resource").some((e) => /still-poster/.test(e.name) && (e as PerformanceResourceTiming).responseEnd > 0))).toBe(true);
      shots.push(await photograph(page));
      if (kind === "scene") {
        const { parts, middle } = await apart(page, shots);
        expect(parts).toBeGreaterThan(4);
        // (The least it can tell is one pixel of the small pictures.)
        expect(middle).toBeLessThan((1.2 * width) / 640);
      }
      await context.close();
    }
  });
