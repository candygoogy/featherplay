import { expect, test, type Page } from "@playwright/test";
import { readdirSync } from "node:fs";
import { stops } from "../src/scene/path";
import { wranglerPort } from "../playwright.config";
import { ownClock, steady, watch } from "./helpers";
import { to, useStage } from "./stage";
import type { Scene } from "../src/scene/scene";

// The opening's 3D scene on its own: the build's own script, opened in a canvas of the test's over
// the home page. (Reduced motion keeps the page's own scene away; the songs' grounds are its CSS.)
const script = () => `/_astro/${readdirSync(new URL("../dist/_astro/", import.meta.url)).find((f) => /^scene\.[\w-]+\.js$/.test(f))}`;

declare global {
  interface Window {
    scene?: Scene;
    beforeDeviceCheck: AbortController;
    draws: number;
    told: string[];
    keep?: boolean;
    last: Record<number, number[]>;
  }
}

// A software renderer draws these in CI (playwright.config.ts): a small frame keeps each one
// quick, and compiling the shaders there takes a while.
test.use({ viewport: { width: 480, height: 270 } });
const canvas = (page: Page) => page.locator("canvas#alone");

/** Opens the scene as the page does, and starts it. What it answered. */
async function open(page: Page, progress = 0) {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/");
  return page.evaluate(async ([script, progress]) => {
    const { openScene, sceneSongs } = (await import(script)) as typeof import("../src/scene/scene");
    const canvas = Object.assign(document.createElement("canvas"), { id: "alone" });
    canvas.style.cssText = "position:fixed;inset:0;z-index:99;width:100%;height:100%";
    document.body.append(canvas);
    window.told = [];
    const opened = await openScene(canvas, { songs: sceneSongs(), progress, onLost: () => window.told.push("lost"), onRestored: () => window.told.push("restored") });
    if (!opened.ok) return opened.reason;
    window.scene = opened.scene;
    opened.scene.start();
    return "drawn";
  }, [script(), progress] as const);
}

/** The picture at each place: its GL error, how far its greens spread, and their sum. */
const pictures = (page: Page, places: number[]) =>
  page.evaluate((places) => {
    const gl = document.querySelector<HTMLCanvasElement>("#alone")!.getContext("webgl2")!;
    const { drawingBufferWidth: w, drawingBufferHeight: h } = gl;
    return places.map((t) => {
      window.scene!.setProgress(t);
      window.scene!.draw();
      const pixels = new Uint8Array(w * h * 4);
      gl.readPixels(0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
      const light = [...pixels.filter((_, i) => i % 4 === 1)];
      return { error: gl.getError(), spread: Math.max(...light.filter((_, i) => i % 7 === 0)) - Math.min(...light.filter((_, i) => i % 7 === 0)), sum: light.reduce((a, b) => a + b, 0) };
    });
  }, places);

test("draws a picture at every stop, and nothing while it rests", async ({ page }) => {
  // Every frame ends with the lens pass, so counting full-screen draws counts frames (two each).
  await page.addInitScript(() => {
    window.draws = 0;
    const draw = WebGL2RenderingContext.prototype.drawArrays;
    WebGL2RenderingContext.prototype.drawArrays = function (...args) {
      window.draws++;
      draw.apply(this, args);
    };
  });
  expect(await open(page)).toBe("drawn");

  const seen = await pictures(page, [0, 0.312, 0.61, 0.855, 1]);
  for (const { error, spread } of seen) {
    expect(error).toBe(0);
    expect(spread).toBeGreaterThan(40);
  }
  expect(new Set(seen.map((p) => p.sum)).size, "each stop is another picture").toBe(5);

  const frames = (ms: number) => page.evaluate(async (ms) => {
    const before = window.draws;
    await new Promise((r) => setTimeout(r, ms));
    return window.draws - before;
  }, ms);
  // (At rest: a slow machine draws its last picture again, whole, 300 ms after the others.)
  await expect.poll(() => frames(400)).toBe(0);
  await page.evaluate(() => window.scene!.setProgress(0.7));
  await expect.poll(() => page.evaluate(() => window.draws)).toBeGreaterThan(10);
  await expect.poll(() => frames(400)).toBe(0);
  // Unchanged resize, framing, progress, light or song do not redraw a resting scene.
  await page.evaluate(() => {
    window.scene!.resize();
    window.scene!.frame(undefined);
    window.scene!.setProgress(0.7);
    window.scene!.setLight(0);
    window.scene!.setSong(0);
  });
  expect(await frames(200)).toBe(0);
  // Out of sight it doesn't draw whatever changes, and catches up when it's back.
  await canvas(page).evaluate((c) => (c.style.translate = "0 200vh"));
  await page.waitForTimeout(100);
  await page.evaluate(() => window.scene!.setProgress(0.2));
  expect(await frames(200)).toBe(0);
  // (Counted from before it's back: the one frame may be drawn by the time that is told.)
  const hidden = await page.evaluate(() => window.draws);
  await canvas(page).evaluate((c) => (c.style.translate = "none"));
  await expect.poll(() => page.evaluate(() => window.draws)).toBeGreaterThan(hidden);
  // Nor once stopped.
  await page.evaluate(() => (window.scene!.stop(), window.scene!.setSong(3)));
  expect(await frames(200)).toBe(0);
});

test("asks for no more pictures while the last ones are still being drawn, then draws the last place asked for", async ({ page }) => {
  // A GPU that has finished nothing while `busy`, and is quick otherwise, as far as the scene can tell. (After
  // smaller pictures it would draw the last once more, whole.)
  await ownClock(page);
  await page.addInitScript(() => {
    window.draws = 0;
    const { drawArrays, clientWaitSync } = WebGL2RenderingContext.prototype;
    WebGL2RenderingContext.prototype.drawArrays = function (...args) {
      window.draws++;
      drawArrays.apply(this, args);
    };
    WebGL2RenderingContext.prototype.clientWaitSync = function (...args) {
      return (window as unknown as { busy?: boolean }).busy ? this.TIMEOUT_EXPIRED : clientWaitSync.apply(this, args);
    };
  });
  expect(await open(page)).toBe("drawn");
  const drawn = await page.evaluate(async () => {
    const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
    await wait(1500);
    (window as unknown as { busy: boolean }).busy = true;
    window.draws = 0;
    for (let t = 0.01; t < 0.6; t += 0.01) {
      window.scene!.setProgress(t);
      await new Promise(requestAnimationFrame);
    }
    window.scene!.setProgress(0.6);
    await wait(300);
    const behind = window.draws;
    (window as unknown as { busy: boolean }).busy = false;
    await wait(1500);
    return { behind: behind / 2, after: window.draws / 2 };
  });
  expect(drawn.behind, "pictures asked for in 60 frames").toBeLessThanOrEqual(2);
  expect(drawn.after, "and one of the last place asked for").toBe(drawn.behind + 1);
});

test("a hidden tab has no timer of the scene's running, and the picture is whole again once it's seen", async ({ page }) => {
  await page.addInitScript(() => {
    const w = window as unknown as { looks: number; slow: number };
    [w.looks, w.slow, window.draws] = [0, 0, 0];
    const { fenceSync, clientWaitSync, drawArrays } = WebGL2RenderingContext.prototype;
    const ends = new Map<WebGLSync, number>();
    let end = 0;
    // A whole picture (960 px here) takes `slow` ms, one after the other, as far as the scene can tell.
    WebGL2RenderingContext.prototype.fenceSync = function (...args) {
      const mark = fenceSync.apply(this, args)!;
      end = Math.max(end, performance.now()) + w.slow * (this.canvas.width / 960) ** 2;
      ends.set(mark, end);
      return mark;
    };
    WebGL2RenderingContext.prototype.clientWaitSync = function (...args) {
      w.looks++;
      return performance.now() < ends.get(args[0])! ? this.TIMEOUT_EXPIRED : clientWaitSync.apply(this, args);
    };
    WebGL2RenderingContext.prototype.drawArrays = function (...args) {
      window.draws++;
      drawArrays.apply(this, args);
    };
  });
  expect(await open(page)).toBe("drawn");
  const seen = await page.evaluate(async () => {
    const w = window as unknown as { looks: number; slow: number };
    const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
    const see = (hidden: boolean) => {
      Object.defineProperty(document, "hidden", { configurable: true, value: hidden });
      document.dispatchEvent(new Event("visibilitychange"));
    };
    const c = document.querySelector<HTMLCanvasElement>("#alone")!;
    await wait(1200);
    const whole = c.width;
    // Slow enough for smaller pictures, then hidden in the middle of a move.
    w.slow = 80;
    for (let t = 0.2; t < 0.33; t += 0.001) {
      window.scene!.setProgress(t);
      await new Promise(requestAnimationFrame);
    }
    const moving = c.width;
    window.scene!.setProgress(0.34);
    await new Promise(requestAnimationFrame);
    see(true);
    const before = { looks: w.looks, draws: window.draws };
    await wait(900);
    const during = { looks: w.looks - before.looks, draws: window.draws - before.draws, width: c.width };
    see(false);
    await wait(2500);
    return { whole, moving, during, after: c.width };
  });
  expect(seen.moving, "smaller while it moved").toBeLessThan(seen.whole);
  expect(seen.during).toEqual({ looks: 0, draws: 0, width: seen.moving });
  expect(seen.after, "whole where it stopped").toBe(seen.whole);
});

test("a machine too slow for whole pictures gets smaller ones of the same while the scene moves, and a whole one where it stops", async ({ page }) => {
  // A picture takes 80 ms at full size, as far as the scene can tell, on any machine.
  await ownClock(page);
  await page.addInitScript(() => {
    const { fenceSync, drawArrays, drawElementsInstanced } = WebGL2RenderingContext.prototype;
    // (Only the pictures looked at are drawn for real: a hundred take half a minute without a graphics card.)
    WebGL2RenderingContext.prototype.drawArrays = function (...args) { if (window.keep) drawArrays.apply(this, args); };
    WebGL2RenderingContext.prototype.drawElementsInstanced = function (...args) { if (window.keep) drawElementsInstanced.apply(this, args); };
    const ends = new Map<WebGLSync, number>();
    const thumb = Object.assign(document.createElement("canvas"), { width: 160, height: 90 }).getContext("2d", { willReadFrequently: true })!;
    window.last = {};
    let end = 0;
    // (Called as soon as a picture is drawn, so it can still be read.)
    WebGL2RenderingContext.prototype.fenceSync = function (...args) {
      const mark = fenceSync.apply(this, args)!;
      const c = this.canvas as HTMLCanvasElement;
      end = Math.max(end, performance.now()) + 80 * (c.width / c.clientWidth / 1.32) ** 2;
      ends.set(mark, end);
      if (window.keep) {
        thumb.drawImage(c, 0, 0, 160, 90);
        window.last[c.width] = [...thumb.getImageData(0, 0, 160, 90).data];
      }
      return mark;
    };
    WebGL2RenderingContext.prototype.clientWaitSync = function (...args) {
      return performance.now() < ends.get(args[0])! ? this.TIMEOUT_EXPIRED : this.ALREADY_SIGNALED;
    };
  });
  await page.setViewportSize({ width: 800, height: 450 });
  expect(await open(page)).toBe("drawn");
  const width = () => canvas(page).evaluate((c: HTMLCanvasElement) => c.width);
  const whole = Math.round(1.32 * (await canvas(page).evaluate((c) => c.clientWidth)));
  const moving = await page.evaluate(async () => {
    const step = () => new Promise(requestAnimationFrame);
    for (let t = 0; t < 1; t += 0.01) {
      window.scene!.setProgress(t);
      await step();
    }
    // (At the end only its fine grid is left, which would show as another at another size.)
    window.keep = true;
    window.scene!.setProgress(1);
    await step();
    await step();
    return document.querySelector<HTMLCanvasElement>("#alone")!.width;
  });
  expect(moving).toBeLessThan(whole);
  await expect.poll(width).toBe(whole);
  const [small, large] = await page.evaluate((sizes) => sizes.map((w) => window.last[w]), [moving, whole]);
  expect(new Set(large).size, "the shades in the picture").toBeGreaterThan(20);
  expect(small.reduce((sum, v, i) => sum + Math.abs(v - large[i]), 0) / small.length, "how far the two are apart, of 255").toBeLessThan(0.8);
});

test("says when the GPU has dropped the scene, and draws the same picture again when it's back", async ({ page }) => {
  expect(await open(page, 0.61)).toBe("drawn");
  const [before] = await pictures(page, [0.61]);
  await canvas(page).evaluate((c: HTMLCanvasElement) => {
    const lose = c.getContext("webgl2")!.getExtension("WEBGL_lose_context")!;
    window.addEventListener("back", () => lose.restoreContext());
    lose.loseContext();
  });
  const told = () => page.evaluate(() => window.told.join());
  await expect.poll(told).toBe("lost");
  await page.evaluate(() => window.dispatchEvent(new Event("back")));
  await expect.poll(told, { timeout: 20_000 }).toBe("lost,restored");
  expect(await pictures(page, [0.61])).toEqual([before]);
});

test("without WebGL2 it says so, and its files are never asked for", async ({ page }) => {
  const asked: string[] = [];
  page.on("request", (r) => asked.push(new URL(r.url()).pathname));
  await page.addInitScript(() => (HTMLCanvasElement.prototype.getContext = () => null));
  expect(await open(page, 0.31)).toBe("unsupported");
  expect(asked).toContain(script());
  expect(asked.filter((p) => p.startsWith("/scene/") && !/\/(still-|grid\.)/.test(p))).toEqual([]);
});

test("the build's own script opens and draws under the site's Content-Security-Policy", async ({ page }) => {
  const answer = await page.goto(`http://127.0.0.1:${wranglerPort}/credits`);
  expect(answer?.headers()["content-security-policy"]).toContain("script-src 'self'");
  const result = await page.evaluate(async (url) => {
    const blocked: string[] = [];
    document.addEventListener("securitypolicyviolation", (e) => blocked.push(`${e.effectiveDirective} ${e.blockedURI}`));
    // (The songs are in the home page: its script reads them there.)
    const home = new DOMParser().parseFromString(await (await fetch("/")).text(), "text/html");
    document.body.append(home.querySelector("template[data-songs]")!);
    const { openScene } = await import(url);
    const white = [1, 1, 1];
    const song = { cover: "/covers/origami.avif", dye: white, glaze: white, ground: { dark: white, light: white } };
    const opened = await openScene(document.body.appendChild(document.createElement("canvas")), { songs: [song] });
    if (opened.ok) opened.scene.draw();
    return { blocked, opened: opened.ok ? "drawn" : `${opened.reason}: ${opened.error}` };
  }, script());
  expect(result).toEqual({ blocked: [], opened: "drawn" });
});

for (const [renderer, software] of [["SwiftShader", true], ["Microsoft Basic Render Driver", true], ["hardware", false]] as const)
  test(`the opening on ${renderer} ${software ? "waits for use and lets the first scroll through" : "draws before any input"}`, async ({ page }) => {
    await page.setViewportSize({ width: 800, height: 480 });
    // Both kinds of software renderer can grant the strict request. Exercise the built worker
    // with its device fixed, whatever the machine drawing the scene for this test.
    await page.route(/\/_astro\/device[.-][\w-]+\.js$/, async (route) => {
      const source = await route.fetch();
      const device = `OffscreenCanvas.prototype.getContext = () => ({ getExtension: () => ({}), getParameter: () => "${renderer}" });`;
      await route.fulfill({ response: source, body: device + await source.text() });
    });
    const checked = new Promise<void>((done) => page.once("worker", (w) => w.once("close", () => done())));
    await page.addInitScript(() => {
      // Input before the scene import finishes bypasses the device worker entirely.
      // Keep this page idle until the check finishes, even if the pointer moves or
      // the browser reports a scroll that left the page at the top.
      window.beforeDeviceCheck = new AbortController();
      const idle = (e: Event) => {
        if (!scrollY) e.stopImmediatePropagation();
      };
      for (const type of ["pointermove", "scroll"]) addEventListener(type, idle, { signal: window.beforeDeviceCheck.signal });
      const get = HTMLCanvasElement.prototype.getContext as (this: HTMLCanvasElement, ...a: unknown[]) => unknown;
      window.draws = 0;
      HTMLCanvasElement.prototype.getContext = function (this: HTMLCanvasElement, ...a: unknown[]) {
        if (a[0] === "webgl2") window.draws++;
        return get.apply(this, a);
      } as typeof HTMLCanvasElement.prototype.getContext;
    });
    let release = () => {};
    const held = new Promise<void>((r) => { release = r; });
    if (software) await page.route("**/scene/cells.*", async (r) => (await held, r.continue()));
    await page.goto("/");
    await checked;
    await page.evaluate(() => window.beforeDeviceCheck.abort());
    const own = page.locator("[data-opening] canvas");
    if (software) {
      expect(await page.evaluate(() => window.draws)).toBe(0);
      await to(page, stops[1]);
      await expect(own).not.toHaveClass(/drawn/);
      await expect(page.locator(".journey .view")).toHaveAttribute("style", /still-tray/);
      await own.evaluate((c) => {
        const view = getComputedStyle(c.parentElement!);
        const crop = () => [view.backgroundPosition, view.backgroundSize].join();
        const before = crop();
        window.told = [];
        const check = () => {
          if (getComputedStyle(c).opacity === "1") return;
          if (crop() !== before) window.told.push(crop());
          requestAnimationFrame(check);
        };
        check();
      });
      release();
    }
    await expect(own).toHaveClass(/drawn/, { timeout: 20_000 });
    expect(await page.evaluate(() => window.draws)).toBe(1);
    if (software) {
      await expect(own).toHaveCSS("opacity", "1");
      expect(await page.evaluate(() => window.told), "changes of crop during the fade").toEqual([]);
      await expect(page.locator(".journey .ticks a").nth(1)).toHaveAttribute("aria-current", "step");
    }
  });

test("the first wheel turn can finish and the scene opens even if the device check never answers", async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 480 });
  await page.route(/\/_astro\/device[.-][\w-]+\.js$/, (r) => r.fulfill({ contentType: "text/javascript", body: "onmessage = () => {};" }));
  const checking = page.waitForEvent("worker");
  await page.goto("/");
  await checking;
  const at = await page.evaluate(async () => {
    const journey = document.querySelector<HTMLElement>(".journey")!;
    const stage = journey.querySelector<HTMLElement>(".j-stage")!;
    const canvas = stage.querySelector("canvas")!;
    const opening = new Promise<number>((resolve) => {
      const get = canvas.getContext.bind(canvas);
      canvas.getContext = ((type: string, options: unknown) => {
        if (type === "webgl2") resolve((scrollY - journey.offsetTop) / (journey.offsetHeight - stage.offsetHeight));
        return get(type, options);
      }) as typeof get;
    });
    stage.dispatchEvent(new WheelEvent("wheel", { bubbles: true, cancelable: true, deltaY: 100 }));
    return opening;
  });
  expect(at).toBeCloseTo(stops[1], 3);
  await expect(page.locator("[data-opening] canvas")).toHaveClass(/drawn/, { timeout: 20_000 });
});

// The page's own scene. (Here, not in csp.spec.ts: with other tests beside it a software renderer is
// slow enough for the page to change to its stills.)
test("the opening's scene draws, changes song and theme and runs to its end under the CSP", async ({ page }) => {
  test.setTimeout(60_000);
  await page.setViewportSize({ width: 800, height: 480 });
  await steady(page);
  const problems = await watch(page);
  const device = page.waitForEvent("worker");
  const res = await page.goto(`http://127.0.0.1:${wranglerPort}/`);
  expect(res?.headers()["content-security-policy"]).toContain("script-src");
  const own = page.locator("[data-opening] canvas");
  await device;
  await useStage(page);
  await expect(own).toHaveClass(/drawn/, { timeout: 30_000 });
  await page.keyboard.press("3");
  await page.locator("[data-site-bar] [data-theme-toggle]").click();
  for (const t of stops) {
    await page.evaluate((t) => scrollTo(0, t * (document.querySelector<HTMLElement>(".journey")!.offsetHeight - innerHeight)), t);
    await page.waitForTimeout(400);
  }
  await expect(page.locator("[data-opening] .deck")).toBeInViewport();
  await expect(own).toHaveClass(/drawn/);
  expect(await problems()).toEqual([]);
});

test("no edge crosses the wall behind the words among the pixels, whatever is on the cover", async ({ page }) => {
  // The strongest step from one row to a few below it that every column of the wall takes the same
  // way: by day and by night on a phone's frame, by day over the player on a wide one.
  test.setTimeout(90_000);
  // Whole pictures all through: as far as the scene can tell none is ever finished, so none took too
  // long. (Where a machine is slow it draws smaller ones, on which the same few rows span three times as
  // much of the wall.)
  await page.addInitScript(() => {
    WebGL2RenderingContext.prototype.clientWaitSync = function () { return this.TIMEOUT_EXPIRED; };
  });
  await page.setViewportSize({ width: 270, height: 584 });
  expect(await open(page, 0.855)).toBe("drawn");
  const steps = (light: number, from: number, to: number, left: number, right: number) =>
    page.evaluate(async ([light, from, to, left, right]) => {
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
      const gl = document.querySelector<HTMLCanvasElement>("#alone")!.getContext("webgl2")!;
      const found: number[] = [];
      window.scene!.setLight(light);
      for (let song = 0; song < 6; song++) {
        window.scene!.setSong(song, true);
        window.scene!.draw();
        const { drawingBufferWidth: w, drawingBufferHeight: h } = gl;
        const pixels = new Uint8Array(w * h * 4);
        gl.readPixels(0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
        const columns = Array.from({ length: 12 }, (_, i) => Math.round(w * (left + ((right - left) * i) / 11)));
        // (Eight pixels across and three down, for the grain; the rows from the foot, as WebGL counts.)
        const shade = (x: number, y: number, c: number) => {
          let sum = 0;
          for (let i = 0; i < 24; i++) sum += pixels[4 * (w * (y - (i % 3)) + x + (i >> 3)) + c];
          return sum / 24;
        };
        let most = 0;
        for (let y = Math.round(h * (1 - from)); y > h * (1 - to); y--)
          for (let c = 0; c < 3; c++) {
            const by = columns.map((x) => shade(x, y - 6, c) - shade(x, y, c)).sort((a, b) => a - b);
            most = Math.max(most, by[1], -by.at(-2)!);
          }
        found.push(+most.toFixed(1));
      }
      return found;
    }, [light, from, to, left, right] as const);
  const wall = { day: await steps(1, 0.12, 0.55, 0.02, 0.96), night: await steps(0, 0.12, 0.55, 0.02, 0.96) };
  await page.setViewportSize({ width: 640, height: 360 });
  const wide = await steps(1, 0.06, 0.4, 0.34, 0.66);
  expect(await page.evaluate(() => window.scene!.quick), "whole pictures").toBe(true);
  for (const [name, all] of Object.entries({ ...wall, wide })) expect(Math.max(...all), `${name}: ${all}`).toBeLessThan(4);
});
