import { release } from "../src/data/release";
import { expect, test, type Page } from "@playwright/test";
import { laidOut, wake } from "./helpers";
import { problems, settled, waitSettled, WIDTHS } from "./check";
import { songs } from "../src/data/songs";
import { esc, opening } from "./set";

// The bar: docked at the top, one floating capsule once the page moves; two states and nothing
// in between, its parts never on top of each other at any width (the owner's report on
// mockup 10: the docked bar and the capsule half-drawn at once, "Questions" cut, parts stacked).
test.use({ viewport: { width: 1440, height: 900 } });

const bar = (page: Page) => page.locator("[data-site-bar]");
/** The page laid out, the bar at its first state, and a visitor's first key: from here on the bar
 *  changes with its movement (settled.ts). Before that it jumps. */
const awake = async (page: Page) => {
  await laidOut(page);
  await expect(bar(page)).toHaveAttribute("data-ready");
  await page.keyboard.press("Shift");
};

test("docked at the top, a capsule once the page moves, docked again back at the top", async ({ page }) => {
  await page.goto("/");
  await expect(bar(page)).toHaveAttribute("data-state", "docked");
  await page.mouse.wheel(0, 400);
  await expect(bar(page)).toHaveAttribute("data-state", "capsule");
  await expect.poll(() => settled(page)).toBe(true);
  await page.evaluate(() => scrollTo(0, 0));
  await expect(bar(page)).toHaveAttribute("data-state", "docked");
});

test("back at the top it is the opening's own bar again, however the page got there", async ({ page }) => {
  test.setTimeout(60_000);
  for (const width of [1440, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto("/");
    // What the first screen's bar is: its state, its ground, and each part in its place.
    const look = () => page.evaluate(() => {
      const bar = document.querySelector<HTMLElement>("[data-site-bar]")!;
      return [bar.dataset.state, bar.querySelector(".queue-icon")!.getBoundingClientRect().width, ...[...bar.querySelectorAll("[data-part]")].map((p) => Object.values(p.getBoundingClientRect().toJSON()).map(Math.round).join())];
    });
    await awake(page);
    await waitSettled(page);
    const first = await look();
    // Down past the edge, then up by these: a stop just under it, a slow way back, a jump.
    for (const ways of [[40, 9, 0], [120, 60, 20, 9, 2, 0], [900, 0], [40, 8.5, 0]]) {
      for (const y of ways) {
        await page.evaluate((y) => scrollTo(0, y), y);
        await page.waitForTimeout(ways.length > 4 ? 40 : 450);
      }
      await expect(bar(page), `${width}: ${ways}`).toHaveAttribute("data-state", "docked");
      await waitSettled(page);
      expect(await look(), `${width}: ${ways}`).toEqual(first);
      // And it stays.
      await page.waitForTimeout(300);
      expect(await look(), `${width}: ${ways}, later`).toEqual(first);
    }
  }
});

test("while the bar changes shape no name is written over another, or over an icon, and Download stays on the screen", async ({ page }) => {
  test.setTimeout(90_000);
  /** Goes there and holds the change at moments of its glide: what touches what. */
  const change = async (name: string, y: number) => {
    const found = await page.evaluate(async ([name, y]) => {
      const bar = document.querySelector<HTMLElement>("[data-site-bar]")!;
      const row = bar.querySelector<HTMLElement>("[data-row]")!;
      const changed = new Promise((r) => bar.addEventListener("barstate", r, { once: true }));
      scrollTo(0, y);
      await changed;
      const moves = bar.getAnimations({ subtree: true });
      for (const a of moves) a.pause();
      const out: string[] = [];
      if (!moves.some((a) => !(a instanceof CSSTransition))) out.push(`${name}: nothing glides`);
      for (let ms = 0; ms <= 360; ms += 20) {
        for (const a of moves) a.currentTime = ms;
        // The names and icons that can be seen, a name by its own letters.
        const ink = [...row.querySelectorAll<Element>(".bn, .lbl, .dl-label, .bp > svg, .np-thumb")].flatMap((e) => {
          let seen = 1;
          for (let p: Element | null = e; p && p !== bar; p = p.parentElement) seen *= Number(getComputedStyle(p).opacity);
          const b = e.getBoundingClientRect();
          return seen > 0.03 && b.width > 2 ? [{ part: e.closest("[data-part]"), n: e.textContent!.trim() || `${e.closest("[data-part]")!.textContent!.trim()}'s icon`, b }] : [];
        });
        for (const [i, a] of ink.entries())
          for (const b of ink.slice(i + 1))
            if (a.part !== b.part && a.b.left < b.b.right - 0.5 && b.b.left < a.b.right - 0.5 && a.b.top < b.b.bottom - 0.5 && b.b.top < a.b.bottom - 0.5) out.push(`${name}, ${ms} ms: ${a.n} on ${b.n}`);
        const dl = row.querySelector("[data-dl]")!.getBoundingClientRect();
        if (dl.right > document.documentElement.clientWidth) out.push(`${name}, ${ms} ms: Download off the screen`);
      }
      for (const a of moves) a.finish();
      return out;
    }, [name, y] as const);
    await waitSettled(page);
    return found;
  };
  const found: string[] = [];
  for (const width of [1100, 1440, 1920, 2560]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto("/");
    await awake(page);
    found.push(...(await change(`${width} leaving the top`, 400)));
    found.push(...(await change(`${width} back at the top`, 0)));
  }
  // Where there is the least room for it: Download is an icon at the top and a word in the capsule.
  // (On a phone the home page's bar doesn't change: tests/phone.spec.ts.)
  await page.setViewportSize({ width: 761, height: 844 });
  await page.goto("/");
  await awake(page);
  found.push(...(await change("761", 200)).filter((f) => /off the screen|nothing glides/.test(f)));
  expect(found).toEqual([]);
});

test("the bar changes shape as one ground with every part on it, and turned midway it goes on from where it is", async ({ page }) => {
  test.setTimeout(60_000);
  for (const width of [761, 1100, 1440, 2560]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto("/");
    await awake(page);
    // (The mark's own turn as the page loads.)
    await expect.poll(() => page.evaluate(() => document.querySelector("[data-site-bar] .brand")!.getAnimations({ subtree: true }).filter((a) => a.playState === "running").length)).toBe(0);
    const found = await page.evaluate(async () => {
      const bar = document.querySelector<HTMLElement>("[data-site-bar]")!;
      const ground = bar.querySelector<HTMLElement>("[data-ground]")!;
      const out: string[] = [];
      let moves: Animation[] = [];
      const go = async (y: number) => {
        const changed = new Promise((r) => bar.addEventListener("barstate", r, { once: true }));
        scrollTo(0, y);
        await changed;
        moves = bar.getAnimations({ subtree: true });
        for (const a of moves) a.pause();
        if (!moves.some((a) => !(a instanceof CSSTransition))) out.push(`to ${y}: nothing glides`);
      };
      const box = (el: Element) => el.getBoundingClientRect();
      /** The ground and what is on it, `ms` into the change. */
      const look = (name: string, ms: number) => {
        for (const a of moves) a.currentTime = ms;
        const g = box(ground);
        for (const p of bar.querySelectorAll("[data-part]")) {
          const b = box(p);
          if (b.width && Number(getComputedStyle(p).opacity) > 0.03 && (b.left < g.left - 0.5 || b.right > g.right + 0.5 || b.top < g.top - 0.5 || b.bottom > g.bottom + 0.5))
            out.push(`${name}, ${ms} ms: ${p.getAttribute("aria-label") ?? p.textContent!.trim()} off the ground`);
        }
        return [g.left, g.right, box(bar.querySelector(".brand svg")!).left, box(bar.querySelector("[data-dl]")!).right];
      };
      const all = (name: string, was?: number[]) => {
        const first = look(name, 0);
        if (was) for (const [i, v] of first.entries()) if (Math.abs(v - was[i]) > 1) out.push(`${name}: from ${v}, not ${was[i]}`);
        let last = first;
        const way = [];
        for (let ms = 20; ms <= 400; ms += 20) {
          const now = look(name, ms);
          way.push(now[0] - last[0]);
          last = now;
        }
        return way;
      };
      const mark = () => box(bar.querySelector(".brand svg")!).left;
      const at = [box(ground).left, box(ground).right, mark(), box(bar.querySelector("[data-dl]")!).right];
      // In, never the other way on its way.
      await go(400);
      if (all("in", at).some((d) => d < -0.5)) out.push("in: the ground went back");
      // Turned midway: from there, a little further with the speed it had, then back.
      const half = look("in", 120);
      await go(0);
      all("turned", half);
      for (const a of moves) a.finish();
      return out;
    });
    expect(found, `${width}`).toEqual([]);
    await waitSettled(page);
    expect(await problems(page)).toEqual([]);
  }
});

test("a jump from the app to the foot of the page lights Download there, and no section", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 1000 });
  for (const key of [false, true]) {
    await page.goto("/#app");
    await expect(bar(page)).toHaveAttribute("data-ready");
    await page.waitForTimeout(500);
    await page.evaluate(() => scrollBy(0, 504));
    await expect(bar(page).locator('.b-sec[aria-current="true"]')).toHaveAttribute("data-sec", "app");
    if (key) await page.keyboard.press("End");
    else await page.evaluate(() => scrollTo(0, document.documentElement.scrollHeight));
    await expect(bar(page).locator("[data-dl]")).toHaveAttribute("aria-current", "true", { timeout: 10_000 });
    await expect(bar(page).locator('.b-sec[aria-current="true"]')).toHaveCount(0);
  }
});

test("at the top the bar's outer parts stand over the opening's edges, on a wide screen too", async ({ page }) => {
  for (const [width, height] of [[1100, 800], [1280, 720], [1600, 900], [2560, 1270]]) {
    await page.setViewportSize({ width, height });
    await page.goto("/");
    const edges = await page.evaluate(() => {
      const box = (s: string) => document.querySelector(s)!.getBoundingClientRect();
      return { logo: box("[data-site-bar] .brand").left - box(".journey .promise").left, download: box("[data-dl]").right - (document.documentElement.clientWidth - 0.065 * innerWidth), nav: box("[data-site-bar] .b-nav").width };
    });
    expect(Math.abs(edges.logo), `${width}: the logo`).toBeLessThan(1.5);
    expect(Math.abs(edges.download), `${width}: Download`).toBeLessThan(1.5);
    expect(edges.nav, `${width}: the sections`).toBeLessThan(700);
  }
});

for (const height of [600, 1270]) {
  test(`at every width from 320 to 3840 (height ${height}), docked and as the capsule, no part overlaps another, is cut or leaves the screen`, async ({ page }) => {
    test.setTimeout(120_000);
    await page.setViewportSize({ width: 1440, height });
    await page.goto("/");
    for (const state of ["docked", "capsule"]) {
      if (state === "capsule") await page.evaluate(() => scrollTo(0, 800));
      await expect(bar(page)).toHaveAttribute("data-state", state);
      const found: string[] = [];
      for (const w of WIDTHS) {
        await page.setViewportSize({ width: w, height });
        await waitSettled(page);
        found.push(...(await problems(page)));
      }
      expect(found, state).toEqual([]);
    }
  });
}

test("the change can't be caught half-way: a resize in the middle of the glide ends it at once, and a reload part-way down starts as the capsule", async ({ page }) => {
  await page.goto("/");
  await awake(page);
  // The glide is under way (the page moved, the parts are still travelling), and held there: only the
  // resize can end it, however long it takes to come...
  const gliding = await page.evaluate(
    () =>
      new Promise<boolean>((r) => {
        document.querySelector("[data-site-bar]")!.addEventListener("barstate", () => {
          const glides = [...document.querySelectorAll("[data-site-bar] [data-part]")].flatMap((p) => p.getAnimations()).filter((a) => !(a instanceof CSSTransition) && a.playState === "running");
          for (const a of glides) a.pause();
          r(glides.length > 0);
        }, { once: true });
        scrollTo(0, 400);
      }),
  );
  expect(gliding).toBe(true);
  // ...and a resize lands every part where its CSS puts it, within a frame, not 300 ms later.
  await page.setViewportSize({ width: 1000, height: 900 });
  expect(await settled(page)).toBe(true);
  expect(await problems(page)).toEqual([]);
  await page.evaluate(() => scrollTo(0, 1500));
  await page.reload();
  await expect(bar(page)).toHaveAttribute("data-state", "capsule");
  expect(await settled(page)).toBe(true);
  expect(await problems(page)).toEqual([]);
});

test.describe("reduced motion", () => {
  test.use({ reducedMotion: "reduce" });
  test("the bar changes state at once, nothing glides", async ({ page }) => {
    await page.goto("/");
    // (Before that it would jump for anyone.)
    await awake(page);
    const gliding = await page.evaluate(() => new Promise<number>((r) => {
      const bar = document.querySelector("[data-site-bar]")!;
      bar.addEventListener("barstate", () => r(bar.getAnimations({ subtree: true }).filter((a) => !(a instanceof CSSTransition)).length), { once: true });
      scrollTo(0, 600);
    }));
    expect(gliding).toBe(0);
    await expect(bar(page)).toHaveAttribute("data-state", "capsule");
    expect(await problems(page)).toEqual([]);
  });
});

test("the capsule stays in place when the page settles on the app", async ({ page }) => {
  await page.goto("/");
  await awake(page);
  await bar(page).locator(".b-nav [data-sec=app]").click();
  await expect.poll(() => page.locator("#app").evaluate((el) => Math.abs(el.getBoundingClientRect().top))).toBeLessThan(1);
  await wake(page);
  await waitSettled(page);
  await expect(bar(page)).toHaveAttribute("data-state", "capsule");
  await expect(bar(page).locator("[data-tray-target]")).toBeVisible();
  expect(await problems(page)).toEqual([]);
});

test("after restoring from the song the close dialog remembers the choice", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  const win = page.locator("[data-window]");
  const close = win.getByRole("button", { name: /^Close featherplay/ });
  await close.click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Remember my choice").check();
  await dialog.getByRole("button", { name: "Hide in tray" }).click();
  await expect(win).toHaveAttribute("data-minimised", "");
  await bar(page).locator("[data-np]").click();
  await bar(page).getByRole("button", { name: "Show featherplay’s window" }).click();
  await expect(win).not.toHaveAttribute("data-minimised", /.*/);
  await expect(win).toBeVisible();
  await wake(page);
  await close.click();
  await expect(dialog).toBeHidden();
  await expect(win).toHaveAttribute("data-minimised", "");
});

test("the capsule's song opens its flyout: the media keys and the six songs; Escape closes it and the focus comes back", async ({ page }) => {
  await page.route("**/music/**", (r) => r.abort());
  await page.goto("/");
  await page.evaluate(() => scrollTo(0, 800));
  await expect(bar(page)).toHaveAttribute("data-state", "capsule");
  const np = bar(page).getByRole("button", { name: /the song and the player$/ });
  await np.click();
  const fly = page.locator("#fly-song");
  await expect(fly).toBeVisible();
  await expect(np).toHaveAttribute("aria-expanded", "true");
  // Inside the viewport, under the capsule.
  const f = (await fly.boundingBox())!;
  expect(f.x).toBeGreaterThanOrEqual(0);
  expect(f.x + f.width).toBeLessThanOrEqual(1440);
  expect(f.y).toBeGreaterThanOrEqual(60);
  const pick = songs.at(-2)!;
  await fly.getByRole("button", { name: new RegExp(esc(pick.title)) }).click();
  await expect(page.locator("[data-window] [data-bar-title]")).toHaveText(pick.title);
  await expect(page.locator("html")).toHaveAttribute("data-playing", "true");
  await fly.getByRole("button", { name: "Pause" }).focus();
  await page.keyboard.press("Escape");
  await expect(fly).toBeHidden();
  await expect(np).toBeFocused();
});

test("an open flyout follows a resize: opened at 1280, the screen turned to 768, it is still on it, and on a phone's it is gone with its part", async ({ page }) => {
  await page.route("**/music/**", (r) => r.abort());
  // No story either side (reduced motion): the bar stays the capsule, only the size changes.
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto("/");
  await page.evaluate(() => scrollTo(0, document.getElementById("app")!.offsetTop + 3200));
  await expect(bar(page)).toHaveAttribute("data-state", "capsule");
  await bar(page).getByRole("button", { name: /the song and the player$/ }).click();
  const fly = page.locator("#fly-song");
  await expect(fly).toBeVisible();
  // Placed under the capsule's song, right of the middle.
  await expect.poll(async () => (await fly.boundingBox())!.x).toBeGreaterThan(400);
  await page.setViewportSize({ width: 768, height: 800 });
  await expect
    .poll(async () => {
      const f = (await fly.boundingBox())!;
      return f.x >= 8 - 0.5 && f.x + f.width <= 768 - 8 + 0.5;
    })
    .toBe(true);
  // (A phone has the song at the screen's foot: tests/phone.spec.ts.)
  await page.setViewportSize({ width: 375, height: 800 });
  await expect(fly).toBeHidden();
});

test("the open song flyout stays anchored to the queue when returning to the top", async ({ page }) => {
  await page.route("**/music/**", (r) => r.abort());
  await page.goto("/");
  await page.evaluate(() => scrollTo(0, document.getElementById("app")!.offsetTop + 3200));
  await expect(bar(page)).toHaveAttribute("data-state", "capsule");
  await bar(page).getByRole("button", { name: /the song and the player$/ }).click();
  const fly = page.locator("#fly-song");
  await expect(fly).toBeVisible();
  await page.evaluate(() => scrollTo(0, 0));
  await expect(bar(page)).toHaveAttribute("data-state", "docked");
  await waitSettled(page);
  const queue = (await bar(page).locator("[data-np]").boundingBox())!;
  await expect
    .poll(async () => {
      const f = (await fly.boundingBox())!;
      return Math.abs(f.x + f.width / 2 - (queue.x + queue.width / 2)) < 2 || f.x + f.width >= 1440 - 8 - 16;
    })
    .toBe(true);
  expect((await fly.boundingBox())!.x).toBeGreaterThan(100);
});

test("on the narrowest screen whose bar has the song, a low one, its flyout stays inside the screen, its last row above the bottom", async ({ page }) => {
  await page.route("**/music/**", (r) => r.abort());
  await page.setViewportSize({ width: 761, height: 560 });
  await page.goto("/");
  await bar(page).getByRole("button", { name: /the song and the player$/ }).click();
  const fly = page.locator("#fly-song");
  await expect(fly).toBeVisible();
  const f = (await fly.boundingBox())!;
  expect(f.x).toBeGreaterThanOrEqual(7.5);
  expect(f.x + f.width).toBeLessThanOrEqual(761 - 7.5);
  expect(f.y + f.height).toBeLessThanOrEqual(560);
});

test("a press on Download opens its files (its chevron turned), a second press puts them away", async ({ page }) => {
  await page.goto("/");
  const dl = bar(page).getByRole("link", { name: "Download" });
  const fly = page.locator("#fly-dl");
  await dl.click();
  await expect(fly).toBeVisible();
  await expect(dl).toHaveAttribute("aria-expanded", "true");
  // Held open: the pointer leaving doesn't close it.
  await page.mouse.move(10, 500);
  await page.waitForTimeout(400);
  await expect(fly).toBeVisible();
  await dl.click();
  await expect(fly).toBeHidden();
  await expect(dl).toHaveAttribute("aria-expanded", "false");
  expect(new URL(page.url()).hash).toBe("");
});

test("Download's flyout opens for the keyboard and Tab goes on into it", async ({ page }) => {
  await page.goto("/");
  const dl = bar(page).getByRole("link", { name: "Download" });
  await dl.focus();
  await expect(page.locator("#fly-dl")).toBeVisible();
  await page.keyboard.press("Tab");
  await expect(page.locator("#fly-dl a").first()).toBeFocused();
  await expect(page.locator("#fly-dl a").first()).toHaveAttribute("href", release.installer!.url);
});

/** A point on the first screen's empty desk (no word, picture, control or window under it). */
async function emptyDesk(page: Page) {
  await expect(page.locator("[data-first]")).toHaveAttribute("data-shown", "");
  return page.evaluate(() => {
    const NOT = "a, button, input, p, h1, h2, img, svg, [data-window], [data-site-bar], [popover], [data-shelf], .hand, [role]";
    for (let y = innerHeight - 30; y > 80; y -= 20)
      for (let x = 30; x < innerWidth - 30; x += 20) {
        const e = document.elementFromPoint(x, y);
        if (e?.closest("[data-stage], [data-opening]") && !e.closest(NOT)) return { x, y };
      }
    throw new Error("no empty desk");
  });
}

test("the menu works with the mouse: a click on one of its items does it", async ({ page }) => {
  await page.goto("/");
  const spot = await emptyDesk(page);
  await page.mouse.click(spot.x, spot.y, { button: "right" });
  const menu = page.getByRole("menu", { name: "Desktop" });
  await expect(menu).toBeVisible();
  // Unfolded first: until its edge has passed a row, the card's clip lets a click through.
  await expect.poll(() => menu.evaluate((m) => m.getAnimations({ subtree: true }).length)).toBe(0);
  const item = menu.getByRole("menuitem", { name: "Switch to light" });
  const b = (await item.boundingBox())!;
  // A real pointer click (not the locator's, which would find its way to the button anyway).
  await page.mouse.click(b.x + b.width / 2, b.y + b.height / 2);
  await expect(menu).toBeHidden();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
});

test("the menu's focused item shows the focus ring, in both themes", async ({ page }) => {
  for (const scheme of ["dark", "light"] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    await page.goto("/");
    await page.keyboard.press("Shift+F10");
    const menu = page.getByRole("menu", { name: "Desktop" });
    await expect(menu.getByRole("menuitem").first()).toBeFocused();
    const ring = await menu.getByRole("menuitem").first().evaluate((el) => {
      const cs = getComputedStyle(el);
      return { style: cs.outlineStyle, width: parseFloat(cs.outlineWidth), colour: cs.outlineColor, ground: getComputedStyle(el.closest("[role=menu]")!).backgroundColor };
    });
    expect(ring.style, scheme).toBe("solid");
    expect(ring.width, scheme).toBeGreaterThanOrEqual(2);
    expect(ring.colour, scheme).not.toBe(ring.ground);
    await page.keyboard.press("Escape");
  }
});

test("the browser's own menu stays everywhere but the first screen's empty desk", async ({ page }) => {
  await page.goto("/");
  await page.evaluate(() => document.getElementById("questions")!.scrollIntoView());
  await page.waitForTimeout(300);
  // Beside the questions, on the plain ground of a section.
  const prevented = await page.evaluate(() => {
    const sec = document.getElementById("questions")!;
    const e = new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 5, clientY: 300 });
    sec.dispatchEvent(e);
    return e.defaultPrevented;
  });
  expect(prevented).toBe(false);
  await expect(page.getByRole("menu", { name: "Desktop" })).toBeHidden();
});

test("a right-click on the empty desk opens the app's menu: the arrow keys move in it, Escape closes it", async ({ page }) => {
  await page.route("**/music/**", (r) => r.abort());
  await page.goto("/");
  const spot = await emptyDesk(page);
  await page.mouse.click(spot.x, spot.y, { button: "right" });
  const menu = page.getByRole("menu", { name: "Desktop" });
  await expect(menu).toBeVisible();
  await expect(menu.getByRole("menuitem").first()).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(menu.getByRole("menuitem", { name: "Next song" })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(menu).toBeHidden();
  await expect(page.locator("[data-window] [data-bar-title]")).toHaveText(songs[songs.indexOf(opening) + 1].title);
  await page.mouse.click(spot.x, spot.y, { button: "right" });
  await expect(menu).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(menu).toBeHidden();
});

test("the section links show their Windows tooltip after a rest; Escape puts it away", async ({ page }) => {
  await page.setViewportSize({ width: 1000, height: 800 });
  await page.goto("/");
  const lyrics = bar(page).getByRole("link", { name: "Lyrics" });
  await lyrics.hover();
  const tip = page.locator("[data-bar-tip]");
  await expect(tip).toHaveAttribute("data-on", "");
  await expect(tip).toHaveText("Lyrics, up close");
  await page.keyboard.press("Escape");
  await expect(tip).not.toHaveAttribute("data-on", /.*/);
  // The song's button has one too, gone once its menu is open.
  const np = bar(page).locator("[data-np]");
  await np.hover();
  await expect(tip).toHaveAttribute("data-on", "");
  await expect(tip).toHaveText("Player and songs");
  await np.click();
  await expect(page.locator("#fly-song")).toBeVisible();
  await expect(tip).not.toHaveAttribute("data-on", /.*/);
});

test("the theme toggle changes the theme under an open flyout, never closing it", async ({ page }) => {
  await page.goto("/");
  await page.evaluate(() => scrollTo(0, 800));
  await expect(bar(page)).toHaveAttribute("data-state", "capsule");
  const fly = page.locator("#fly-song");
  await waitSettled(page);
  await bar(page).locator("[data-np]").click();
  await expect(fly).toBeVisible();
  await waitSettled(page);
  // Any closing on the way would show here (beforetoggle fires at once, a toggle is coalesced).
  await fly.evaluate((el) => el.addEventListener("beforetoggle", (e) => (e as ToggleEvent).newState === "closed" && ((window as unknown as { shut: number }).shut = 1 + ((window as unknown as { shut?: number }).shut ?? 0))));
  const toggle = bar(page).locator("[data-theme-toggle]");
  const before = (await toggle.getAttribute("aria-label"))!;
  await toggle.click();
  await expect(toggle).not.toHaveAttribute("aria-label", before);
  await expect(fly).toBeVisible();
  const shut = await page.evaluate(() => (window as unknown as { shut?: number }).shut ?? 0);
  // Closed by the press and shown again in the same task at most: never left closed.
  expect(shut).toBeLessThanOrEqual(1);
  expect(await fly.evaluate((el) => el.matches(":popover-open"))).toBe(true);
});

test("the theme toggle stays in the capsule", async ({ page }) => {
  await page.goto("/");
  await expect(bar(page).locator("[data-theme-toggle]")).toBeVisible();
  await page.evaluate(() => scrollTo(0, 800));
  await expect(bar(page)).toHaveAttribute("data-state", "capsule");
  await expect(bar(page).locator("[data-theme-toggle]")).toBeVisible();
  await waitSettled(page);
  expect(await problems(page)).toEqual([]);
});

test.describe("on a phone", () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
  test("the sections' part wears the section on screen and opens the five; a pick goes there", async ({ page }) => {
    await page.goto("/");
    const part = bar(page).locator("[data-secs]");
    await expect(part).toBeVisible();
    await expect(bar(page).locator(".b-nav")).toBeHidden();
    // Every section at its true height first: just after a load the ones above Lyrics are
    // still laid out at an estimate (release.ts), and settling to their sizes later moved
    // Lyrics down past the aim, leaving What it leaves out (lit as Numbers) on screen.
    await laidOut(page);
    await page.evaluate(() => scrollTo(0, document.getElementById("lyrics")!.getBoundingClientRect().top + scrollY + 240));
    await expect(part.locator("svg[data-on]")).toHaveAttribute("data-for", "lyrics");
    // It never steps out of the way here.
    await expect(bar(page)).not.toHaveAttribute("data-tucked", /.*/);
    await part.tap();
    const fly = page.locator("#fly-secs");
    await expect(fly).toBeVisible();
    await expect(part).toHaveAttribute("aria-expanded", "true");
    await expect(fly.locator('[aria-current="true"]')).toHaveAttribute("data-sec", "lyrics");
    // The desktop link, phone indicator and menu use the same quotes as Show lyrics.
    const quotes = await page.locator(".lo-row:has(#lo-show) svg path").getAttribute("d");
    const icons = bar(page).locator('[data-sec="lyrics"] svg, svg[data-for="lyrics"]');
    expect(await icons.locator("path").evaluateAll((paths) => paths.map((p) => p.getAttribute("d")))).toEqual([quotes, quotes, quotes]);
    await fly.getByRole("link", { name: /Questions/ }).tap();
    await expect(fly).toBeHidden();
    await expect.poll(() => page.evaluate(() => Math.abs(document.getElementById("questions")!.getBoundingClientRect().top) < 120)).toBe(true);
  });
  test("on the other pages the capsule steps up out of the reading while the page moves down, and is back as soon as it moves up", async ({ page }) => {
    await page.goto("/method");
    const bar = page.locator("[data-site-bar]");
    // The move that leaves the top brings the capsule: it is there to see first.
    await page.evaluate(() => scrollBy(0, 200));
    await expect(bar).toHaveAttribute("data-state", "capsule");
    await page.waitForTimeout(300);
    await expect(bar).not.toHaveAttribute("data-tucked");
    for (let i = 0; i < 20; i++) {
      await page.evaluate(() => scrollBy(0, 60));
      await page.waitForTimeout(32);
    }
    await expect(bar).toHaveAttribute("data-state", "capsule");
    await expect(bar).toHaveAttribute("data-tucked", "");
    for (let i = 0; i < 3; i++) {
      await page.evaluate(() => scrollBy(0, -30));
      await page.waitForTimeout(32);
    }
    await expect(bar).not.toHaveAttribute("data-tucked");
  });
});

test("on a desktop the capsule stays while the page moves down", async ({ page }) => {
  await page.goto("/");
  for (let i = 0; i < 20; i++) {
    await page.mouse.wheel(0, 120);
    await page.waitForTimeout(32);
  }
  await expect(page.locator("[data-site-bar]")).toHaveAttribute("data-state", "capsule");
  await expect(page.locator("[data-site-bar]")).not.toHaveAttribute("data-tucked");
});
