import { expect, test, type Page } from "@playwright/test";
import { textContrast } from "./contrast";
import { flick, headlineFont, laidOut, ownClock, steady, withoutScene } from "./helpers";
import { RESTS } from "../src/scripts/story-math";
import { warmth } from "../src/data/desk";
import { songs, demoStart } from "../src/data/songs";
import { stops } from "../src/scene/path";
import { deck, inside, journey, live, memoryHeading, root, settled, sharp, to, useStage } from "./stage";

// The opening's journey into the tray (src/components/Journey.astro, src/scripts/journey.ts): the
// pinned stage and its scene where they can run, the plain page where they can't, and the page's
// one player on every stop. The scene by itself is in scene.spec.ts, and what the stage looks like
// without it in opening.spec.ts.
const engine = (page: Page) => page.context().browser()!.browserType().name();
async function drawn(page: Page) {
  // (Its page is the plain one there. Safari itself has read AVIF since 16.4.)
  test.skip(engine(page) === "webkit" && process.platform === "win32", "Playwright's WebKit on Windows decodes no AVIF, so it has no scene");
  await useStage(page);
  await expect(journey(page).locator("canvas")).toHaveClass(/drawn/, { timeout: 20_000 });
}
const scrolled = (page: Page) => page.evaluate(() => scrollY);

/** The scene never comes: the stage goes on with its stills. For what isn't about the picture,
 *  which takes a machine without a GPU a while to draw. */
const pending = withoutScene;
/** How to go to a page whose scene is held back: Firefox and WebKit don't call a page loaded while a
 *  script it asked for before that is still on its way, and on a slow start the scene's is. */
const early = { waitUntil: "domcontentloaded" } as const;

/** What the keys can reach on the stage, and whether each can be seen. */
const reachable = (page: Page) =>
  page.evaluate(() =>
    [...document.querySelectorAll<HTMLElement>(".j-stage :is(a, button, input)")]
      .filter((e) => !e.closest("[inert], [hidden]") && e.getClientRects().length && getComputedStyle(e).visibility === "visible")
      .map((e) => {
        let seen = 1;
        for (let p: HTMLElement | null = e; p && !p.matches(".wave"); p = p.parentElement) seen *= p.matches("input") ? 1 : Number(getComputedStyle(p).opacity);
        const b = e.getBoundingClientRect();
        return { name: e.getAttribute("aria-label") ?? e.textContent!.trim(), seen: seen > 0.1, on: b.left >= -0.5 && b.right <= document.documentElement.clientWidth + 0.5 && b.top >= -0.5 && b.bottom <= innerHeight + 0.5 };
      }),
  );

test.describe("where it runs", () => {
  test.use({ viewport: { width: 1440, height: 900 } });

  test("the first screen is there before the scene, and nothing on it moves when the scene arrives", async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (e) => errors.push(e.message));
    page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
    await page.addInitScript(() => {
      new PerformanceObserver((list) => {
        for (const e of list.getEntries() as (PerformanceEntry & { value: number })[]) (window as unknown as { shifts: number[] }).shifts.push(e.value);
      }).observe({ type: "layout-shift", buffered: true });
      (window as unknown as { shifts: number[] }).shifts = [];
    });
    // The scene held back: its still, the words and the controls are there without it.
    let go = () => {};
    const held = new Promise<void>((r) => (go = r));
    await page.route(/\/_astro\/scene\.[^/]+\.js$/, async (r) => (await held, r.continue()));
    await page.goto("/", early);
    await live(page);
    await expect(journey(page).locator("canvas")).not.toHaveClass(/drawn/);
    await expect(journey(page).locator(".view")).toHaveCSS("background-image", /still-/);
    const parts = "h1, .promise, .calls > *, .pick, .speck";
    const boxes = () => journey(page).locator(parts).evaluateAll((all) => all.map((e) => e.getBoundingClientRect().toJSON()));
    await page.evaluate(() => document.fonts.ready);
    const before = await boxes();
    go();
    await drawn(page);
    expect(await boxes()).toEqual(before);
    expect(await page.evaluate(() => (window as unknown as { shifts: number[] }).shifts.reduce((a, b) => a + b, 0))).toBeLessThan(0.01);
    expect(errors).toEqual([]);
  });

  test("on every stop only what shows can be reached, and it is all on the screen", async ({ page }) => {
    await pending(page);
    await page.goto("/", early);
    await live(page);
    const has = { 0: "Download", 1: "Next song", 2: "Next song", 3: "Seek in song", 4: "Seek in song" } as Record<number, string>;
    for (const [i, t] of stops.entries()) {
      await to(page, t);
      const found = await reachable(page);
      expect(found.filter((e) => !e.seen || !e.on), `stop ${i}`).toEqual([]);
      expect(found.map((e) => e.name).join(), `stop ${i}`).toContain(has[i]);
      await expect(journey(page).locator(".ticks [aria-current]")).toHaveCount(1);
      await expect(journey(page).locator(".ticks a").nth(i)).toHaveAttribute("aria-current", "step");
    }
  });

  test("the way back is the way there, and rapid scroll jumps end on the last place asked for", async ({ page }) => {
    // With the scene, small: it leads the stage's clock while it draws.
    await page.setViewportSize({ width: 800, height: 480 });
    await page.goto("/");
    await drawn(page);
    // (Of what shows: a hidden part keeps what it was last given.)
    const look = () => page.evaluate(() => [...document.querySelectorAll<HTMLElement>(".journey [data-stop], .journey .landing, .journey .mini, .journey nav, .journey .ticks i")].filter((e) => e.style.visibility !== "hidden").map((e) => e.getAttribute("style")).join("\n"));
    const there: string[] = [];
    for (const t of [0.05, 0.25, 0.5, 0.75, 0.9]) {
      await to(page, t);
      there.push(await look());
    }
    await to(page, 1);
    for (const t of [0.9, 0.75, 0.5, 0.25, 0.05]) {
      await to(page, t);
      expect(await look(), `${t}`).toBe(there.pop());
    }
    // Down, up and down again before the stage has caught up with any of them.
    await page.evaluate(async () => {
      const el = document.querySelector<HTMLElement>(".journey")!;
      const length = el.offsetHeight - innerHeight;
      for (const t of [1, 0.2, 0.9, 0]) {
        scrollTo(0, t * length);
        await new Promise(requestAnimationFrame);
      }
    });
    await settled(page);
    await expect(journey(page).locator("h1")).toBeInViewport();
    await expect(journey(page).locator(".opening")).toHaveCSS("opacity", "1");
    await expect(deck(page)).toBeHidden();
  });

  test("a wheel flick takes one step, a separate turn takes another and fine steps stay native", async ({ page, browserName }) => {
    test.setTimeout(60_000);
    // The first with the scene there, then all of them without it: drawn for so long by a busy machine it would be
    // too slow, and give way to the plain page on the way, which has other places and no steps. (WebKit has no GPU
    // here, and none of it.)
    const scene = browserName !== "webkit";
    if (!scene) await pending(page);
    await page.goto("/", early);
    await live(page);
    if (scene) await drawn(page);
    await page.mouse.move(500, 450);
    const y = () => page.evaluate(() => Math.round(scrollY));
    const measured = () => page.evaluate((stops) => {
      const el = document.querySelector<HTMLElement>(".journey")!;
      return stops.map((s) => Math.round(el.offsetTop + s * (el.offsetHeight - el.querySelector<HTMLElement>(".j-stage")!.offsetHeight)));
    }, stops);
    // (A place is seldom on a whole pixel, and an engine may round it either way.)
    const at = (place: number) => expect.poll(async () => Math.abs((await y()) - place), { timeout: 15_000 }).toBeLessThanOrEqual(1);
    if (scene) {
      const [, first] = await measured();
      await page.mouse.wheel(0, 100);
      await at(first);
      await pending(page);
      await page.evaluate(() => scrollTo(0, 0));
      await page.goto("/", early);
      await live(page);
      await expect.poll(y).toBe(0);
    }
    const places = await measured();
    const last = places.length - 1;
    for (let i = 1; i <= last; i++) {
      await page.mouse.wheel(0, 100);
      await at(places[i]);
    }
    // The app is the place after the player, and a turn back from it (over its window, too) ends at the player again.
    const app = await page.evaluate(() => Math.round(document.getElementById("app")!.getBoundingClientRect().top + scrollY));
    await flick(page, 1, 500, 450);
    await at(app);
    await page.waitForTimeout(500);
    expect(await y()).toBe(app);
    await page.mouse.move(900, 450);
    await page.mouse.wheel(0, -100);
    await at(places[last]);
    // So does one from between the two.
    await page.evaluate((y) => scrollTo({ top: y, behavior: "instant" }), places[last] + 300);
    await page.mouse.wheel(0, -100);
    await at(places[last]);
    // (With the mouse low on the screen too, where the app's part lies over the opening's foot.)
    await page.mouse.move(500, page.viewportSize()!.height - 8);
    await flick(page, -1, 500, page.viewportSize()!.height - 8);
    await at(places[last - 1]);
    await page.waitForTimeout(400);
    await at(places[last - 1]);
    await page.mouse.wheel(0, -100);
    await at(places[last - 2]);
    await page.mouse.wheel(0, 9);
    await at(places[last - 2] + 9);
    await page.waitForTimeout(500);
    await at(places[last - 2] + 9);
  });

  test("a scrollbar jump into the app takes over even on the first frames of a glide", async ({ page }) => {
    await pending(page);
    await page.goto("/", early);
    await live(page);
    await laidOut(page);
    await page.mouse.move(160, 450);
    await page.mouse.wheel(0, 100);
    await page.waitForFunction(() => scrollY > 0);
    const app = await page.evaluate(() => {
      const top = Math.round(document.getElementById("app")!.getBoundingClientRect().top + scrollY);
      scrollTo(0, top);
      return top;
    });
    await page.waitForTimeout(500);
    expect(await scrolled(page)).toBe(app);
    await page.mouse.wheel(0, 100);
    await expect.poll(() => scrolled(page)).toBe(app + RESTS[1]);
  });

  test("a section link without a pointer press takes over a wheel step", async ({ page }) => {
    await pending(page);
    await page.goto("/", early);
    await live(page);
    await laidOut(page);
    await page.mouse.move(160, 380);
    for (const [hash, key, past] of [["#download", "d", 0], ["#app", "a", 900], ["#journey-memory", "", 0]] as const) {
      await to(page, 0);
      await page.mouse.wheel(0, 100);
      await page.waitForFunction((y) => scrollY > y, past);
      if (key) await page.keyboard.press(key);
      else await journey(page).locator(`.ticks a[href="${hash}"]`).evaluate((a: HTMLAnchorElement) => a.click());
      await expect.poll(() => page.evaluate(() => location.hash)).toBe(hash);
      await expect.poll(() => page.locator(hash).evaluate((el) => {
        const offset = parseFloat(getComputedStyle(document.documentElement).scrollPaddingTop) + parseFloat(getComputedStyle(el).scrollMarginTop);
        return Math.abs(el.getBoundingClientRect().top - offset);
      }), { message: hash }).toBeLessThanOrEqual(1);
    }
  });

  const hits = (controls: Element[]) => controls.map((el) => {
    const b = el.getBoundingClientRect();
    return el.contains(document.elementFromPoint(b.x + b.width / 2, b.y + b.height / 2));
  });

  test("a short window leaves every cover clear of the navigation", async ({ page }) => {
    await pending(page);
    await page.goto("/", early);
    await live(page);
    for (const [width, height] of [[761, 270], [780, 255], [1200, 300], [960, 359], [960, 360], [1366, 650]]) {
      await page.setViewportSize({ width, height });
      if (height < 360) await expect(root(page)).not.toHaveAttribute("data-journey", /.*/);
      else await live(page);
      const picks = journey(page).locator(".opening .pick");
      await picks.first().evaluate((el) => el.scrollIntoView({ block: "center" }));
      await expect.poll(() => picks.evaluateAll(hits), { message: `${width}x${height}` }).toEqual(songs.map(() => true));
    }
  });

  test("the section below the last stop cannot catch the player's clicks", async ({ page }) => {
    await pending(page);
    await page.goto("/", early);
    await live(page);
    for (const [width, height] of [[800, 360], [960, 376], [844, 390], [800, 461], [960, 480]]) {
      await page.setViewportSize({ width, height });
      await to(page, 1);
      const landed = await journey(page).locator(".landing :is(a, button, input):visible").evaluateAll(hits);
      expect(landed.length).toBeGreaterThan(songs.length);
      expect(landed, `${width}x${height}`).not.toContain(false);
    }
  });

  test("a scroll of 40 px moves the picture anywhere on the way, to the very end and at every stop, whose words stay where they are", async ({ page }) => {
    test.setTimeout(60_000);
    await pending(page);
    await page.goto("/", early);
    await live(page);
    // Everything the page places on the stage, as the last picture's own part of the way (the scene's
    // camera has its own test: tests/unit/scene.test.ts).
    const placed = () =>
      page.evaluate(() => {
        const box = (s: string) => Object.values(document.querySelector(`.journey ${s}`)!.getBoundingClientRect().toJSON()).map((v) => Number(v).toFixed(2)).join();
        return { sleeves: box(".sleeves"), deck: box(".deck"), words: [".tray h2", ".icon h2", ".unit"].map(box) };
      });
    const px = 40 / 8120;
    // The landing: the songs rise to the last pixel; the player, where it is by then, stays.
    await to(page, 1 - 4 * px);
    let last = await placed();
    for (const n of [3, 2, 1, 0]) {
      await to(page, 1 - n * px);
      const now = await placed();
      expect(now.sleeves, `${n * 40} px before the end`).not.toBe(last.sleeves);
      expect(now.deck).toBe(last.deck);
      last = now;
    }
    for (const i of [1, 2, 3]) {
      await to(page, stops[i]);
      const there = await placed();
      for (const by of [-px, px]) {
        await to(page, stops[i] + by);
        expect((await placed()).words[i - 1], `stop ${i}`).toBe(there.words[i - 1]);
      }
    }
  });

  test("a link into the middle and a reload there show that stop at once", async ({ page }) => {
    // (Where the scene can't be drawn a reload is of the plain page.)
    if (engine(page) === "webkit") await pending(page);
    // The stage's state on the first frame after the scripts ran, before anything could glide.
    await page.addInitScript(() => {
      new MutationObserver((_, seen) => {
        if (!document.documentElement.hasAttribute("data-journey-live")) return;
        seen.disconnect();
        requestAnimationFrame(() => requestAnimationFrame(() => {
          (window as unknown as { first: string }).first = [...document.querySelectorAll<HTMLElement>(".journey [data-stop], .journey .landing")].map((e) => Number(e.style.opacity).toFixed(1)).join();
        }));
      }).observe(document, { subtree: true, attributes: true, attributeFilter: ["data-journey-live"] });
    });
    const first = () => page.evaluate(() => (window as unknown as { first: string }).first);
    await page.goto("/#journey-memory", early);
    await expect.poll(first).toBe("0.0,0.0,1.0,0.0,0.0");
    await expect(page.getByRole("heading", { name: memoryHeading })).toBeInViewport();
    await page.waitForTimeout(400);
    await page.reload(early);
    await expect.poll(first).toBe("0.0,0.0,1.0,0.0,0.0");
    await page.goto("about:blank");
    await page.goto("/#song-player", early);
    await expect.poll(first).toBe("0.0,0.0,0.0,0.0,1.0");
    await expect(deck(page)).toBeInViewport();
  });

  test("a page opened at the player and read on comes back where it was left", async ({ page }) => {
    test.skip(engine(page) === "webkit", "WebKit goes to the link's own place again, before any script here");
    await pending(page);
    await page.goto("/#song-player", early);
    await live(page);
    const light = page.locator("#light");
    await light.evaluate((e) => e.scrollIntoView({ behavior: "instant" }));
    const top = () => light.evaluate((e) => Math.round(e.getBoundingClientRect().top));
    await page.waitForTimeout(500);
    const was = await top();
    await page.goto("/credits");
    await page.goBack(early);
    await live(page);
    await expect.poll(async () => Math.abs((await top()) - was), "back").toBeLessThanOrEqual(30);
    await page.reload(early);
    await live(page);
    await expect.poll(async () => Math.abs((await top()) - was), "again").toBeLessThanOrEqual(30);
  });

  test("Back in the middle of a step goes back, and the step ends there", async ({ page }) => {
    await pending(page);
    await page.goto("/", early);
    await live(page);
    const y = () => page.evaluate(() => Math.round(scrollY));
    await page.mouse.move(500, 450);
    for (const wait of [120, 560]) {
      await page.locator('.ticks a[href="#journey-tray"]').click();
      await expect.poll(async () => (await y()) > 500 && (await y()) === (await page.waitForTimeout(200), await y())).toBe(true);
      const tray = await y();
      await page.mouse.wheel(0, 100);
      await page.waitForTimeout(wait);
      expect(await y()).toBeGreaterThan(tray);
      await page.evaluate(() => history.back());
      await expect.poll(y).toBe(0);
      await page.waitForTimeout(1400);
      expect(await y(), `Back after ${wait} ms`).toBe(0);
    }
  });

  test("the skip link goes past the journey to the player", async ({ page }) => {
    await page.goto("/");
    await live(page);
    const skip = page.getByRole("link", { name: "Skip to the player" });
    await skip.focus();
    await expect(skip).toBeInViewport();
    await page.keyboard.press("Enter");
    await expect(page.locator("#song-player")).toBeFocused();
    await expect(deck(page)).toBeInViewport({ ratio: 1 });
    // The next stop for the keys is a song.
    await page.keyboard.press("Tab");
    await expect(journey(page).locator(".sleeve").first()).toBeFocused();
  });

  test("one player on every stop and in the app below: the song, its place and whether it plays", async ({ page }) => {
    const music: string[] = [];
    page.on("request", (r) => /\/music\//.test(r.url()) && music.push(r.url()));
    await pending(page);
    await page.goto("/", early);
    await live(page);
    const app = page.locator("[data-window]");
    for (const t of stops) await to(page, t);
    expect(music, "nothing asked for before a play").toEqual([]);
    await to(page, 0);
    await journey(page).locator(".pick").nth(1).click();
    await expect(root(page)).toHaveAttribute("data-playing", "true");
    // Its cover says what a press does, and so do the others.
    const marks = (i: number) =>
      journey(page).locator(".pick").nth(i).evaluate((b) => [".i-play", ".i-pause"].map((s) => getComputedStyle(b.querySelector(s)!).visibility));
    expect(await marks(1)).toEqual(["hidden", "visible"]);
    expect(await marks(0)).toEqual(["visible", "hidden"]);
    // (WebKit doesn't report what its media elements ask for.)
    if (engine(page) !== "webkit") await expect.poll(() => music.length).toBeGreaterThan(0);
    await expect(app.locator("[data-bar-title]")).toHaveText(songs[1].title);
    await to(page, stops[2]);
    await journey(page).locator(".mini").getByRole("button", { name: "Next song" }).click();
    await to(page, stops[3]);
    await expect(inside(page).locator("[data-bind=title]")).toHaveText(songs[2].title);
    await inside(page).getByRole("button", { name: "Pause" }).click();
    await expect(root(page)).toHaveAttribute("data-playing", "false");
    const place = Number(await inside(page).getByRole("slider").inputValue());
    await to(page, 1);
    await expect(deck(page).locator("[data-bind=title]")).toHaveText(songs[2].title);
    expect(Math.abs(Number(await deck(page).getByRole("slider").inputValue()) - place)).toBeLessThan(1000);
    await journey(page).locator(".sleeve").first().click();
    await expect(deck(page).locator("[data-bind=title]")).toHaveText(songs[0].title);
    await expect(app.locator("[data-bar-title]")).toHaveText(songs[0].title);
    await expect(journey(page).locator(".deck-foot [data-credit-all]")).toHaveAttribute("href", "/credits#" + songs[0].id);
    await expect(journey(page).locator(".sleeve[aria-pressed=true]")).toHaveCount(1);
  });

  test("inside the icon Tab goes through the player, a line plays from where it is, and the page stays put", async ({ page }) => {
    await pending(page);
    await page.goto("/", early);
    await live(page);
    await to(page, stops[3]);
    const y = await scrolled(page);
    const [sung, next] = [inside(page).locator("button.sung"), inside(page).locator("button.next")];
    const at = songs[0].lyrics.findLastIndex((l) => l.atMs <= demoStart.positionMs);
    await expect(sung).toHaveText(songs[0].lyrics[at].line);
    await expect(next).toHaveText(songs[0].lyrics[at + 1].line);
    await sung.focus();
    await page.keyboard.press("Tab");
    await expect(next).toBeFocused();
    for (const name of ["Previous song", "Play", "Next song"]) {
      await page.keyboard.press("Tab");
      await expect(inside(page).getByRole("button", { name, exact: true })).toBeFocused();
    }
    await page.keyboard.press("Tab");
    await expect(inside(page).getByRole("slider")).toBeFocused();
    await next.focus();
    await page.keyboard.press("Enter");
    await expect(root(page)).toHaveAttribute("data-playing", "true");
    await expect(sung).toHaveAttribute("data-at", String(songs[0].lyrics[at + 1].atMs));
    // The focus stays with the lines when they change under it.
    await expect(inside(page).locator(".lines button:focus")).toHaveCount(1);
    expect(await scrolled(page)).toBe(y);
    // A song without lyrics shows its name in their place.
    await page.keyboard.press("6");
    await expect(inside(page).locator("[data-bind=title]")).toHaveText(songs[5].title);
    await expect(inside(page).locator(".lines")).toBeHidden();
    await page.keyboard.press("1");
    await expect(inside(page).locator(".lines")).toBeVisible();
    expect(await scrolled(page)).toBe(y);
  });

  test("a song dropped on the icon plays, and so does one dropped on the player at the end", async ({ page }) => {
    await pending(page);
    await page.goto("/", early);
    await live(page);
    /** Carries a song there by hand: where to drop it shows only once it's carried. */
    const carry = async (song: string, place: string) => {
      const middle = async (selector: string) => {
        const b = (await journey(page).locator(selector).boundingBox())!;
        return [b.x + b.width / 2, b.y + b.height / 2] as const;
      };
      const [x, y] = await middle(song);
      await page.mouse.move(x, y);
      await page.mouse.down();
      await page.mouse.move(x + 20, y + 20, { steps: 4 });
      await expect(journey(page).locator(".j-stage")).toHaveClass(/aim|carried/);
      const [left, top] = await middle(place);
      await page.mouse.move(left - 4, top, { steps: 6 });
      await page.mouse.move(left, top, { steps: 2 });
      await expect(journey(page).locator(place)).toHaveClass(/ready/);
      await page.mouse.up();
      await expect(journey(page).locator(".j-stage")).not.toHaveClass(/aim|carried/);
    };
    await carry(".pick:last-child", ".drop-target");
    await expect(deck(page).locator("[data-bind=title]")).toHaveText(songs.at(-1)!.title);
    await expect(root(page)).toHaveAttribute("data-playing", "true");
    await to(page, 1);
    await carry(".sleeve:nth-child(4)", ".deck");
    await expect(deck(page).locator("[data-bind=title]")).toHaveText(songs[3].title);
  });

  test("the still stands in while the GPU has dropped the scene", async ({ page }) => {
    await page.goto("/#journey-memory");
    await drawn(page);
    const canvas = journey(page).locator("canvas");
    await canvas.evaluate((c: HTMLCanvasElement) => {
      const lose = c.getContext("webgl2")!.getExtension("WEBGL_lose_context")!;
      addEventListener("back", () => lose.restoreContext());
      lose.loseContext();
    });
    await expect(canvas).not.toHaveClass(/drawn/);
    await expect(journey(page).locator(".view")).toHaveClass(/still/);
    await expect(journey(page).locator(".view")).toHaveAttribute("style", /still-icon/);
    await page.evaluate(() => dispatchEvent(new Event("back")));
    await drawn(page);
    await live(page);
  });

  for (const theme of ["dark", "light"] as const)
    test(`the words are AA over the scene on every stop (${theme})`, async ({ page }) => {
      test.setTimeout(90_000);
      await page.emulateMedia({ colorScheme: theme });
      await page.route("**/music/**", (r) => r.abort());
      await page.goto("/");
      await drawn(page);
      const [coolest, warmest] = [...songs].sort((a, b) => warmth(a.colour) - warmth(b.colour)).filter((_, i, all) => !i || i === all.length - 1);
      const words = [".opening h1, .opening .promise", ".tray h2, .tray p, .names .on, .mini b", ".icon h2, .icon p, .names .on, .mini b", ".unit :is(.name, .by, .lines > *, .clock > span), .names .on", ".landing :is(.sleeve b, .sleeve small, .record-info b, .record-info small, .clock > span, .credit)"];
      const found: string[] = [];
      for (const song of new Set([songs[0], coolest, warmest])) {
        for (const [i, t] of stops.entries()) {
          await to(page, t);
          if (!i) {
            await journey(page).locator(`.pick[data-song="${song.id}"]`).click();
            await journey(page).getByRole("button", { name: "Pause", exact: true }).first().click();
            // The scene's own colours follow the song's.
            await page.waitForTimeout(1000);
          }
          await sharp(page);
          const read = await textContrast(page, words[i], 16);
          expect(read.length).toBeGreaterThan(1);
          found.push(...read.filter((r) => r.ratio < 4.5).map((r) => `${song.id} stop ${i}: "${r.text}" ${r.ratio}`));
        }
      }
      expect(found).toEqual([]);
    });

  test("number keys never outline the whole opening after a click on its background", async ({ page }) => {
    await page.setViewportSize({ width: 2000, height: 1100 });
    await page.goto("/");
    await live(page);
    await page.mouse.click(23, 600);
    await expect(journey(page)).toBeFocused();
    await page.keyboard.press("4");
    await expect(journey(page).locator(".pick").nth(3)).toHaveAttribute("aria-pressed", "true");
    await page.evaluate(() => scrollTo(0, 969));
    expect(await journey(page).evaluate((el) => getComputedStyle(el).outlineStyle)).toBe("none");
  });
});

/** What every request asks for, in the order it's made. */
function requests(page: Page) {
  const asked: string[] = [];
  page.on("request", (r) => asked.push(new URL(r.url()).pathname));
  return asked;
}
/** Every layout shift from the page's start, those just after a press too: how much, and of what.
 *  Left out is what's meant to change inside a box that stays: a button's own label, the names and
 *  levels in the player (a song without lyrics gets their room), the credit, the site's bar as it
 *  leaves the top, and the pencil's note when its font arrives. Each of those has to stay small. So
 *  is the headline's own font (helpers.ts). (The bar draws in by its real edges, a step a frame, and a late
 *  frame's step is a longer one: so its steps are added up, and each change as a whole has to stay small.) */
async function shifts(page: Page) {
  await headlineFont(page);
  await page.addInitScript(() => {
    const w = window as unknown as { moved: string[] };
    w.moved = [];
    const bar = { sum: 0, at: 0 };
    new PerformanceObserver((list) => {
      for (const e of list.getEntries() as (PerformanceEntry & { value: number; sources?: { node?: Node }[] })[]) {
        const of = (e.sources ?? []).map(({ node }) => (node instanceof Element ? node : node?.parentElement)).filter((el) => !!el);
        const meant = of.length && of.every((el) => el.closest(".btn.glassy, .unit .identity, .credit, [data-site-bar], .speck"));
        if (meant && of.every((el) => el.closest("[data-site-bar]"))) {
          bar.sum = e.value + (e.startTime - bar.at < 600 ? bar.sum : 0);
          bar.at = e.startTime;
          if (bar.sum > 0.06) w.moved.push(`${bar.sum.toFixed(4)} the bar`);
        } else if ((!meant || e.value > 0.025) && !(window as unknown as { ownFont: (e: PerformanceEntry) => boolean }).ownFont(e)) w.moved.push(`${e.value.toFixed(4)} ${of.map((el) => `${el.tagName}.${el.getAttribute("class")}`).join()}`);
      }
    }).observe({ type: "layout-shift", buffered: true });
  });
  return () => page.evaluate(() => (window as unknown as { moved: string[] }).moved);
}
/** Which stop shows: the opacity of each and of the player at the end. */
const showing = (page: Page) =>
  page.evaluate(() => [...document.querySelectorAll<HTMLElement>(".journey [data-stop], .journey .landing")].map((e) => Math.round(Number(getComputedStyle(e).opacity))).join(""));

test.describe("what the visitor does on the way", () => {
  // Small, for a machine without a GPU: the real scene leads the stage's clock.
  test.use({ viewport: { width: 800, height: 480 } });

  /** All that shows at a place: the stage's own values, the song and the picture. */
  async function look(page: Page) {
    await settled(page);
    // A song chosen by its key plays, and its levels and time run on: paused, at its start.
    await expect(root(page)).toHaveAttribute("data-playing", "true");
    await page.keyboard.press("p");
    await expect(root(page)).toHaveAttribute("data-playing", "false");
    await page.locator(".deck input").evaluate((e: HTMLInputElement) => ((e.value = "0"), e.dispatchEvent(new Event("input", { bubbles: true })), e.dispatchEvent(new Event("change", { bubbles: true }))));
    // The scene's cross to another song, and the page's to another theme.
    await page.waitForTimeout(1200);
    await sharp(page);
    const values = await page.evaluate(() => ({
      stage: [...document.querySelectorAll<HTMLElement>(".journey [data-stop], .journey .landing, .journey .mini, .journey nav, .journey .ticks i")].filter((e) => e.style.visibility !== "hidden").map((e) => e.getAttribute("style")).join("\n"),
      song: document.querySelector<HTMLElement>(".j-stage")!.dataset.song,
      theme: document.documentElement.dataset.theme,
      cover: document.querySelector<HTMLElement>(".j-stage .shade")!.style.getPropertyValue("--seen"),
      // (The scene itself, not the stills a machine too slow for it gets.)
      scene: document.querySelector(".j-stage canvas")!.classList.contains("drawn"),
    }));
    return { values, picture: (await page.screenshot({ animations: "disabled", timeout: 20_000 })).toString("base64") };
  }
  /** How far two screenshots are apart: the mean of a channel's difference, of 255. */
  const apart = async (page: Page, a: string, b: string) => {
    const blank = await page.context().newPage();
    const far = await blank.evaluate(async (shots) => {
      const [x, y] = await Promise.all(shots.map(async (s) => {
        const img = await createImageBitmap(await (await fetch(`data:image/png;base64,${s}`)).blob());
        const g = Object.assign(document.createElement("canvas"), { width: img.width, height: img.height }).getContext("2d")!;
        g.drawImage(img, 0, 0);
        return g.getImageData(0, 0, img.width, img.height).data;
      }));
      return x.length === y.length ? x.reduce((sum, v, i) => sum + Math.abs(v - y[i]), 0) / x.length : Infinity;
    }, [a, b]);
    await blank.close();
    return far;
  };

  test("a turn back, a resize, a song and a theme part-way all end where the last of each says", async ({ page }) => {
    test.setTimeout(90_000);
    await steady(page);
    await page.goto("/");
    await drawn(page);
    const place = (t: number) => page.evaluate((t) => {
      const el = document.querySelector<HTMLElement>(".journey")!;
      scrollTo(0, el.offsetTop + t * (el.offsetHeight - innerHeight));
    }, t);
    await place(0.9);
    await page.waitForTimeout(60);
    await page.keyboard.press("5");
    await place(0.3);
    // (A smaller stage. Under 761 px it would be a phone's page: its turns are in tests/phone.spec.ts.)
    await page.setViewportSize({ width: 765, height: 460 });
    await page.waitForTimeout(60);
    await page.evaluate(() => document.querySelector<HTMLElement>("[data-site-bar] [data-theme-toggle]")!.click());
    await page.keyboard.press("3");
    await place(0.8);
    await page.waitForTimeout(60);
    await page.setViewportSize({ width: 800, height: 480 });
    await place(stops[2]);
    const after = await look(page);
    expect(after.values).toMatchObject({ song: songs[2].id, theme: "light" });
    await expect(root(page)).toHaveAttribute("data-journey", "");

    // The same place reached with none of that: a fresh page, the song and the theme first.
    await page.reload();
    await drawn(page);
    await place(0);
    await page.keyboard.press("3");
    await place(stops[2]);
    const plainly = await look(page);
    expect(after.values).toEqual(plainly.values);
    expect(await apart(page, after.picture, plainly.picture), "the pictures").toBeLessThan(0.2);
  });

  test("a step back from another page lands on the stop the visitor left", async ({ page }) => {
    await pending(page);
    await page.goto("/", early);
    await live(page);
    await to(page, stops[2]);
    const y = await scrolled(page);
    expect(await showing(page)).toBe("00100");
    await page.goto("/credits");
    await page.goBack();
    await live(page);
    await expect.poll(() => scrolled(page)).toBe(y);
    await expect.poll(() => showing(page)).toBe("00100");
  });

  test("a page left while the scene is still on its way keeps the journey, and the visitor's place for when they're back", async ({ page }) => {
    // Firefox and Safari cancel what's still loading as soon as the visitor follows a link, long
    // before the next page is there. Here the script's request fails at that moment in every engine.
    let cancel = () => {};
    let answer = () => {};
    const cancelled = new Promise<void>((r) => (cancel = r));
    const answered = new Promise<void>((r) => (answer = r));
    await page.route(/\/_astro\/scene\.[^/]+\.js$/, async (r) => (await cancelled, r.abort().catch(() => {})));
    await page.route("**/credits", async (r) => (await answered, r.continue()));
    await page.goto("/", early);
    await live(page);
    await to(page, stops[2]);
    const y = await scrolled(page);
    // Asked for by now (on the first idle moment, or 0.6 s after the paint).
    await page.waitForTimeout(800);
    // (Playwright can't ask a page that is leaving: it writes down how it left.)
    await page.evaluate(() => {
      addEventListener("pagehide", () => sessionStorage.setItem("left", JSON.stringify([document.documentElement.hasAttribute("data-journey"), scrollY])));
      setTimeout(() => (location.href = "/credits"));
    });
    await page.waitForTimeout(200);
    cancel();
    await page.waitForTimeout(300);
    answer();
    await page.waitForURL("**/credits");
    expect(JSON.parse(await page.evaluate(() => sessionStorage.getItem("left")!))).toEqual([true, y]);
    // Back, the script is there to load: without it the page turns plain a moment after.
    await page.unroute(/\/_astro\/scene\.[^/]+\.js$/);
    await page.goBack();
    await drawn(page);
    expect(await scrolled(page)).toBe(y);
  });

  test("a turned screen keeps the stop, though the journey's length changes with it", async ({ page }) => {
    await pending(page);
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto("/", early);
    await live(page);
    for (const [i, t] of stops.entries()) {
      await page.setViewportSize({ width: 390, height: 844 });
      await to(page, t);
      const there = stops.map((_, n) => Number(n === i)).join("");
      await expect.poll(() => showing(page), `stop ${i}`).toBe(there);
      await page.setViewportSize({ width: 844, height: 390 });
      await expect.poll(() => showing(page), `stop ${i} on its side`).toBe(there);
      await page.setViewportSize({ width: 390, height: 844 });
      await expect.poll(() => showing(page), `stop ${i} back again`).toBe(there);
    }
  });

  test("a turned screen keeps the app below the journey where it was too", async ({ page }) => {
    await pending(page);
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto("/", early);
    await live(page);
    await laidOut(page);
    // (By hand: a link leaves the heading clear of a phone's header, tests/phone.spec.ts.)
    await page.evaluate(() => scrollBy({ top: document.getElementById("app")!.getBoundingClientRect().top, behavior: "instant" }));
    const top = () => page.evaluate(() => Math.abs(Math.round(document.getElementById("app")!.getBoundingClientRect().top)));
    await expect.poll(top).toBeLessThan(2);
    // (Past the moment the stage takes to know it's off the screen.)
    await page.waitForTimeout(300);
    for (const [width, height] of [[844, 390], [390, 844]]) {
      await page.setViewportSize({ width, height });
      await expect.poll(() => page.evaluate(() => innerWidth)).toBe(width);
      await expect.poll(top, `${width}x${height}`).toBeLessThan(2);
      // And it stays there.
      await page.waitForTimeout(500);
      expect(await top(), `${width}x${height}, later`).toBeLessThan(2);
    }
  });
});

test.describe("what it asks of the page", () => {
  test.use({ viewport: { width: 1024, height: 640 } });

  test("the scene waits for the first paint, no sound is asked for before a play, and nothing shifts from the load to a change of song", async ({ page }) => {
    test.setTimeout(90_000);
    await steady(page);
    const asked = requests(page);
    const moved = await shifts(page);
    await page.goto("/");
    await drawn(page);
    const times = await page.evaluate(() => ({
      paint: performance.getEntriesByName("first-contentful-paint")[0]?.startTime ?? 0,
      // The scene's script and files; the stills and the covers' grid are the page's own.
      scene: performance.getEntriesByType("resource").filter((r) => /\/_astro\/scene\.|\/scene\/(?!still-|grid\.)/.test(r.name)).map((r) => ({ name: r.name.split("/").pop()!, at: r.startTime })),
    }));
    expect(times.scene.length).toBe(4);
    if (engine(page) !== "webkit") expect(times.paint).toBeGreaterThan(0);
    expect(times.scene.filter((r) => r.at < times.paint), `after the paint at ${times.paint}`).toEqual([]);
    // On every stop: play, pause, another song.
    for (const [i, t] of stops.entries()) await to(page, t);
    expect(asked.filter((p) => p.startsWith("/music/"))).toEqual([]);
    const controls = () => page.evaluate(() => [...document.querySelectorAll(".j-stage :is(button, input, a, .face, .album)")].filter((e) => !e.closest(".lines, .deck-foot, .credit") && getComputedStyle(e).visibility === "visible").map((e) => Object.values(e.getBoundingClientRect().toJSON()).map(Math.round).join()));
    for (const t of [0, stops[3], 1]) {
      await to(page, t);
      const before = await controls();
      for (const key of ["p", "p", "2", "6", "1", "p"]) {
        await page.keyboard.press(key);
        await page.waitForTimeout(250);
      }
      // Pointed at nothing, back on the first song: every control where it was.
      expect(await controls(), `at ${t}`).toEqual(before);
    }
    if (engine(page) !== "webkit") expect(asked.some((p) => p.startsWith("/music/"))).toBe(true);
    if (engine(page) === "chromium") expect(await moved()).toEqual([]);
  });

  test("a browser that keeps no record of the first paint gets the scene too", async ({ page }) => {
    await page.addInitScript(() => (performance.getEntriesByName = () => []));
    await page.goto("/#journey-memory");
    await drawn(page);
  });

  test("a scene too slow to draw gives way to the plain page, with the visitor's stop, song and clock", async ({ page }) => {
    // Each of its frames keeps the main thread this long, as a GPU that can't keep up does.
    await page.addInitScript(() => {
      const draw = WebGL2RenderingContext.prototype.drawElementsInstanced;
      WebGL2RenderingContext.prototype.drawElementsInstanced = function (...args) {
        draw.apply(this, args);
        const until = performance.now() + ((window as unknown as { hold?: number }).hold ?? 0);
        while (performance.now() < until);
      };
    });
    const asked = requests(page);
    await page.goto("/");
    await drawn(page);
    await to(page, 0);
    await journey(page).locator(".pick").nth(1).click();
    await expect(root(page)).toHaveAttribute("data-playing", "true");
    await page.keyboard.press("p");
    await expect(root(page)).toHaveAttribute("data-playing", "false");
    await journey(page).locator(".deck input").evaluate((e: HTMLInputElement) => ((e.value = "69650"), e.dispatchEvent(new Event("input", { bubbles: true }))));
    await page.evaluate(async () => {
      (window as unknown as { hold: number }).hold = 130;
      const el = document.querySelector<HTMLElement>(".journey")!;
      const length = el.offsetHeight - innerHeight;
      const start = performance.now();
      // On the move for as long as it takes, then at the pixels.
      while (document.documentElement.hasAttribute("data-journey") && performance.now() - start < 12_000) {
        scrollTo(0, length * (0.6 + 0.05 * Math.sin((performance.now() - start) / 400)));
        await new Promise(requestAnimationFrame);
      }
    });
    // No pin over a still: the page a failed scene gives, at the stop the visitor was at.
    await expect(root(page)).not.toHaveAttribute("data-journey", /.*/);
    await expect(page.getByRole("heading", { name: memoryHeading })).toBeInViewport();
    await expect(inside(page).locator("[data-bind=title]")).toHaveText(songs[1].title);
    await expect(deck(page).getByRole("slider")).toHaveValue("69650");
    // Everything works on it, and the scene isn't asked for again.
    const before = asked.length;
    await plain(page, 2);
    await page.waitForTimeout(1500);
    expect(asked.slice(before).filter((p) => /\/_astro\/scene\.|\/scene\/(?!still-)/.test(p))).toEqual([]);
  });

  test("a scene whose frames never get drawn gives way too, though the page itself keeps running", async ({ page }) => {
    // What a renderer without a GPU does when it falls behind: the main thread notices nothing.
    await page.addInitScript(() => {
      const wait = WebGL2RenderingContext.prototype.clientWaitSync;
      WebGL2RenderingContext.prototype.clientWaitSync = function (...args) {
        return (window as unknown as { stuck?: boolean }).stuck ? this.TIMEOUT_EXPIRED : wait.apply(this, args);
      };
    });
    await page.goto("/");
    await drawn(page);
    const took = await page.evaluate(async () => {
      (window as unknown as { stuck: boolean }).stuck = true;
      const el = document.querySelector<HTMLElement>(".journey")!;
      const length = el.offsetHeight - innerHeight;
      const start = performance.now();
      while (document.documentElement.hasAttribute("data-journey") && performance.now() - start < 12_000) {
        scrollTo(0, length * (0.6 + 0.05 * Math.sin((performance.now() - start) / 400)));
        await new Promise(requestAnimationFrame);
      }
      return performance.now() - start;
    });
    await expect(root(page)).not.toHaveAttribute("data-journey", /.*/);
    expect(took).toBeLessThan(8000);
    await expect(page.getByRole("heading", { name: memoryHeading })).toBeInViewport();
  });

  test("one slow spell doesn't cost the scene, two close together do", async ({ page }) => {
    test.setTimeout(60_000);
    // On a clock of the page's own: a machine that is slow by itself makes each spell longer, and one of
    // three seconds is as much as two.
    await ownClock(page);
    await page.addInitScript(() => {
      const w = window as unknown as { hold?: number; draws?: number; pass: (ms: number) => void };
      // (Nothing is drawn for real: it's the time that counts, and without a graphics card this takes a minute.)
      WebGL2RenderingContext.prototype.drawArrays = () => {};
      WebGL2RenderingContext.prototype.drawElementsInstanced = () => {
        w.draws = (w.draws ?? 0) + 1;
        w.pass(w.hold ?? 0);
      };
    });
    await page.setViewportSize({ width: 900, height: 640 });
    await page.goto("/");
    await drawn(page);
    await to(page, 0.6);
    /** The scene glides on for some twenty frames after the page stopped: a spell ends with them, however long
     *  this machine takes for them. */
    const rest = () => page.evaluate(async () => {
      const w = window as unknown as { draws: number };
      for (let still = 0, last = w.draws; still < 10; last = w.draws) {
        await new Promise(requestAnimationFrame);
        still = w.draws === last ? still + 1 : 0;
      }
    });
    await rest();
    /** On the move for so long, every draw taking `hold` ms. */
    const move = (hold: number, ms: number) => page.evaluate(async ([hold, ms]) => {
      (window as unknown as { hold: number }).hold = hold;
      const el = document.querySelector<HTMLElement>(".journey")!;
      const length = el.offsetHeight - innerHeight;
      const start = performance.now();
      while (document.documentElement.hasAttribute("data-journey") && performance.now() - start < ms) {
        scrollTo(0, length * (0.6 + 0.05 * Math.sin((performance.now() - start) / 400)));
        await new Promise(requestAnimationFrame);
      }
      (window as unknown as { hold: number }).hold = 0;
    }, [hold, ms]);
    const live = expect.soft(root(page));
    // Five frames a second for 2.8 s: a busy moment, not a slow GPU. (One slow spell of 1.5 s, and not
    // yet two: src/scene/pace.ts.)
    await move(200, 2800);
    await rest();
    await live.toHaveAttribute("data-journey", /.*/);
    // Another long after the first is a busy moment too.
    await page.evaluate(() => (window as unknown as { pass: (ms: number) => void }).pass(10_000));
    await move(200, 2800);
    await rest();
    await live.toHaveAttribute("data-journey", /.*/);
    // One soon after it isn't.
    await move(200, 2800);
    await expect(root(page)).not.toHaveAttribute("data-journey", /.*/);
  });

  test("while the page below is read the scene draws nothing, and it's on the song that plays when the visitor comes back", async ({ page }) => {
    test.setTimeout(60_000);
    await page.addInitScript(() => {
      const w = window as unknown as { draws: number };
      w.draws = 0;
      const draw = WebGL2RenderingContext.prototype.drawArrays;
      WebGL2RenderingContext.prototype.drawArrays = function (...args) {
        w.draws++;
        draw.apply(this, args);
      };
    });
    await page.route("**/music/**", (r) => r.abort());
    await page.goto("/");
    await drawn(page);
    await to(page, stops[3]);
    await inside(page).getByRole("button", { name: "Play", exact: true }).click();
    await expect(root(page)).toHaveAttribute("data-playing", "true");
    await page.evaluate(() => document.getElementById("lyrics")!.scrollIntoView());
    await page.waitForTimeout(500);
    const draws = () => page.evaluate(() => (window as unknown as { draws: number }).draws);
    const before = await draws();
    await page.keyboard.press("4");
    await page.evaluate(() => document.querySelector<HTMLElement>("[data-site-bar] [data-theme-toggle]")!.click());
    await page.waitForTimeout(2000);
    expect(await draws()).toBe(before);
    await to(page, stops[3]);
    expect(await draws()).toBeGreaterThan(before);
    await expect(journey(page).locator(".j-stage")).toHaveAttribute("data-song", songs[3].id);
    await expect(inside(page).locator("[data-bind=title]")).toHaveText(songs[3].title);
  });
});

test.describe("on the keys", () => {
  test.use({ viewport: { width: 1440, height: 900 } });
  test("Tab on every stop goes through what shows there, in order, and never moves the page or lands on what's hidden", async ({ page }) => {
    test.setTimeout(60_000);
    await pending(page);
    await page.goto("/", early);
    await live(page);
    test.skip(engine(page) === "webkit", "WebKit's Tab passes links by unless the reader's settings say otherwise");
    const ticks = ["Scroll to the next stop", "Opening", "Down in the tray", "Memory use", "Inside the icon", "Song"];
    const player = ["Previous song", "Play", "Next song", "Seek in song"];
    const mini = ["Play", "Next song"];
    const lines = songs[0].lyrics.slice(...((at) => [at, at + 2])(songs[0].lyrics.findLastIndex((l) => l.atMs <= demoStart.positionMs))).map((l) => l.line);
    const titles = songs.map((s) => `Play ${s.title} by ${s.artist}`);
    const expected = [
      ["Download featherplay for Windows", "Play a song", ...titles, ...ticks],
      [...ticks, ...mini],
      [...ticks, ...mini],
      [...lines, ...player, ...ticks],
    ];
    for (const [i, names] of expected.entries()) {
      await to(page, stops[i]);
      const y = await scrolled(page);
      await journey(page).focus();
      await page.keyboard.press("Tab");
      await expect(page.getByRole("link", { name: "Skip to the player" })).toBeFocused();
      const got: string[] = [];
      for (const _ of names) {
        await page.keyboard.press("Tab");
        got.push(await page.evaluate(() => {
          const el = document.activeElement as HTMLElement;
          const b = el.getBoundingClientRect();
          const seen = el.checkVisibility({ opacityProperty: !el.matches("input"), visibilityProperty: true }) && b.top >= 0 && b.bottom <= innerHeight;
          return `${el.getAttribute("aria-label") ?? el.innerText.replace(/\s+/g, " ").trim()}${seen ? "" : " (out of sight)"}`;
        }));
      }
      expect(got, `stop ${i}`).toEqual(names);
      expect(await scrolled(page), `stop ${i}: the page stayed`).toBe(y);
    }
  });
});

test("the words, the songs and both players fit every screen", async ({ page }) => {
  test.setTimeout(60_000);
  await pending(page);
  await page.goto("/", early);
  await live(page);
  const found: string[] = [];
  // (A phone has a composition of its own, and the same check for it: tests/phone.spec.ts.)
  for (const [width, height] of [[761, 1024], [768, 1024], [780, 600], [800, 619], [844, 390], [1024, 600], [1280, 720], [1440, 900], [2560, 1270]]) {
    await page.setViewportSize({ width, height });
    for (const [i, t] of stops.entries()) {
      await to(page, t);
      found.push(...(await page.evaluate(([i, at]) => {
        const out: string[] = [];
        const bar = 56;
        const box = (s: string) => document.querySelector(`.journey ${s}`)!.getBoundingClientRect();
        const fits = (s: string, foot = innerHeight) => {
          const all = [...document.querySelectorAll(`.journey ${s}`)].map((e) => e.getBoundingClientRect()).filter((b) => b.width);
          if (!all.length) out.push(`${at}: no ${s}`);
          for (const b of all) {
            if (b.left < -0.5 || b.right > document.documentElement.clientWidth + 0.5 || b.top < bar - 0.5 || b.bottom > foot + 0.5) out.push(`${at}: ${s} ${[b.left, b.top, b.right, b.bottom].map(Math.round)}`);
          }
        };
        if (document.documentElement.scrollWidth > innerWidth) out.push(`${at}: the page is ${document.documentElement.scrollWidth} wide`);
        // (The narrow composition has no songs beside its words: journey.css.)
        const narrow = matchMedia("(aspect-ratio <= 1/1), (width <= 800px) and (height > 620px)").matches;
        if (i === 0) for (const s of ["h1", ".promise", ".calls > *", ...(narrow ? [] : [".pick"])]) fits(s, box("nav").top);
        if (i === 1) fits(".tray h2"), fits(".tray p");
        if (i === 2) fits(".icon h2"), fits(".icon p");
        if (i === 3) for (const s of [".unit", ".face", ".unit .identity > div", ".unit .lines > *", ".unit .console"]) fits(s);
        if (i === 4) {
          for (const s of [".sleeve .album", ".deck", ".deck .btn", ".deck .clock", ".deck .transport"]) fits(s);
          if (box(".sleeves").bottom > box(".deck").top) out.push(`${at}: the songs on the player`);
        }
        return out;
      }, [i, `${width}x${height} stop ${i}`] as const)));
    }
  }
  expect(found).toEqual([]);
});

test.describe("on a phone", () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true });
  test("the light changed while a phone is on its side is the scene's too when it's turned back, and a wider page has its own ground", async ({ page }) => {
    await steady(page);
    await page.goto("/");
    await drawn(page);
    /** How light the wall is that the screen shows, 0 to 255. (Off the screen: a WebGL canvas that rests reads as empty.) */
    const wall = async () => {
      const shot = (await page.screenshot({ clip: { x: 0, y: 250, width: 390, height: 20 }, timeout: 20_000 })).toString("base64");
      return page.evaluate(async (shot) => {
        const img = await createImageBitmap(new Blob([Uint8Array.from(atob(shot), (c) => c.charCodeAt(0))]));
        const all = new OffscreenCanvas(img.width, img.height).getContext("2d")!;
        all.drawImage(img, 0, 0);
        const { data } = all.getImageData(0, 0, img.width, img.height);
        return data.reduce((sum, v, i) => (i % 4 === 3 ? sum : sum + v), 0) / (data.length * 0.75);
      }, shot);
    };
    const ground = () => page.locator("meta[name=theme-color]").getAttribute("content");
    const dark = await wall();
    expect(dark).toBeGreaterThan(5);
    expect(dark).toBeLessThan(60);
    await page.setViewportSize({ width: 740, height: 360 });
    await expect(root(page)).not.toHaveAttribute("data-journey", /.*/);
    await page.evaluate(() => {
      const button = document.querySelector<HTMLElement>("[data-site-bar] [data-theme-toggle]")!;
      for (let i = 0; i < 3 && document.documentElement.dataset.theme !== "light"; i++) button.click();
    });
    await expect(root(page)).toHaveAttribute("data-theme", "light");
    await page.setViewportSize({ width: 390, height: 844 });
    await live(page);
    await drawn(page);
    // (At rest: the still, which has the new light, stands in until the scene has drawn.)
    await sharp(page);
    expect(await wall()).toBeGreaterThan(180);
    const song = await ground();
    await page.setViewportSize({ width: 1024, height: 768 });
    await expect.poll(ground).not.toBe(song);
    const wide = await ground();
    await page.reload();
    expect(await ground()).toBe(wide);
  });

  test("the scene takes the first picture's place where that was, and nothing else moves", async ({ page }) => {
    await steady(page);
    const moved = await shifts(page);
    let go = () => {};
    const held = new Promise<void>((r) => (go = r));
    await page.route(/\/_astro\/scene\.[^/]+\.js$/, async (r) => (await held, r.continue()));
    await page.goto("/", early);
    await live(page);
    // (Not `fonts.ready`: WebKit's waits for the whole page, and the scene is held back.)
    await expect.poll(() => page.evaluate(() => document.fonts.status)).toBe("loaded");
    await expect(journey(page).locator(".view")).toHaveCSS("background-image", /still-hand/);
    const boxes = () => page.locator(".journey :is(h1, .promise, .pass button, .speck), .dock-bar, [data-site-bar] .brand").evaluateAll((all) => all.map((e) => e.getBoundingClientRect().toJSON()));
    /** The middle of the icon in the picture: of what's red over the taskbar's right half. */
    const icon = async () => {
      const shot = (await page.screenshot({ timeout: 20_000 })).toString("base64");
      const blank = await page.context().newPage();
      const at = await blank.evaluate(async (shot) => {
        const img = await createImageBitmap(await (await fetch(`data:image/png;base64,${shot}`)).blob());
        const k = img.width / 390;
        const g = Object.assign(document.createElement("canvas"), { width: img.width, height: img.height }).getContext("2d")!;
        g.drawImage(img, 0, 0);
        const [x0, y0, w, h] = [300, 600, 80, 60].map((v) => Math.round(v * k));
        const { data } = g.getImageData(x0, y0, w, h);
        const red: number[][] = [];
        for (let i = 0; i < data.length; i += 4) if (data[i] > 150 && data[i] > data[i + 1] * 1.6 && data[i] > data[i + 2] * 1.4) red.push([(i / 4) % w, Math.floor(i / 4 / w)]);
        return { n: red.length, x: (x0 + red.reduce((s, p) => s + p[0], 0) / red.length) / k, y: (y0 + red.reduce((s, p) => s + p[1], 0) / red.length) / k };
      }, shot);
      await blank.close();
      return at;
    };
    const [before, still] = [await boxes(), await icon()];
    go();
    await drawn(page);
    await page.waitForTimeout(500);
    expect(await boxes()).toEqual(before);
    const scene = await icon();
    expect(still.n).toBeGreaterThan(20);
    expect(scene.n).toBeGreaterThan(20);
    expect(Math.hypot(scene.x - still.x, scene.y - still.y), JSON.stringify([still, scene])).toBeLessThan(2);
    if (engine(page) === "chromium") expect(await moved()).toEqual([]);
  });

  for (const theme of ["dark", "light"] as const)
    test(`a phone's words are AA over the scene, in its player and on its sheet (${theme})`, async ({ page }) => {
      test.setTimeout(120_000);
      await steady(page);
      await page.emulateMedia({ colorScheme: theme });
      await page.route("**/music/**", (r) => r.abort());
      await page.goto("/");
      await drawn(page);
      const player = page.locator(".dock");
      const [coolest, warmest] = [...songs].sort((a, b) => warmth(a.colour) - warmth(b.colour)).filter((_, i, all) => !i || i === all.length - 1);
      const words = [".opening h1, .opening .promise", ".tray h2, .tray p", ".icon h2, .icon p", ".refrain .couplet > *", ".crate :is(.readout strong, .readout small, .credit)"];
      const found: string[] = [];
      const read = async (at: string, selector: string) => {
        let all: Awaited<ReturnType<typeof textContrast>> = [];
        // The player's own two, and the stop's once they have come.
        await expect.poll(async () => (all = await textContrast(page, selector, 16)).length, at).toBeGreaterThan(2);
        found.push(...all.filter((r) => r.ratio < 4.5).map((r) => `${at}: "${r.text}" ${r.ratio}`));
      };
      for (const song of new Set([songs[0], coolest, warmest])) {
        while ((await player.locator("[data-bind=title]").textContent()) !== song.title) await player.getByRole("button", { name: "Next song" }).click();
        await page.keyboard.press("Escape");
        const pause = player.getByRole("button", { name: "Pause" });
        if (await pause.isVisible()) await pause.click();
        // The scene's own colours follow the song's.
        await page.waitForTimeout(800);
        for (const [i, t] of stops.entries()) {
          await to(page, t);
          await sharp(page);
          await read(`${song.id} stop ${i}`, `.journey :is(${words[i]}), .dock :is(strong, small)`);
        }
        await player.getByRole("button", { name: /^Open player/ }).click();
        await page.waitForTimeout(600);
        await read(`${song.id} sheet`, "#player :is(h2, strong, small, .couplet > *, .clock > span)");
        await page.keyboard.press("Escape");
        await expect(page.locator("#player")).toBeHidden();
      }
      // It was the scene they were read over, to the end.
      await expect(journey(page).locator("canvas")).toHaveClass(/drawn/);
      expect(found).toEqual([]);
    });

  test("a swipe from anywhere on the stage scrolls the page through the journey", async ({ page, browserName }) => {
    test.skip(browserName !== "chromium", "Touch input via CDP");
    await pending(page);
    await page.goto("/", early);
    await live(page);
    const cdp = await page.context().newCDPSession(page);
    const swipe = async (x: number, y: number) => {
      const before = await scrolled(page);
      await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x, y }] });
      for (let i = 1; i <= 8; i++) await cdp.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: [{ x, y: y - i * 25 }] });
      await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
      await expect.poll(() => scrolled(page)).toBeGreaterThan(before + 100);
    };
    const from = async (selector: string) => {
      const b = (await journey(page).locator(selector).first().boundingBox())!;
      await swipe(b.x + b.width / 2, b.y + b.height / 2);
    };
    // From the link, the picture, the player at the foot, a line inside the icon and the covers.
    await from("[data-send]");
    await swipe(200, 500);
    await from(".dock .expand");
    await to(page, stops[3]);
    await from(".couplet .sung");
    await to(page, 0.99);
    await from('.crate [aria-pressed="true"]');
    await expect(page.locator("#player")).toBeHidden();
    await expect(root(page)).not.toHaveAttribute("data-playing", "true");
  });
});

/** The plain page: every stop's words and picture one under the other, and the player working. */
async function plain(page: Page, pick = 1) {
  await expect(root(page)).not.toHaveAttribute("data-journey", /.*/);
  for (const name of ["Tuck it in the tray.", memoryHeading]) await expect(page.getByRole("heading", { name })).toBeVisible();
  await expect(journey(page).locator("[data-stop] > img")).toHaveCount(3);
  expect(await journey(page).evaluate((el) => el.offsetHeight / innerHeight)).toBeLessThan(6);
  expect((await reachable(page)).filter((e) => !e.seen)).toEqual([]);
  // In the page's order, nothing on top of what came before it.
  const [icon, player, choice, end] = await Promise.all([".icon", ".unit", ".sleeves", ".deck"].map(async (s) => (await journey(page).locator(s).boundingBox())!));
  expect(icon.y + icon.height).toBeLessThanOrEqual(player.y);
  expect(player.y + player.height).toBeLessThanOrEqual(choice.y);
  expect(choice.y + choice.height).toBeLessThanOrEqual(end.y);
  await journey(page).locator(".sleeve").nth(pick).click();
  await expect(deck(page).locator("[data-bind=title]")).toHaveText(songs[pick].title);
  await expect(root(page)).toHaveAttribute("data-playing", "true");
  await inside(page).getByRole("button", { name: "Pause" }).click();
  await expect(root(page)).toHaveAttribute("data-playing", "false");
}

test.describe("where it can't run", () => {
  test.use({ viewport: { width: 1440, height: 900 } });
  test("with reduced motion the page is plain and the scene is never asked for", async ({ page }) => {
    const asked: string[] = [];
    page.on("request", (r) => asked.push(new URL(r.url()).pathname));
    await page.emulateMedia({ reducedMotion: "reduce" });
    await page.goto("/");
    await plain(page);
    expect(asked.filter((p) => /\/_astro\/scene\.|\/scene\/(?!still-|grid)/.test(p))).toEqual([]);
  });

  test("on the plain page the player is the design's size on a rounded picture of its own, with no note", async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "reduce" });
    for (const [width, height, wide] of [[2560, 1270, 1088], [1600, 900, 1088], [1280, 720, 1088]]) {
      await page.setViewportSize({ width, height });
      await page.goto("/");
      const look = await journey(page).evaluate((el) => {
        const box = (s: string) => el.querySelector(s)!.getBoundingClientRect();
        const [unit, still, neighbour] = [box(".unit"), box(".inside > img"), box(".icon > img")];
        const round = (s: string) => getComputedStyle(el.querySelector(s)!).borderRadius;
        return { unit: unit.width, side: still.left, inset: unit.left - still.left, under: still.bottom - unit.bottom, wider: still.width - neighbour.width, round: [round(".inside > img"), round(".icon > img")], pick: box(".collection .pencil").top - still.bottom };
      });
      expect(Math.abs(look.unit - wide), `${width}: the player`).toBeLessThan(13);
      expect(look.side, `${width}: the picture`).toBeGreaterThan(5);
      expect(look.inset, `${width}: around the player`).toBeGreaterThan(10);
      expect(look.under, `${width}: under the player`).toBeGreaterThan(20);
      expect(look.round[0], `${width}: its corners`).toBe(look.round[1]);
      expect(look.pick, `${width}: "pick one" clears it`).toBeGreaterThan(0);
      await expect(journey(page).locator(".guide")).toBeHidden();
    }
  });

  test("without WebGL2 the page is plain", async ({ page }) => {
    await page.addInitScript(() => delete (window as Partial<Window & typeof globalThis>).WebGL2RenderingContext);
    await page.goto("/");
    await plain(page);
  });

  test("where the GPU refuses the scene, or its script never comes, the page turns plain and keeps its place", async ({ page }) => {
    await page.addInitScript(() => {
      const get = HTMLCanvasElement.prototype.getContext as (this: HTMLCanvasElement, ...a: unknown[]) => unknown;
      HTMLCanvasElement.prototype.getContext = function (this: HTMLCanvasElement, ...a: unknown[]) {
        return a[0] === "webgl2" && location.search !== "?script" ? null : get.apply(this, a);
      } as typeof HTMLCanvasElement.prototype.getContext;
    });
    await page.route(/\/_astro\/scene\.[^/]+\.js$/, (r) => (page.url().includes("?script") ? r.abort() : r.continue()));
    for (const why of ["gpu", "script"]) {
      await page.goto(`/?${why}#journey-memory`);
      await expect(root(page), why).not.toHaveAttribute("data-journey", /.*/);
      await expect(page.getByRole("heading", { name: memoryHeading }), why).toBeInViewport();
    }
    await plain(page);
  });

  test("where one of the scene's files fails, or a lost scene never comes back, the page turns plain and keeps its place", async ({ page }) => {
    await page.route("**/scene/cells.*", (r) => (page.url().includes("?file") ? r.fulfill({ status: 404 }) : r.continue()));
    await page.goto("/?file#journey-memory");
    await expect(root(page)).not.toHaveAttribute("data-journey", /.*/);
    await expect(page.getByRole("heading", { name: memoryHeading })).toBeInViewport();
    await page.goto("/?lost#journey-memory");
    await drawn(page);
    await journey(page).locator("canvas").evaluate((c: HTMLCanvasElement) => c.getContext("webgl2")!.getExtension("WEBGL_lose_context")!.loseContext());
    await expect(journey(page).locator(".view")).toHaveAttribute("style", /still-icon/);
    await expect(root(page)).not.toHaveAttribute("data-journey", /.*/, { timeout: 10_000 });
    await expect(page.getByRole("heading", { name: memoryHeading })).toBeInViewport();
    await plain(page);
  });

  for (const [width, height] of [[1440, 900], [390, 844]])
    test(`at ${width} by ${height} the plain page of a failed scene comes back at its place, and a new visit tries the scene again`, async ({ page }) => {
      // (WebKit moves the place it has gone back to as what is above gets its height, on this page or another.)
      test.skip(engine(page) === "webkit", "WebKit's own place after a reload");
      await page.setViewportSize({ width, height });
      let fails = true;
      await page.route(/\/_astro\/scene\.[^/]+\.js$/, (r) => (fails ? r.abort() : r.continue()));
      await page.goto("/");
      await expect(root(page)).not.toHaveAttribute("data-journey", /.*/);
      await laidOut(page);
      const y = () => page.evaluate(() => Math.round(scrollY));
      for (const place of [".journey .icon", "#light"]) {
        await page.locator(place).evaluate((e) => e.scrollIntoView({ block: "center", behavior: "instant" }));
        await page.waitForTimeout(300);
        const left = await y();
        expect(left).toBeGreaterThan(300);
        await page.reload();
        await expect.poll(async () => Math.abs((await y()) - left), `${place}, again`).toBeLessThanOrEqual(3);
        await page.goto("/credits");
        await page.goBack();
        await expect.poll(async () => Math.abs((await y()) - left), `${place}, back`).toBeLessThanOrEqual(3);
        await expect(root(page)).not.toHaveAttribute("data-journey", /.*/);
      }
      fails = false;
      await page.goto("/?new");
      await live(page);
      await expect(root(page)).toHaveAttribute("data-journey", "");
    });

  // A wide window, a small one, two low ones, two upright ones and two phones.
  for (const [width, height] of [[1440, 900], [1024, 640], [1280, 600], [800, 360], [900, 1100], [768, 690], [390, 844], [375, 667]] as const)
    test(`the first screen's words stay where they are when the scene fails, at ${width} by ${height}`, async ({ page }) => {
      await page.setViewportSize({ width, height });
      let fail = () => {};
      const failed = new Promise<void>((r) => { fail = r; });
      await page.route(/\/_astro\/scene\.[^/]+\.js$/, async (r) => {
        await failed;
        await r.abort();
      });
      await page.goto("/");
      await live(page);
      await page.evaluate(() => document.fonts.ready);
      const words = () => journey(page).locator(".opening :is(h1, .promise, .btn, .picks)").evaluateAll((all) =>
        all.filter((e) => e.checkVisibility()).map((e) => {
          const { x, y, width } = e.getBoundingClientRect();
          return [e.className || e.tagName, Math.round(x), Math.round(y), Math.round(width)];
        }));
      const before = await words();
      expect(before.length).toBeGreaterThan(2);
      fail();
      await expect(root(page)).not.toHaveAttribute("data-journey", /.*/);
      const after = await words();
      expect(after.map(([name]) => name)).toEqual(before.map(([name]) => name));
      const off = after.flatMap((a, i) => a.slice(1).map((v, k) => Math.abs(Number(v) - Number(before[i][k + 1]))));
      expect(Math.max(...off), JSON.stringify({ before, after })).toBeLessThanOrEqual(1);
    });

  test("a phone whose scene fails keeps its first screen, upright, and the plain page goes on under it", async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.route(/\/_astro\/scene\.[^/]+\.js$/, (r) => r.abort());
    await page.goto("/");
    await expect(root(page)).not.toHaveAttribute("data-journey", /.*/);
    const button = journey(page).locator(".pass .btn").first();
    const at = async () => (await button.boundingBox())!.y;
    const first = await at();
    expect(first, "over the dock").toBeGreaterThan(600);
    const tray = async () => (await journey(page).locator(".tray h2").boundingBox())!.y;
    expect(await tray(), "the next words come under the first screen").toBeGreaterThan(844);
    // On its side it's the plain page all through, its button right under the words.
    await page.setViewportSize({ width: 740, height: 360 });
    await expect.poll(at).toBeLessThan(300);
    await page.setViewportSize({ width: 390, height: 844 });
    await expect.poll(at).toBe(first);
    // The same after a reload, from the first paint.
    await page.reload(early);
    expect(await at()).toBe(first);
    // Reduced motion has the plain page's own first screen.
    await page.emulateMedia({ reducedMotion: "reduce" });
    await page.goto("/?new");
    await expect.poll(at).toBeLessThan(400);
  });

  test("a GPU lost while the scene loads leaves the plain page, not an empty stage", async ({ page }) => {
    await page.addInitScript(() => {
      const make = WebGL2RenderingContext.prototype.texImage2D as (...args: unknown[]) => void;
      let lost = false;
      WebGL2RenderingContext.prototype.texImage2D = function (this: WebGL2RenderingContext, ...args: unknown[]) {
        if (!lost) this.getExtension("WEBGL_lose_context")!.loseContext();
        lost = true;
        make.apply(this, args);
      };
    });
    await page.goto("/#journey-memory");
    await expect(root(page)).not.toHaveAttribute("data-journey", /.*/, { timeout: 20_000 });
    await expect(journey(page).locator("canvas")).not.toHaveClass(/drawn/);
    await expect(page.getByRole("heading", { name: memoryHeading })).toBeInViewport();
    await plain(page);
  });

  test("a download pressed while the scene loads, which Firefox takes for leaving, doesn't cost the page its scene", async ({ page }) => {
    // As it goes there: the page is told it's being left, its requests fail, and it stays.
    let first = true;
    await page.route("**/scene/cells.*", async (r) => {
      if (!first) return r.continue();
      first = false;
      await page.evaluate(() => dispatchEvent(new Event("beforeunload")));
      await r.abort();
    });
    await page.goto("/", early);
    await useStage(page);
    await expect.poll(() => first).toBe(false);
    await expect(root(page)).toHaveAttribute("data-journey", "");
    await drawn(page);
    await live(page);
  });

  for (const [what, width, height, fails] of [["on a desktop", 1440, 900, false], ["in a small window", 1024, 640, false], ["on a phone", 390, 844, false], ["on a desktop where the scene fails", 1440, 900, true], ["on a phone where the scene fails", 390, 844, true]] as const)
    test(`all that shifts on the way down adds up to less than what a visitor would notice, ${what}`, async ({ page }) => {
      await page.setViewportSize({ width, height });
      test.skip(engine(page) !== "chromium", "Only Chromium reports layout shifts");
      await steady(page);
      await page.addInitScript(() => {
        const w = window as unknown as { sum: number; words: number };
        [w.sum, w.words] = [0, 0];
        new PerformanceObserver((list) => {
          for (const e of list.getEntries() as (PerformanceEntry & { value: number; sources: { node?: Node }[] })[]) {
            w.sum += e.value;
            if (e.sources.some(({ node }) => node instanceof Element && node.closest(".opening"))) w.words += e.value;
          }
        }).observe({ type: "layout-shift", buffered: true });
      });
      if (fails) await page.route(/\/_astro\/scene\.[^/]+\.js$/, (r) => r.abort());
      await page.goto("/");
      if (fails) await expect(root(page)).not.toHaveAttribute("data-journey", /.*/);
      else await drawn(page);
      for (let i = 0; i < 8; i++) {
        await page.evaluate(() => scrollBy({ top: innerHeight * 0.7, behavior: "instant" }));
        await page.waitForTimeout(500);
      }
      // The first screen's words stay where they are, scene or not. (A font that comes late may nudge them.)
      expect(await page.evaluate(() => (window as unknown as { words: number }).words), "its words").toBeLessThan(0.01);
      // (0.1 is where the web's own measure stops calling it good.)
      expect(await page.evaluate(() => (window as unknown as { sum: number }).sum)).toBeLessThan(0.1);
    });

  test("a scene dropped twice in a few seconds has its whole wait each time", async ({ page }) => {
    await page.goto("/");
    await drawn(page);
    const canvas = journey(page).locator("canvas");
    await canvas.evaluate((c: HTMLCanvasElement) => {
      const lose = c.getContext("webgl2")!.getExtension("WEBGL_lose_context")!;
      addEventListener("drop", () => lose.loseContext());
      addEventListener("back", () => lose.restoreContext());
    });
    const send = (name: string) => page.evaluate((name) => dispatchEvent(new Event(name)), name);
    await page.clock.install();
    await send("drop");
    await expect(canvas).not.toHaveClass(/drawn/);
    await send("back");
    await expect(canvas).toHaveClass(/drawn/, { timeout: 20_000 });
    await page.clock.fastForward(4000);
    await send("drop");
    await expect(canvas).not.toHaveClass(/drawn/);
    // The first wait would be over by now, the second one isn't.
    await page.clock.fastForward(3000);
    await expect(root(page)).toHaveAttribute("data-journey", "");
    await page.clock.fastForward(4000);
    await expect(root(page)).not.toHaveAttribute("data-journey", /.*/);
  });

  test("while one of the scene's files never answers the stage goes on with its stills", async ({ page }) => {
    test.skip(engine(page) === "webkit" && process.platform === "win32", "No AVIF there: its other files fail first, and the page is the plain one");
    await page.route("**/scene/project.*", () => {});
    await page.goto("/");
    await live(page);
    for (const [t, still] of [[stops[1], /still-tray/], [stops[2], /still-icon/], [stops[3], /still-inside/]] as const) {
      await to(page, t);
      await expect(journey(page).locator(".view")).toHaveAttribute("style", still);
    }
    await inside(page).getByRole("button", { name: "Next song" }).click();
    await expect(inside(page).locator("[data-bind=title]")).toHaveText(songs[1].title);
    await to(page, 1);
    await expect(deck(page)).toBeInViewport({ ratio: 1 });
    await expect(root(page)).toHaveAttribute("data-journey", "");
  });

  test("a scene that fails while the page below is read leaves the visitor where they were", async ({ page }) => {
    let fail = () => {};
    const held = new Promise<void>((r) => (fail = r));
    await page.route(/\/_astro\/scene\.[^/]+\.js$/, async (r) => (await held, r.abort()));
    const asked = page.waitForRequest(/\/_astro\/scene\.[^/]+\.js$/);
    await page.goto("/", early);
    await live(page);
    // (Sections still being laid out would move it by themselves.)
    await laidOut(page);
    // (Read on before the page has asked for its scene, it never would, and there'd be none to fail.)
    await asked;
    await page.evaluate(() => document.getElementById("lyrics")!.scrollIntoView());
    await page.waitForTimeout(600);
    const top = () => page.evaluate(() => document.getElementById("lyrics")!.getBoundingClientRect().top);
    const before = await top();
    fail();
    await expect(root(page)).not.toHaveAttribute("data-journey", /.*/);
    await page.waitForTimeout(300);
    expect(Math.abs((await top()) - before)).toBeLessThan(2);
  });

  test("only leaving the scene for good frees its drawing buffer and program", async ({ page }) => {
    await page.goto("/");
    await drawn(page);
    const gpu = () => journey(page).locator("canvas").evaluate((canvas: HTMLCanvasElement) => {
      const gl = canvas.getContext("webgl2")!;
      return [gl.drawingBufferWidth, gl.drawingBufferHeight, !!gl.getParameter(gl.CURRENT_PROGRAM)];
    });
    const drawing = await gpu();
    expect(drawing[2]).toBe(true);
    await page.setViewportSize({ width: 740, height: 360 });
    await expect(root(page)).not.toHaveAttribute("data-journey", /.*/);
    expect(await gpu()).toEqual(drawing);
    await page.setViewportSize({ width: 1440, height: 900 });
    await drawn(page);
    await page.emulateMedia({ reducedMotion: "reduce" });
    await expect(root(page)).not.toHaveAttribute("data-journey", /.*/);
    expect(await gpu()).toEqual([1, 1, false]);
  });

  test("reduced motion switched on part-way turns the page plain at the same stop", async ({ page }) => {
    await page.goto("/");
    await live(page);
    await to(page, 1);
    await page.emulateMedia({ reducedMotion: "reduce" });
    await expect(root(page)).not.toHaveAttribute("data-journey", /.*/);
    await expect(deck(page)).toBeInViewport();
    await plain(page);
  });

  test("seek by the peaks, the keys and a line with reduced motion", async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "reduce" });
    await page.goto("/");
    const seek = deck(page).getByRole("slider");
    await seek.press("Home");
    await seek.press("ArrowRight");
    await expect(seek).toHaveAttribute("aria-valuetext", /^0:05 of /);
    await seek.press("ArrowLeft");
    await expect(seek).toHaveAttribute("aria-valuetext", /^0:00 of /);
    await expect(inside(page).locator("span.sung")).toHaveText("•••");
    const box = (await seek.boundingBox())!;
    await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
    expect(Math.abs(Number(await seek.inputValue()) - songs[0].durationMs / 2)).toBeLessThan(1500);
    const next = inside(page).locator("button.next");
    const at = await next.getAttribute("data-at");
    await next.click();
    await expect(inside(page).locator("button.sung")).toHaveAttribute("data-at", at!);
    await expect(root(page)).toHaveAttribute("data-playing", "true");
    expect(await inside(page).evaluate((el) => el.getAnimations({ subtree: true }).filter((a) => !(a instanceof CSSTransition)).length)).toBe(0);
  });
});
