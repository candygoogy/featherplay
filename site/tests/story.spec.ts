import { expect, test, type Page } from "@playwright/test";
import { flick, grip, laidOut, wake, windowBox } from "./helpers";
import { demoStart, songs } from "../src/data/songs";
import { LEN, MOVE_MS, RESTS } from "../src/scripts/story-math";
import { useStage } from "./stage";

const [, WHOLE, NARROW] = RESTS;
test.use({ viewport: { width: 1440, height: 900 } });

const origin = (page: Page) => page.locator("[data-stage]").evaluate((el) => Math.round(el.getBoundingClientRect().top + scrollY));
/** Wait for the page and the picture independently. A slow frame alone
 *  can hold the window in one place for a quarter of a second. */
const at = async (page: Page, offset: number) => {
  const y = (await origin(page)) + offset;
  await page.evaluate((y) => scrollTo(0, y), y);
  await expect.poll(() => page.evaluate(() => scrollY)).toBe(y);
  await expect
    .poll(() =>
      page.evaluate(
        () =>
          new Promise<boolean>((r) => {
            const el = document.querySelector<HTMLElement>("[data-window]")!;
            const read = () => `${el.style.transform}|${el.style.opacity}|${el.style.width}`;
            const a = read();
            const t0 = performance.now();
            let frames = 0;
            const look = () => {
              if (++frames < 6 || performance.now() - t0 < 250) return void requestAnimationFrame(look);
              r(read() === a && !el.getAnimations().length);
            };
            requestAnimationFrame(look);
          }),
      ),
    )
    .toBe(true);
};
const appWidth = (page: Page) => page.locator("[data-window] [data-replica]").evaluate((r) => r.clientWidth);
const capOpacity = (page: Page, i: number) => page.locator(`[data-cap="${i}"]`).evaluate((c) => Number(getComputedStyle(c).opacity));
/** Scrolls to `y` and reads the window's change of shape in the page as it starts: it is over in
 *  half a second, which can be gone between two calls from here. */
const morphing = (page: Page, y: number) =>
  page.evaluate(
    (y) =>
      new Promise<{ width: number; ghost: number; copies: number; cover: number; bar: number; title: number }>((done) => {
        const w = document.querySelector<HTMLElement>("[data-window]")!;
        const ghost = document.querySelector<HTMLElement>("[data-ghost]")!;
        const op = (el: Element) => Number(getComputedStyle(el).opacity);
        const seen = new MutationObserver(() => {
          if (!w.hasAttribute("data-morph")) return;
          seen.disconnect();
          const part = (sel: string) => op(w.querySelector(sel)!);
          done({
            width: w.querySelector("[data-replica]")!.clientWidth,
            ghost: op(ghost),
            copies: ghost.querySelectorAll(".morph-copy").length,
            cover: part(".np-cover"),
            bar: part(".bar"),
            title: part(".titlebar"),
          });
        });
        seen.observe(w, { attributeFilter: ["data-morph"] });
        scrollTo(0, y);
      }),
    y,
  );
const inViewport = async (page: Page, label: string) => {
  const b = await windowBox(page);
  const vp = page.viewportSize()!;
  expect(b.x, label).toBeGreaterThanOrEqual(-0.5);
  expect(b.y, label).toBeGreaterThanOrEqual(-0.5);
  expect(b.x + b.width, label).toBeLessThanOrEqual(vp.width + 0.5);
  expect(b.y + b.height, label).toBeLessThanOrEqual(vp.height + 0.5);
};

test("the window takes the three holds: whole and large, the app's real narrow layout, then into the tray with the song still playing", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  await expect(page.locator("html")).toHaveAttribute("data-story", "");
  const home = await windowBox(page);

  await at(page, WHOLE);
  const whole = await windowBox(page);
  expect(whole.width).toBeGreaterThan(home.width);
  expect(Math.abs(whole.x + whole.width / 2 - 720)).toBeLessThan(2);
  expect(await appWidth(page)).toBeGreaterThanOrEqual(1100);
  expect(await capOpacity(page, 0)).toBe(1);
  await inViewport(page, "whole");

  await at(page, NARROW);
  expect(await appWidth(page)).toBe(480);
  await expect(page.locator("[data-window] [data-queue]")).toBeHidden();
  expect(await capOpacity(page, 1)).toBe(1);
  expect(await capOpacity(page, 0)).toBe(0);
  await inViewport(page, "narrow");
  // At rest in a hold the window is the app, there to use.
  expect(await page.locator("[data-window]").evaluate((w) => w.inert)).toBe(false);

  await at(page, LEN);
  expect(await page.locator("[data-window]").evaluate((w) => Number(getComputedStyle(w).opacity))).toBe(0);
  expect(await page.locator("[data-window]").evaluate((w) => w.inert)).toBe(true);
  await expect(page.locator("#fly-song")).toBeVisible();
  expect(await capOpacity(page, 2)).toBe(1);

  await at(page, 0);
  const back = await windowBox(page);
  expect(Math.round(back.width)).toBe(Math.round(home.width));
  await expect(page.locator("#fly-song")).toBeHidden();
});

test("where the first screen shows the app's narrow layout (1280 x 720), hold 1 shows the whole wide app, resized to it, and the narrow one is home again at the top", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 720 });
  await page.goto("/#app");
  await wake(page);
  const home = await appWidth(page);
  expect(home).toBeLessThanOrEqual(720);
  // Part-way through the first move, with the frame behind the live window.
  expect((await morphing(page, (await origin(page)) + WHOLE)).ghost).toBeGreaterThan(0.5);
  await at(page, WHOLE);
  expect(await appWidth(page)).toBe(1440);
  await inViewport(page, "hold 1 wide at 1280 x 720");
  // Its lyrics at 13 px or more.
  const s = await page.locator("[data-window]").evaluate((w) => w.getBoundingClientRect().width / w.offsetWidth);
  expect(24 * s).toBeGreaterThanOrEqual(13);
  await at(page, 0);
  await expect.poll(() => appWidth(page)).toBe(home);
});

test("the resize starts in the live wide layout and finishes narrow, without making a second window", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  await at(page, WHOLE);
  const win = page.locator("[data-window]");
  const mid = await morphing(page, (await origin(page)) + NARROW);
  expect(mid).toEqual({ width: 1440, ghost: 1, copies: 0, cover: 1, bar: 1, title: 1 });
  // Settled in the narrow hold: the app as it is, nothing of the move left.
  await at(page, NARROW);
  await expect(win).not.toHaveAttribute("data-morph");
  expect(await page.locator("[data-ghost]").evaluate((g) => g.childElementCount)).toBe(0);
  expect(await win.locator("[data-replica]").evaluate((r) => r.style.clipPath)).toBe("");
});

test("the queue is there on every frame as the window becomes narrow and whole again, its covers with it", async ({ page }) => {
  await page.goto("/");
  await at(page, WHOLE);
  const top = await origin(page);
  /** The queue from a song on, each row with its own song's cover. */
  const queue = (from: number) => songs.slice(from).map((s) => `${s.id} ${s.cover}`);
  const at0 = songs.findIndex((s) => s.id === demoStart.songId);
  /** What was painted on each frame of the way to `y` and just after it: how much of the queue, and which picture
   *  each of its rows has (one not there yet is none). With `next`, another song is asked for part-way. */
  const way = (y: number, next = false) =>
    page.evaluate(async ([y, next]) => {
      const w = document.querySelector<HTMLElement>("[data-window]")!;
      const frames: { moving: boolean; copy: boolean; seen: number; covers: string[]; width: number; visible: boolean }[] = [];
      // (Not the lyrics: they are out of sight for the change of layout itself.)
      const shared = [".np-cover", ".bar", ".play", ".caption"].map((s) => w.querySelector<HTMLElement>(s)!);
      let asked = !next;
      const read = () => {
        const moving = w.hasAttribute("data-morph");
        const copy = document.querySelector<HTMLElement>("[data-ghost] .queue .rows");
        const rows = copy?.getClientRects().length ? copy : w.querySelector<HTMLElement>(".queue .rows")!;
        let seen = rows.getClientRects().length ? 1 : 0;
        for (let el: HTMLElement | null = rows; el && el !== document.body; el = el.parentElement) seen *= Number(getComputedStyle(el).opacity);
        const covers = [...rows.querySelectorAll<HTMLElement>("[data-row]")].filter((r) => r.getClientRects().length).map((r) => {
          const i = r.querySelector("img");
          return `${r.dataset.row} ${i?.complete && i.naturalWidth && i.getClientRects().length ? new URL(i.currentSrc).pathname : "none"}`;
        });
        const visible = shared.every((el) => {
          if (!el.isConnected || !el.getBoundingClientRect().width) return false;
          for (let n: HTMLElement | null = el; n && n !== w; n = n.parentElement) {
            if (getComputedStyle(n).visibility !== "visible" || Number(getComputedStyle(n).opacity) < 0.5) return false;
          }
          return true;
        });
        frames.push({ moving, copy: rows === copy, seen, covers, width: w.offsetWidth, visible });
        if (moving && !asked) {
          asked = true;
          w.querySelector<HTMLElement>(".bar [data-act='next']")!.click();
        }
      };
      scrollTo(0, y);
      let after = 0;
      while (after < 6 && frames.length < 600) {
        // (A message comes once the frame has been painted.)
        await new Promise<void>((r) => requestAnimationFrame(() => {
          const { port1, port2 } = new MessageChannel();
          port1.onmessage = () => r();
          port2.postMessage(0);
        }));
        read();
        if (!frames.at(-1)!.moving && frames.some((f) => f.moving)) after++;
      }
      return frames;
    }, [y, next] as const);
  const there = (await way(top + NARROW)).filter((f) => f.moving);
  expect(there[0]).toMatchObject({ copy: false, covers: queue(at0) });
  expect(there.every((f) => f.visible && !f.copy)).toBe(true);
  expect(there.map((f) => f.width).filter((w, i) => w !== there[i - 1]?.width)).toEqual([1440, 480]);
  expect(there[0].seen).toBeGreaterThan(0.8);
  // The live queue recedes before the window changes shape, its covers to the last.
  for (const f of there) if (f.seen > 0) expect(f.covers).toEqual(queue(at0));
  await at(page, NARROW);
  // Back, once as it was and once with another song on the way: the queue is the live one's from the first
  // frame at rest on, whole, and says what plays.
  for (const next of [false, true]) {
    const back = await way(top + WHOLE, next);
    const landed = back.slice(back.findLastIndex((f) => f.moving) + 1);
    expect(back.filter((f) => f.moving).every((f) => f.visible && !f.copy)).toBe(true);
    // The live queue is back before the frame finishes opening.
    expect(back.findLast((f) => f.moving)!.seen).toBeGreaterThan(0.8);
    expect(landed.length).toBeGreaterThan(3);
    for (const f of landed) expect(f).toMatchObject({ copy: false, seen: 1, covers: queue(next ? at0 + 1 : at0) });
    if (!next) {
      await way(top + NARROW);
      await at(page, NARROW);
    }
  }
});

/** Step the frame clock through one resize, including the frames on
 *  either side of the reflow. The page itself is already at narrow. */
const resize = async (page: Page) => {
  await at(page, WHOLE);
  const move = await page.evaluateHandle(async ({ y, duration }) => {
    const frame = requestAnimationFrame.bind(window);
    const start = performance.now();
    let now = start;
    window.requestAnimationFrame = (fn) => frame(() => fn(now));
    scrollTo(0, y);
    await new Promise(frame);
    await new Promise(frame);
    return async (ms: number) => {
      while (now < start + ms) {
        now = Math.min(now + 32, start + ms);
        await new Promise(frame);
      }
      await new Promise(frame);
      if (ms >= duration) window.requestAnimationFrame = frame;
    };
  }, { y: (await origin(page)) + NARROW, duration: MOVE_MS });
  return (fraction: number) => move.evaluate((tick, ms) => tick(ms), fraction * MOVE_MS);
};
const side = 1 / MOVE_MS;

for (const [width, height] of [[1440, 900], [1280, 720]]) {
  test(`the play button and its neighbours take a press all the way through the resize (${width}x${height})`, async ({ page }) => {
    await page.setViewportSize({ width, height });
    await page.goto("/#app");
    await wake(page);
    const step = await resize(page);
    for (const p of [0.35, 0.5 - side, 0.5 + side, 0.65]) {
      await step(p);
      const missed = await page.locator("[data-window] .transport").evaluate((t) =>
        // (Previous has no place in the narrow window's bar: it fades, and the test below holds it.)
        ["toggle", "next"].filter((act) => {
          const b = t.querySelector(`[data-act="${act}"]`)!;
          const r = b.getBoundingClientRect();
          return !b.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
        }),
      );
      expect(missed, `at ${p.toFixed(3)}`).toEqual([]);
    }
  });
}

test("the lyrics wrap again out of sight: at the start of a song, scrolled by hand, and with another song on the way", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  const app = page.locator("[data-window]");
  const seen = () => app.locator(".lyrics").evaluate((l) => Number(getComputedStyle(l).opacity));
  const hidden = async (label: string, change = false) => {
    const step = await resize(page);
    if (change) {
      await step(0.3);
      await app.locator(".bar [data-act='next']").first().evaluate((b: HTMLElement) => b.click());
    }
    for (const p of [0.5 - side, 0.5 + side]) {
      await step(p);
      expect(await appWidth(page)).toBe(p < 0.5 ? 1440 : 480);
      expect(await seen(), label).toBeLessThan(0.02);
    }
    await step(1.01);
    await expect.poll(seen, { message: label }).toBe(1);
  };
  await at(page, WHOLE);
  await app.locator("input[data-seek]").first().focus();
  await page.keyboard.press("Home");
  await hidden("the start");
  await at(page, WHOLE);
  await app.locator(".lyrics .line").nth(8).hover();
  await page.mouse.wheel(0, 200);
  await hidden("by hand");
  await hidden("another song", true);
});

test("a leap across the resize, as the scrollbar makes, never has the lyrics in sight as they wrap again", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  for (const [from, to, width] of [[WHOLE, NARROW, 480], [NARROW, WHOLE, 1440]] as const) {
    await at(page, from);
    // (Read as the layout changes, before that frame is drawn.)
    await page.evaluate(() => {
      const lyrics = document.querySelector("[data-window] .lyrics")!;
      const seen: number[] = ((window as unknown as { wraps: number[] }).wraps = []);
      new ResizeObserver(() => seen.push(Number(getComputedStyle(lyrics).opacity))).observe(lyrics);
    });
    const before = await page.evaluate(() => new Promise<number>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done((window as unknown as { wraps: number[] }).wraps.length)))));
    await at(page, to);
    expect(await appWidth(page)).toBe(width);
    const wraps = await page.evaluate(() => (window as unknown as { wraps: number[] }).wraps);
    expect(wraps.length).toBeGreaterThan(before);
    for (const seen of wraps.slice(before)) expect(seen).toBeLessThan(0.02);
    await expect.poll(() => page.locator("[data-window] .lyrics").evaluate((l) => Number(getComputedStyle(l).opacity))).toBe(1);
  }
});

test("what is in sight at the bar's end takes a press all through the resize, and what has faded doesn't", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  const reach = new Set<string>();
  const advance = await resize(page);
  for (const step of [0.04, 0.12, 0.2, 0.41, 0.5 - side, 0.5, 0.5 + side, 0.59, 0.8, 0.88, 0.96]) {
    await advance(step);
    const parts = await page.locator("[data-window]").evaluate((win) => [
      ".transport [data-act='like']", ".bar .seek input", ".bar-text", ".bar-cover-wrap", ".queue-btn",
      ".transport [data-act='previous']", ".transport [data-act='toggle']", ".transport [data-act='next']",
      ".queue .row[aria-current=true]", ".lyrics-pill", ".bar .more summary", ".lyrics .line[aria-current=true]",
    ].map((selector) => {
      const el = win.querySelector(selector)!;
      let shown = 1;
      // (The seek line's own input is never seen, only what is drawn under it.)
      for (let n = el.matches("input") ? el.parentElement : el; n; n = n.parentElement) shown *= Number(getComputedStyle(n).opacity);
      const b = el.getBoundingClientRect();
      const hit = document.elementFromPoint(b.x + b.width / 2, b.y + b.height / 2);
      const reached = !!hit && (el.contains(hit) || hit.contains(el) && !!hit.closest(".seek, button"));
      return { selector, shown, hit: reached, inBar: !!el.closest(".bar"), visible: el.checkVisibility() };
    }));
    for (const { selector, inBar, visible, shown, hit } of parts) {
      // (The heart and Previous have no place in the narrow window's bar.)
      if ((visible || inBar && !/'(like|previous)'/.test(selector)) && shown > 0.5) expect(hit, `${selector}, ${step}`).toBe(true);
      if (shown < 0.05) expect(hit, `faded ${selector}, ${step}`).toBe(false);
    }
    for (const { shown } of parts) reach.add(shown > 0.5 ? "in sight" : shown < 0.05 ? "faded" : "between");
  }
  expect([...reach]).toEqual(expect.arrayContaining(["in sight", "faded"]));
});

test("a song without lyrics, picked in the middle of the resize, has its cover go on without a snap", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  const without = songs.findIndex((s, i) => i > 0 && !s.lyrics.length && songs[i - 1].lyrics.length > 0);
  await page.goto("/#app");
  await wake(page);
  await page.locator(`#fly-song [data-song="${songs[without - 1].id}"]`).evaluate((b: HTMLElement) => b.click());
  const step = await resize(page);
  await step(0.3);
  await page.locator("[data-window] .bar [data-act='next']").first().evaluate((b: HTMLElement) => b.click());
  await expect(page.locator("[data-window] [data-replica]")).toHaveAttribute("data-has-lyrics", "false");
  const cover = async () => {
    const b = (await page.locator("[data-window] .np-cover").boundingBox())!;
    return [b.x, b.y, b.width];
  };
  await step(0.5 - side);
  const before = await cover();
  expect(await appWidth(page)).toBeGreaterThan(1000);
  await step(0.5 + side);
  expect(await appWidth(page)).toBe(480);
  expect(Math.max(...(await cover()).map((v, i) => Math.abs(v - before[i])))).toBeLessThan(6);
  expect(errors).toEqual([]);
});

for (const [name, width, height] of [["narrower", 1420, 900], ["taller", 1440, 940], ["maximised", 1920, 1080]] as const) {
  test(`the browser window made ${name} on the way: the steps already asked for are still taken`, async ({ page }) => {
    await page.goto("/#app");
    await wake(page);
    await page.mouse.move(60, 400);
    // Three deliberate turns. The page has picked the tray before its move finishes.
    for (const delay of [0, 300, 600]) {
      await page.waitForTimeout(delay);
      await page.mouse.wheel(0, 100);
    }
    const y = (await origin(page)) + LEN;
    await expect.poll(() => page.evaluate(() => scrollY)).toBe(y);
    await page.setViewportSize({ width, height });
    await expect.poll(() => capOpacity(page, 2)).toBe(1);
    expect(await page.evaluate(() => scrollY)).toBe(y);
  });
}

test("one scrollbar jump across the pinned stage passes both intermediate pictures in each direction", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  await laidOut(page);
  const top = await origin(page);
  for (const down of [true, false]) {
    const seen = await page.evaluate(async ({ dest, down }) => {
      const caps = [...document.querySelectorAll<HTMLElement>("[data-cap]")];
      const windowEl = document.querySelector<HTMLElement>("[data-window]")!;
      const fly = document.querySelector("#fly-song")!;
      const order = new Set<number>();
      let gap = false;
      scrollTo(0, dest);
      const start = performance.now();
      while (performance.now() - start < 3000) {
        await new Promise(requestAnimationFrame);
        caps.forEach((cap, i) => {
          if (i < 2 && cap.style.opacity === "1" && !windowEl.hasAttribute("data-morph")) order.add(i);
        });
        if (down && Number(windowEl.style.opacity || 1) < 0.5 && !fly.matches(":popover-open")) gap = true;
        if (order.size === 2 && (!down || caps[2].style.opacity === "1")) break;
      }
      return { order: [...order], gap };
    }, { dest: top + (down ? LEN : 0), down });
    expect(seen).toEqual({ order: down ? [0, 1] : [1, 0], gap: false });
    await at(page, down ? LEN : 0);
  }
});

test("a fast scroll past the opening shows the app and the window resizing, without delaying the page", async ({ page }) => {
  await page.goto("/");
  await wake(page);
  const top = await origin(page);
  // Land beyond the heading, already inside the first hold.
  const fold = Math.round(top + 0.225 * LEN);
  const opening = page.locator("[data-opening]");
  await page.evaluate(y => scrollTo(0, y), fold);
  expect(await page.evaluate(() => scrollY)).toBe(fold);
  // The opening is behind, its player where it ends; nothing of it hangs over the app.
  await expect(opening).not.toBeInViewport();
  await expect(page.locator('[data-cap="0"]')).toHaveCSS("opacity", "1");

  const narrow = Math.round(top + 0.7 * LEN);
  const win = page.locator("[data-window]");
  await morphing(page, narrow);
  expect(await page.evaluate(() => scrollY)).toBe(narrow);
  await expect(win).not.toHaveAttribute("data-morph");
  expect(await appWidth(page)).toBe(480);
});

test("measuring the page again while the window resizes doesn't cut the move short", async ({ page }) => {
  await page.goto("/");
  await wake(page);
  await laidOut(page);
  await at(page, WHOLE);
  await expect(page.locator("[data-window]")).not.toHaveAttribute("data-morph");
  const y = (await origin(page)) + NARROW;
  // The scroll goes to the next hold at once; the window follows it in its own time. As soon as
  // it is on its way the page is measured again, as it is 1.5 s after it starts and when its
  // fonts are done: nothing has moved.
  const ms = await page.evaluate((y) => {
    const w = document.querySelector<HTMLElement>("[data-window]")!;
    return new Promise<number>((done) => {
      let t0 = 0;
      new MutationObserver(() => {
        if (w.hasAttribute("data-morph")) {
          t0 = performance.now();
          dispatchEvent(new Event("resize"));
        } else if (t0) done(performance.now() - t0);
      }).observe(w, { attributeFilter: ["data-morph"] });
      scrollTo(0, y);
    });
  }, y);
  // The resize has time to play. Cut short, it lasts one frame.
  expect(ms).toBeGreaterThan(200);
  expect(await appWidth(page)).toBe(480);
});

test("a stopped scroll chooses a picture without moving the page, even near the boundary", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  const mid = (WHOLE + NARROW) / 2;
  for (const [offset, cap] of [[WHOLE, 0], [mid + 30, 1], [mid - 5, 1], [mid - 30, 0]]) {
    await at(page, offset);
    expect(await capOpacity(page, cap)).toBe(1);
    expect(await page.evaluate(() => scrollY)).toBe((await origin(page)) + offset);
  }
});

test("fine scrolling stays native and each wheel notch goes one picture, in either direction", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  await laidOut(page);
  await page.mouse.move(700, 450);
  const top = await origin(page);
  const y = () => page.evaluate(() => scrollY);
  for (const way of [1, -1]) {
    const places = way > 0 ? RESTS : [...RESTS].reverse();
    for (const [i, rest] of places.slice(0, -1).entries()) {
      const win = page.locator("[data-window]");
      const before = await win.evaluate((w) => w.style.transform);
      await page.mouse.wheel(0, way * 40);
      await expect.poll(y).toBe(top + rest + way * 40);
      await page.waitForTimeout(360);
      expect(await y()).toBe(top + rest + way * 40);
      expect(await win.evaluate((w) => w.style.transform)).toBe(before);
      const next = places[i + 1];
      await page.mouse.wheel(0, way * 100);
      await expect.poll(y).toBe(top + next);
      await at(page, next);
      expect(await win.evaluate((w) => w.style.transform)).not.toBe(before);
    }
  }
  await at(page, LEN);
  await page.mouse.wheel(0, 100);
  await expect.poll(y).toBe(top + LEN + 100);
});

test("one flick stays on the next picture, including the first and last and the return from below", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  await laidOut(page);
  await page.mouse.move(160, 450);
  const top = await origin(page);
  const y = () => page.evaluate(() => scrollY);
  await flick(page, 1, 160, 450);
  await expect.poll(() => capOpacity(page, 0)).toBe(1);
  expect(await y()).toBe(top + WHOLE);
  await flick(page, -1, 160, 450);
  await expect.poll(() => capOpacity(page, 0)).toBe(0);
  await page.waitForTimeout(MOVE_MS);
  expect(await y()).toBe(top);
  await at(page, NARROW);
  await flick(page, 1, 160, 450);
  await expect.poll(() => capOpacity(page, 2)).toBe(1);
  expect(await y()).toBe(top + LEN);
  await page.mouse.wheel(0, 100);
  await expect.poll(y).toBe(top + LEN + 100);
  await flick(page, -1, 160, 450);
  await page.waitForTimeout(MOVE_MS);
  expect(await y()).toBe(top + LEN);
  expect(await capOpacity(page, 2)).toBe(1);
});

test("the middle of the window travels one way and rests as soon as the resize ends", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  await at(page, WHOLE);
  const frames = await page.evaluate(async (y) => {
    const w = document.querySelector<HTMLElement>("[data-window]")!;
    const title = w.querySelector(".titlebar")!;
    const bar = w.querySelector(".bar")!;
    const sample = () => ({
      middle: (title.getBoundingClientRect().top + bar.getBoundingClientRect().bottom) / 2,
      width: bar.getBoundingClientRect().width,
      scale: w.style.getPropertyValue("--s"),
      moving: w.hasAttribute("data-morph"),
      scroll: scrollY,
    });
    const frames = [sample()];
    scrollTo(0, y);
    let landed = 0;
    while (frames.length < 500 && (!landed || performance.now() - landed < 300)) {
      await new Promise(requestAnimationFrame);
      const f = sample();
      if (!f.moving && frames.at(-1)!.moving) landed = performance.now();
      frames.push(f);
    }
    return frames;
  }, (await origin(page)) + NARROW);
  const end = frames.findLastIndex((f) => f.moving) + 1;
  expect(end).toBeGreaterThan(1);
  expect(frames[end].middle).toBeGreaterThan(frames[0].middle);
  for (let i = 1; i < end; i++) expect(frames[i].middle).toBeGreaterThanOrEqual(frames[i - 1].middle - 0.02);
  expect(frames.length).toBeGreaterThan(end + 1);
  for (const frame of frames.slice(end)) expect(frame).toEqual(frames[end]);
});

for (const [w, h] of [
  [761, 600],
  [1280, 600],
  [1280, 720],
  [1920, 1080],
  [2560, 1270],
  [3840, 2160],
]) {
  test(`at ${w} x ${h} every hold's window lies wholly inside the viewport`, async ({ page }) => {
    await page.setViewportSize({ width: w, height: h });
    await page.goto("/#app");
    await wake(page);
    for (const p of [0, WHOLE, NARROW]) {
      await at(page, p);
      await inViewport(page, `${w}x${h} at ${p}`);
    }
  });
}

test("a dragged window joins the story from where it was put, and is home again back at the top", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  const home = await windowBox(page);
  const t = await grip(page);
  await page.mouse.move(t.x + 5, t.y + 5);
  await page.mouse.down();
  await page.mouse.move(t.x - 300, t.y + 40, { steps: 5 });
  await page.mouse.up();
  expect((await windowBox(page)).x).toBeLessThan(home.x - 200);
  await at(page, WHOLE);
  const whole = await windowBox(page);
  expect(Math.abs(whole.x + whole.width / 2 - 720)).toBeLessThan(2);
  await at(page, 0);
  expect(Math.round((await windowBox(page)).x)).toBe(Math.round(home.x));
});

test("a window sent to the tray by the visitor comes back as the page moves on", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  await page.locator("[data-window]").getByRole("button", { name: /^Minimise/ }).click();
  await expect(page.locator("[data-window]")).toHaveAttribute("data-minimised", "");
  await at(page, WHOLE);
  await expect(page.locator("[data-window]")).not.toHaveAttribute("data-minimised", /.*/);
  await expect(page.locator("[data-window]")).toBeVisible();
});

test('"The app" in the bar goes to the whole window, and the keys go with it', async ({ page }) => {
  await page.goto("/#lyrics");
  await page.locator("[data-site-bar]").getByRole("link", { name: "The app" }).click();
  // (As long as any other wait here: without a graphics card the scene, which comes meanwhile, holds the
  // page still for a second or two on the way.)
  await expect.poll(() => page.evaluate(() => scrollY)).toBe(await origin(page));
  await expect(page).toHaveURL(/#app$/);
  await expect(page.locator("[data-stage]")).toBeFocused();
});

test("the story's flyout in the tray goes when the story stops (the screen made narrow there)", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  await at(page, LEN);
  await expect(page.locator("#fly-song")).toBeVisible();
  await page.setViewportSize({ width: 700, height: 900 });
  await expect(page.locator("html")).not.toHaveAttribute("data-story", /.*/);
  await expect(page.locator("#fly-song")).toBeHidden();
});

test("the tray opens on entry, stays dismissed and only labels actual playback", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  // Open or not (it stays drawn a moment as it goes, so "visible" wouldn't say).
  const open = () => page.locator("#fly-song").evaluate((f) => f.matches(":popover-open"));
  // The tray covers the end of the pin and a little before it.
  const near = LEN - 40;
  for (const p of [near, LEN - 20, LEN]) {
    await at(page, p);
    await expect.poll(open, { message: `at ${p}` }).toBe(true);
  }
  const note = page.locator("[data-note='playing']");
  await expect(note).not.toHaveAttribute("data-on", "");
  await page.mouse.click(300, 800);
  await at(page, near);
  expect(await open()).toBe(false);
  await at(page, NARROW);
  await page.locator("[data-play-toggle]").evaluate((b: HTMLButtonElement) => b.click());
  await at(page, LEN);
  await expect.poll(open).toBe(true);
  await expect(note).toHaveAttribute("data-on", "");
  await page.setViewportSize({ width: 1024, height: 900 });
  await expect.poll(() => note.evaluate((n) => Math.round(
    n.getBoundingClientRect().left - document.querySelector("#fly-song")!.getBoundingClientRect().right,
  ))).toBe(12);
  await page.keyboard.press("Escape");
  await at(page, near);
  expect(await open()).toBe(false);
  await expect(note).not.toHaveAttribute("data-on", "");
});

test("the story opens the song again after a manual restore", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  await page.locator("[data-play-toggle]").evaluate((b: HTMLButtonElement) => b.click());
  await page.locator("[data-window] [data-act=minimise]").click();
  await page.locator("[data-site-bar] [data-np]").click();
  await page.locator("#fly-song [data-show-window]").click();
  await expect(page.locator("#fly-song")).toBeHidden();
  await at(page, LEN);
  await page.waitForTimeout(600);
  await expect(page.locator("#fly-song")).toBeVisible();
  // And "still playing" beside it, wholly on the screen and clear of it.
  const note = page.locator("[data-note='playing']");
  await expect(note).toHaveAttribute("data-on", "");
  const [n, f] = [(await note.locator("span").boundingBox())!, (await page.locator("#fly-song").boundingBox())!];
  expect(n.x).toBeGreaterThan(f.x + f.width);
  expect(n.x + n.width).toBeLessThanOrEqual(1440);
});

test("the keys in the first screen's words, as they leave, go on to the steps rather than to nowhere", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  await page.locator("[data-stage] [data-col] a:visible").first().focus();
  await at(page, WHOLE);
  expect(await page.evaluate(() => document.activeElement?.closest("[data-steps]") !== null)).toBe(true);
});

test("a drag the page scrolls under is let go: the story draws the window", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  const t = await grip(page);
  await page.mouse.move(t.x + 5, t.y + 5);
  await page.mouse.down();
  await page.mouse.move(t.x - 40, t.y + 20, { steps: 3 });
  await at(page, WHOLE);
  await page.mouse.move(t.x - 300, t.y + 200, { steps: 4 });
  await expect(page.locator("[data-window]")).not.toHaveAttribute("data-dragging", /.*/);
  const whole = await windowBox(page);
  expect(Math.abs(whole.x + whole.width / 2 - 720)).toBeLessThan(2);
  await page.mouse.up();
});

test("a reload between pictures keeps the restored scroll position", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  const y = (await origin(page)) + NARROW - 90;
  await page.evaluate((y) => scrollTo(0, y), y);
  await page.waitForTimeout(100);
  await page.reload();
  await expect(page.locator('[data-cap="1"]')).toHaveCSS("opacity", "1");
  expect(await page.evaluate(() => scrollY)).toBe(y);
});

for (const [w, h] of [
  [1000, 620],
  [1280, 600],
  [761, 650],
]) {
  test(`at ${w} x ${h} the whole window's words sit under it or, where that leaves it more room, beside it, inside the screen`, async ({ page }) => {
    await page.setViewportSize({ width: w, height: h });
    await page.goto("/#app");
    await wake(page);
    await at(page, WHOLE);
    const win = await windowBox(page);
    const cap = (await page.locator('[data-cap="0"]').boundingBox())!;
    const under = cap.y >= win.y + win.height - 0.5;
    const beside = cap.x + cap.width <= win.x + 0.5;
    expect(under || beside).toBe(true);
    expect(cap.y).toBeGreaterThanOrEqual(-0.5);
    expect(cap.y + cap.height).toBeLessThanOrEqual(h + 0.5);
  });
}

for (const [label, use] of [
  ["a phone", { viewport: { width: 390, height: 844 } }],
  ["a short window", { viewport: { width: 1280, height: 560 } }],
  ["reduced motion", { reducedMotion: "reduce" as const }],
] as const) {
  test.describe(label, () => {
    test.use(use);
    test("no pinned story: the steps are a switch for the window, the window stays put", async ({ page }) => {
      await page.goto("/#app");
      await wake(page);
      await expect(page.locator("html")).not.toHaveAttribute("data-story", /.*/);
      await expect(page.locator("[data-shape-switch]")).toBeVisible();
      // (On a phone one title stands over the window, and the step's few words under the switch.)
      await expect(page.locator(label === "a phone" ? "#app-title" : "[data-steps] .step[data-picked] h2")).toBeVisible();
      const before = await windowBox(page);
      await page.evaluate(() => scrollBy(0, 300));
      await page.waitForTimeout(300);
      await expect.poll(async () => Math.round((await windowBox(page)).y)).toBe(Math.round(before.y - 300));
    });
  });
}

for (const [w, h] of [[761, 600], [800, 600], [900, 800], [1000, 1024]] as const) {
  test(`in the tray's hold the song's flyout leaves the hold's words clear (${w}x${h})`, async ({ page }) => {
    await page.setViewportSize({ width: w, height: h });
    await page.goto("/#app");
    await wake(page);
    // Straight there from the top, the bar still docked as the story starts to move.
    await page.waitForTimeout(800);
    await at(page, LEN);
    await expect(page.locator("#fly-song")).toBeVisible();
    const f = (await page.locator("#fly-song").boundingBox())!;
    // Every line of the hold's words, as drawn.
    const boxes = await page.locator('[data-cap="2"]').evaluate((cap) =>
      [...cap.querySelectorAll("h2, p")].flatMap((el) => {
        const r = document.createRange();
        r.selectNodeContents(el);
        return [...r.getClientRects()].map((b) => ({ x: b.x, y: b.y, w: b.width, h: b.height }));
      }),
    );
    expect(boxes.length).toBeGreaterThan(1);
    for (const b of boxes) {
      const meet = b.x < f.x + f.width && b.x + b.w > f.x && b.y < f.y + f.height && b.y + b.h > f.y;
      expect(meet, `${JSON.stringify(b)} under the flyout ${JSON.stringify(f)}`).toBe(false);
    }
  });
}

for (const [w, h] of [[1366, 768], [1024, 768], [1024, 600]] as const) {
  test(`the whole player's hold shows a bigger window than the narrow one's (${w}x${h})`, async ({ page }) => {
    await page.setViewportSize({ width: w, height: h });
    await page.goto("/#app");
    await wake(page);
    await at(page, WHOLE);
    const whole = await windowBox(page);
    await at(page, NARROW);
    const narrow = await windowBox(page);
    expect(whole.width).toBeGreaterThan(narrow.width * 1.2);
    expect(whole.width * whole.height).toBeGreaterThan(narrow.width * narrow.height);
  });
}

for (const [w, h] of [[1100, 600], [1180, 1024], [1440, 900]] as const) {
  test(`"still playing" shows beside the tray's flyout every time (${w}x${h})`, async ({ page }) => {
    await page.setViewportSize({ width: w, height: h });
    await page.goto("/#app");
    await wake(page);
    await page.locator("[data-play-toggle]").evaluate((b: HTMLButtonElement) => b.click());
    for (let i = 0; i < 3; i++) {
      await at(page, NARROW);
      await at(page, LEN);
      await expect(page.locator("#fly-song")).toBeVisible();
      await expect(page.locator("[data-note='playing']")).toHaveAttribute("data-on", "");
    }
  });
}

for (const width of [761, 1440]) {
  test(`the tray and comparison keep one steady memory figure at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 800 });
    await page.goto("/#tray");
    await wake(page);
    await at(page, LEN);
    const tray = page.locator("[data-cap] .memory");
    const lead = page.locator("#light .memory");
    await expect(tray).toBeVisible();
    const before = (await tray.boundingBox())!;
    const end = (await origin(page)) + LEN;
    await page.evaluate(y => scrollTo(0, y), end + 80);
    await expect(tray).toBeHidden();
    const after = (await lead.boundingBox())!;
    for (const key of ["x", "y", "width", "height"] as const) {
      expect(Math.abs(after[key] - before[key]), key).toBeLessThan(2);
    }
    await page.evaluate(y => scrollTo(0, y), end + 800);
    await expect(page.locator("#light .sec-head")).toHaveCSS("transform", "none");
    await expect(page.locator(".lm-rows")).toHaveAttribute("data-drawn", "");
    await page.evaluate(y => scrollTo(0, y), end - 20);
    await expect(tray).toBeVisible();
    await expect(lead).not.toBeInViewport();
  });
}

for (const [width, height] of [[768, 1024], [1024, 768], [1440, 900]]) {
  test(`past the tray's hold the memory figure is never alone: the flyout stays until the chart is there (${width}x${height})`, async ({ page }) => {
    await page.setViewportSize({ width, height });
    await page.goto("/#tray");
    await wake(page);
    await at(page, LEN);
    await expect(page.locator("#fly-song")).toBeVisible();
    const end = (await origin(page)) + LEN;
    const alone = await page.evaluate(async (end) => {
      const fly = document.querySelector("#fly-song")!;
      const chart = document.querySelector("#light .lead-mem")!;
      const heading = document.querySelector("#light-title")!;
      const out: string[] = [];
      for (let y = 0; y <= 800; y += 40) {
        scrollTo({ top: end + y, behavior: "instant" });
        for (let i = 0; i < 3; i++) await new Promise(requestAnimationFrame);
        const open = fly.matches(":popover-open");
        const top = chart.getBoundingClientRect().top;
        if (!open && top > innerHeight) out.push(`${y}: nothing beside the figure`);
        if (open && top < fly.getBoundingClientRect().bottom) out.push(`${y}: the flyout on the chart`);
        if (open && innerWidth < 1080 && getComputedStyle(heading).visibility === "visible" && y) out.push(`${y}: the flyout on the heading`);
      }
      return out;
    }, end);
    expect(alone).toEqual([]);
    await expect(page.locator("#fly-song")).toBeHidden();
  });
}

test("what is drawn ahead of time never moves the app's section, and nothing of it takes a click", async ({ page }) => {
  test.setTimeout(60_000);
  // (A link to the app, a step of the wheel and the bar all ask where the section is.)
  await page.addInitScript(() => {
    const seen = { tops: new Set<number>(), caught: new Set<string>(), ahead: 0 };
    (window as unknown as { seen: typeof seen }).seen = seen;
    const look = () => {
      const app = document.getElementById("app");
      if (app && document.documentElement.hasAttribute("data-journey-live")) {
        seen.tops.add(Math.round(app.getBoundingClientRect().top + scrollY));
        const pin = app.querySelector<HTMLElement>("[data-pin]")!;
        if (app.style.translate || pin.style.translate) {
          seen.ahead++;
          for (let x = 20; x < innerWidth; x += 60) for (let y = 20; y < innerHeight; y += 40) if (app.contains(document.elementFromPoint(x, y))) seen.caught.add(`${x},${y}`);
        }
      }
      requestAnimationFrame(look);
    };
    requestAnimationFrame(look);
  });
  await page.goto("/");
  await useStage(page);
  const seen = () => page.evaluate(() => {
    const { seen } = window as unknown as { seen: { tops: Set<number>; caught: Set<string>; ahead: number } };
    return { tops: [...seen.tops], caught: [...seen.caught], ahead: seen.ahead };
  });
  await expect.poll(async () => (await seen()).ahead, { timeout: 15_000 }).toBeGreaterThan(3);
  // It ends, and all is back as it was. (A part a frame, some fifty of them: seconds, where frames are slow.)
  await expect
    .poll(() => page.locator("[data-pin]").evaluate((p: HTMLElement) => `${"warmed" in p.dataset} ${p.inert} ${p.style.opacity}${p.style.translate}`), { timeout: 30_000 })
    .toBe("true false ");
  const { tops, caught } = await seen();
  expect(tops).toHaveLength(1);
  expect(caught).toEqual([]);
});

test("the window is drawn ahead from its bar on, including the live controls at the midpoint of the resize", async ({ page }) => {
  await page.addInitScript(() => {
    const seen = { order: [] as string[], midpoint: 0, lines: 0, away: 0 };
    (window as unknown as { seen: typeof seen }).seen = seen;
    const look = () => {
      const pin = document.querySelector<HTMLElement>("#app [data-pin][data-warming]");
      if (pin && Math.abs(pin.getBoundingClientRect().top) > 1) seen.away++;
      if (pin && pin.style.visibility !== "hidden") {
        const live = pin.querySelector("[data-win-body]")!;
        const shows = (el: Element) => getComputedStyle(el).visibility === "visible";
        for (const part of ["bar-song", "bar-end", "main"]) if (!seen.order.includes(part) && shows(live.querySelector(`.${part}`)!)) seen.order.push(part);
        const opacity = (sel: string) => Number(getComputedStyle(live.querySelector(sel)!).opacity);
        if (pin.querySelector("[data-morph]") && !opacity(".np-text") && opacity(".transport") === 1) seen.midpoint++;
        // (The lyrics are out of sight at the midpoint itself: their narrow lines are drawn a step later.)
        if (live.querySelector<HTMLElement>(".app")!.offsetWidth < 500 && shows(live.querySelector(".lyrics")!) && opacity(".lyrics") > 0.5) seen.lines++;
      }
      requestAnimationFrame(look);
    };
    requestAnimationFrame(look);
  });
  await page.goto("/");
  await useStage(page);
  const seen = () => page.evaluate(() => (window as unknown as { seen: { order: string[]; midpoint: number; lines: number; away: number } }).seen);
  await expect.poll(async () => (await seen()).midpoint, { timeout: 20_000 }).toBeGreaterThan(0);
  await expect.poll(async () => (await seen()).lines, { timeout: 20_000 }).toBeGreaterThan(0);
  expect((await seen()).order).toEqual(["bar-end", "bar-song", "main"]);
  // And all of it over the screen to its end: begun a second time in the middle, the rest was drawn a page below.
  await expect(page.locator("#app [data-pin]")).toHaveJSProperty("inert", false, { timeout: 20_000 });
  expect((await seen()).away).toBe(0);
});

test("the bar's capsule is drawn ahead before all else, in its own glass and with its corners on their way", async ({ page }) => {
  // (The bar becomes it as the first move begins. A shadow with square corners and one with round ones are not the
  // same to a GPU: met for the first time there, they cost the move a frame.)
  await page.addInitScript(() => {
    const seen = { looks: [] as string[], corners: [] as string[], late: false };
    (window as unknown as { seen: typeof seen }).seen = seen;
    const look = () => {
      for (const el of document.querySelectorAll(".journey .ahead")) {
        const c = getComputedStyle(el);
        if (c.display === "none" || c.visibility !== "visible" || seen.corners.includes(c.borderTopLeftRadius)) continue;
        seen.corners.push(c.borderTopLeftRadius);
        seen.looks.push([c.backdropFilter, c.boxShadow, c.backgroundImage, c.backgroundColor, c.opacity].join(" / "));
        seen.late ||= !!document.querySelector("#app [data-warming], .journey .inside[style*='opacity: 0.004']");
      }
      requestAnimationFrame(look);
    };
    requestAnimationFrame(look);
  });
  await page.goto("/");
  await useStage(page);
  await expect.poll(() => page.locator("#app [data-pin]").getAttribute("data-warmed"), { timeout: 20_000 }).not.toBeNull();
  const seen = await page.evaluate(() => (window as unknown as { seen: { looks: string[]; corners: string[]; late: boolean } }).seen);
  expect(seen.corners).toEqual(["0px", "4px", "12px"]);
  expect(seen.late).toBe(false);
  expect(await page.locator(".journey .ahead").evaluateAll((all) => all.map((e) => getComputedStyle(e).display))).toEqual(["none", "none", "none"]);
  await page.mouse.move(400, 300);
  await page.mouse.wheel(0, 100);
  await expect(page.locator("[data-site-bar]")).toHaveAttribute("data-state", "capsule");
  const own = await page.locator("[data-site-bar] .cap-bg").evaluate((e) => {
    const c = getComputedStyle(e);
    return [c.backdropFilter, c.boxShadow, c.backgroundImage, c.backgroundColor, "0.004"].join(" / ");
  });
  expect(new Set(seen.looks)).toEqual(new Set([own]));
});

test("turning the wheel while drawing ahead of time puts everything back at once", async ({ page }) => {
  await page.goto("/");
  await useStage(page);
  await expect(page.locator(".journey canvas")).toHaveClass(/drawn/, { timeout: 20_000 });
  const pin = page.locator("#app [data-pin]");
  await expect.poll(() => pin.evaluate((p) => p.inert || !!p.style.translate), { timeout: 10_000 }).toBe(true);
  const immediate = await page.evaluate(() => {
    const pin = document.querySelector<HTMLElement>("#app [data-pin]")!;
    document.querySelector<HTMLElement>(".j-stage")!.dispatchEvent(new WheelEvent("wheel", { deltaY: 100, cancelable: true, bubbles: true }));
    return {
      inert: pin.inert,
      lifted: !!(pin.style.translate || pin.style.opacity),
      warming: pin.hasAttribute("data-warming"),
      hidden: [...pin.querySelectorAll<HTMLElement>(".app > *, .shelf")].filter((e) => e.style.visibility === "hidden").length,
    };
  });
  expect(immediate).toEqual({ inert: false, lifted: false, warming: false, hidden: 0 });
  await page.evaluate(() => scrollTo({ top: document.getElementById("app")!.getBoundingClientRect().top + scrollY, behavior: "instant" }));
  await expect(pin).toHaveJSProperty("inert", false);
  expect(await pin.evaluate((p) => p.style.opacity + p.style.translate)).toBe("");
  expect(await pin.evaluate((p) => [...p.querySelectorAll<HTMLElement>(".app > *, .shelf")].filter((e) => e.style.visibility === "hidden").length)).toBe(0);
});

for (const type of ["keydown", "click"])
  test(`a ${type} ends drawing ahead of time before anything answers it`, async ({ page }) => {
    await page.goto("/");
    await useStage(page);
    const pin = page.locator("#app [data-pin]");
    await expect.poll(() => pin.evaluate((p) => p.hasAttribute("data-warming")), { timeout: 20_000, intervals: [20] }).toBe(true);
    const left = await page.evaluate(async (type) => {
      const pin = document.querySelector<HTMLElement>("#app [data-pin]")!;
      // (Between two of its parts it is put back by itself: at the next one.)
      while (!pin.hasAttribute("data-warming")) await new Promise(requestAnimationFrame);
      document.querySelector(".j-stage")!.dispatchEvent(type === "click" ? new MouseEvent(type, { bubbles: true }) : new KeyboardEvent(type, { key: "Shift", bubbles: true }));
      return [pin.hasAttribute("data-warming"), pin.inert, pin.style.translate, pin.style.opacity, pin.style.visibility];
    }, type);
    expect(left).toEqual([false, false, "", "", ""]);
  });

test("drawing ahead of time never goes on in the middle of a move, not after a late frame either", async ({ page }) => {
  await page.goto("/");
  await useStage(page);
  const pin = page.locator("#app [data-pin]");
  await expect.poll(() => pin.getAttribute("data-warmed"), { timeout: 20_000, intervals: [20] }).not.toBeNull();
  const waited = await pin.evaluate(async (p: HTMLElement) => {
    p.dataset.warmed = "quick";
    while (!p.hasAttribute("data-warming")) await new Promise(requestAnimationFrame);
    // (A move of the opening's shows here as the page's scrolling alone. Its frames come late, but come.)
    let from = 0;
    for (let i = 0; i < 12; i++) {
      dispatchEvent(new Event("scroll"));
      from = performance.now();
      while (performance.now() - from < 120) {
        if (p.hasAttribute("data-warming")) return `went on at scroll ${i}`;
        await new Promise(requestAnimationFrame);
      }
    }
    await new Promise<void>((r) => new MutationObserver(() => p.hasAttribute("data-warming") && r()).observe(p, { attributes: true }));
    return performance.now() - from;
  });
  expect(waited).toBeGreaterThan(250);
});

test("on a machine that can't draw the scene at full size, a scroll ends drawing ahead of time for good", async ({ page }) => {
  // (Its GPU draws one frame at a time, 80 ms each. Were they drawn side by side, two would be done almost at
  // once, and in a long move, as on a busy machine, the scene would find it quick and draw at full size again.)
  await page.addInitScript(() => {
    const gl = WebGL2RenderingContext.prototype;
    const { fenceSync, clientWaitSync } = gl;
    const done = new WeakMap<WebGLSync, number>();
    let last = 0;
    gl.fenceSync = function (...a) {
      const s = fenceSync.apply(this, a)!;
      done.set(s, (last = Math.max(last, performance.now()) + 80));
      return s;
    };
    gl.clientWaitSync = function (s, ...a) {
      return performance.now() > done.get(s)! ? clientWaitSync.call(this, s, ...a) : this.TIMEOUT_EXPIRED;
    };
  });
  await page.goto("/");
  await useStage(page);
  await expect(page.locator(".journey canvas")).toHaveClass(/drawn/, { timeout: 20_000 });
  const pin = page.locator("#app [data-pin]");
  await expect.poll(() => pin.evaluate((p) => p.hasAttribute("data-warming")), { timeout: 20_000, intervals: [20] }).toBe(true);
  await page.mouse.move(400, 300);
  await page.mouse.wheel(0, 100);
  await expect.poll(() => page.evaluate(() => scrollY), { timeout: 10_000 }).toBeGreaterThan(2000);
  const again = await pin.evaluate(async (pin) => {
    let seen = false;
    new MutationObserver(() => (seen ||= pin.hasAttribute("data-warming"))).observe(pin, { attributes: true });
    await new Promise((r) => setTimeout(r, 4000));
    return seen;
  });
  expect(again).toBe(false);
  // (The scene is still there: it was not this machine's second slow spell.)
  await expect(page.locator("html")).toHaveAttribute("data-journey", /.*/);
});
