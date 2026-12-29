import { expect, test, type Page } from "./test";
import { songs } from "../src/data/songs";
import { short } from "../src/demo/player";
import { stops } from "../src/scene/path";
import { deck, inside, journey, live, root, settled, to } from "./stage";

// The opening's stage where the picture doesn't matter: where its links land, its words, its credit
// row, its foot and the bar's Download over it. The scene never comes here (tests/test.ts), and these
// have browsers of their own: in the one that draws the scene without a GPU (journey.spec.ts) their
// large screens slowed every scene after them.
test.use({ viewport: { width: 1440, height: 900 } });

test("early Safari keeps both themes, the glass and the controls' transitions", async ({ page, browserName }) => {
  // Model Safari 17.0's CSS parser on the built styles, including the feature queries.
  await page.route("**/*.css", async (route) => {
    const response = await route.fetch();
    const body = (await response.text())
      .replace(/\b(?:light-dark|linear)\(/g, "unsupported(")
      .replace(/(?<!-webkit-)backdrop-filter:/g, "unsupported-filter:");
    await route.fulfill({ response, body });
  });
  await page.goto("/");
  await expect(page.locator("body")).toHaveCSS("color", "rgb(255, 255, 255)");
  await page.locator("[data-theme-toggle]").click();
  await expect(page.locator("body")).toHaveCSS("color", "rgb(15, 15, 15)");
  if (browserName === "webkit") await expect(inside(page)).toHaveCSS("-webkit-backdrop-filter", /blur\(/);
  await expect(page.locator("[data-window] .fp-play").first()).toHaveCSS("transition-property", /border-radius/);
  await expect(page.locator("[data-lo-glow] .knob")).toHaveCSS("transition-property", /--k-left/);
});

test("the phone's Lyrics button stays put as the new song's lines come into view", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto("/#app");
  await page.locator(".dock-bar [data-do=next]").click();
  await expect(page.locator(".dock-bar [data-bind=title]")).toHaveText(songs[1].title);
  const opener = page.locator("[data-detail=lyrics]");
  const top = await opener.evaluate((button) => {
    button.scrollIntoView({ block: "center", behavior: "instant" });
    return button.getBoundingClientRect().top;
  });
  await expect(page.locator("#lyrics .lyric-card").first()).toHaveAttribute("data-song", songs[1].id);
  // The card places the new lines on the next frame.
  await page.evaluate(() => new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done()))));
  expect(Math.abs((await opener.boundingBox())!.y - top)).toBeLessThan(2);
});

test("without checkVisibility the song, selected step and detail sheet still work", async ({ page }) => {
  // Safari before 17.4. One missing method must not interrupt the player's subscribers.
  await page.setViewportSize({ width: 390, height: 844 });
  await page.addInitScript(() => Reflect.deleteProperty(Element.prototype, "checkVisibility"));
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.goto("/#app");
  await page.locator(".dock-bar [data-do=next]").click();
  await expect(page.locator(".dock-bar [data-bind=title]")).toHaveText(songs[1].title);
  const steps = page.locator("#after-app");
  await steps.locator("label", { hasText: "Lyrics" }).click();
  await expect(steps.locator("input[value=lyrics]")).toBeChecked();
  await expect(steps.locator("[data-seg-pill]")).toBeVisible();
  const opener = page.locator("[data-detail=lyrics]");
  await opener.click();
  await page.locator("[data-detail-close]").click();
  await expect(opener).toBeFocused();
  // Turning lyrics off hides this row but reserves its space.
  await opener.click();
  await page.locator("#lyrics .lyric-card").first().evaluate((card) => card.setAttribute("data-off", ""));
  await expect(opener).toBeHidden();
  await page.locator("[data-detail-close]").click();
  await expect(page.locator("#lyrics-title")).toBeFocused();
  expect(errors).toEqual([]);
});

test("each step's link lands exactly on its stop", async ({ page }) => {
  // (A phone has its stops in the header's list: tests/phone.spec.ts.)
  for (const [width, height] of [[1600, 900], [820, 1180]]) {
    await page.setViewportSize({ width, height });
    await page.goto("/");
    await live(page);
    for (const [i, t] of stops.entries()) {
      await journey(page).locator(".ticks a").nth(i).click();
      const off = () => page.evaluate((t) => {
        const el = document.querySelector<HTMLElement>(".journey")!;
        return Math.abs(scrollY - t * (el.offsetHeight - innerHeight));
      }, t);
      await expect.poll(off, `${width}: step ${i}`).toBeLessThan(1);
      await settled(page);
      // The parts up to this step are full, the ones after it empty.
      expect(await filled(page), `${width}: step ${i}`).toEqual(stops.map((_, n) => (n <= i ? 100 : 0)));
    }
    // A section below keeps its room under the bar.
    expect(await page.evaluate(() => parseFloat(getComputedStyle(document.documentElement).scrollPaddingTop))).toBe(76);
    await page.evaluate(() => scrollTo(0, 0));
  }
});

/** How much of each stop's part of the line is filled, in percent. */
const filled = (page: Page) =>
  journey(page).locator(".ticks i").evaluateAll((all) => all.map((e) => {
    const clip = getComputedStyle(e).clipPath;
    return clip === "none" ? 100 : Math.round(100 - parseFloat(clip.split(" ")[1]));
  }));

test("the way on names the stop the stage is at, and fills towards the next, there and back", async ({ page }) => {
  await page.goto("/");
  await live(page);
  const read = async () => ({ name: await journey(page).locator(".names .on").allTextContents(), full: await filled(page) });
  const way = [
    [0, "Scroll", [100, 0, 0, 0, 0]],
    [0.12, "Scroll", [100, 38, 0, 0, 0]],
    [stops[1], "In the tray", [100, 100, 0, 0, 0]],
    [stops[2], "Memory", [100, 100, 100, 0, 0]],
    [stops[3], "Inside the icon", [100, 100, 100, 100, 0]],
  ] as const;
  for (const [t, name, full] of [...way, ...way.toReversed()]) {
    await to(page, t);
    expect(await read(), `${t}`).toEqual({ name: [name], full });
  }
});

test("the small player stays as wide with every song and has room for its whole name, in every window", async ({ page }) => {
  await page.goto("/");
  await live(page);
  await page.evaluate(() => document.fonts.ready);
  const mini = journey(page).locator(".mini");
  for (const [width, height] of [[1440, 900], [761, 1024], [844, 390]]) {
    await page.setViewportSize({ width, height });
    await to(page, stops[2]);
    const wide = new Set<number>();
    for (const song of songs) {
      await journey(page).locator(`.sleeve[data-song="${song.id}"]`).evaluate((b: HTMLElement) => b.click());
      const name = mini.locator("b");
      await expect(name).toHaveText(short(song.title));
      const [text, box] = await name.evaluate((e) => {
        const r = document.createRange();
        r.selectNodeContents(e);
        return [r.getBoundingClientRect().width, e.getBoundingClientRect().width];
      });
      expect(text, `${width}: ${song.title}`).toBeLessThanOrEqual(box);
      wide.add(await mini.evaluate((e) => e.getBoundingClientRect().width));
    }
    expect(wide.size, `${width}`).toBe(1);
  }
});

test("the small player's line runs by itself while the song does, and nothing on the stage moves while it's paused", async ({ page }) => {
  await page.route("**/music/**", (r) => r.abort());
  await page.goto("/");
  await live(page);
  await to(page, stops[2]);
  const mini = journey(page).locator(".mini");
  const line = mini.getByRole("progressbar", { name: "Place in the song" });
  const moves = () => journey(page).locator(".j-stage").evaluate((e) => e.getAnimations({ subtree: true }).filter((a) => a.playState === "running").map((a) => ((a.effect as KeyframeEffect).target as Element).parentElement!.className));
  await expect.poll(moves).toEqual([]);
  const before = await line.getAttribute("aria-valuetext");
  await mini.getByRole("button", { name: "Play", exact: true }).click();
  await expect(root(page)).toHaveAttribute("data-playing", "true");
  await expect.poll(moves).toEqual(["heard"]);
  // The time is in its label.
  await expect(line).not.toHaveAttribute("aria-valuetext", before!);
  await expect(line).toHaveAttribute("aria-valuetext", /^\d+:\d\d of \d+:\d\d$/);
  // One animation to the song's end: no tick of the clock writes to the line. (The sound may start it
  // over as it gets going, or fails: asked again until it's under way.)
  const written = () =>
    line.locator("i").evaluate(async (e) => {
      let n = 0;
      const watch = new MutationObserver((all) => (n += all.length));
      watch.observe(e, { attributes: true });
      await new Promise((r) => setTimeout(r, 2200));
      watch.disconnect();
      return n;
    });
  await expect.poll(written, { timeout: 12_000 }).toBe(0);
  await expect(root(page)).toHaveAttribute("data-playing", "true");
  await mini.getByRole("button", { name: "Pause", exact: true }).click();
  await expect.poll(moves).toEqual([]);
});

test("as the page opens the arrow dips twice and rests, and no more once the page is scrolled", async ({ page }) => {
  const dips = () => journey(page).locator(".onward svg").evaluate((e) => e.getAnimations().map((a) => a.effect!.getComputedTiming().iterations));
  await page.goto("/");
  await live(page);
  expect(await dips()).toEqual([2]);
  await expect.poll(dips).toEqual([]);
  // Scrolled before it has begun: it never does. Opened further down: neither.
  await page.reload();
  await live(page);
  await to(page, 0.05);
  await expect.poll(dips, { timeout: 1000 }).toEqual([]);
  await page.goto("/#journey-memory");
  await page.reload();
  await live(page);
  // (Within the second before it would begin: WebKit goes to the stop just after the page has started.)
  await expect.poll(dips, { timeout: 1000 }).toEqual([]);
});

test("the sung lines have the page's own apostrophes, wherever the song goes", async ({ page }) => {
  await page.goto("/");
  await live(page);
  await to(page, stops[3]);
  const read = () => inside(page).locator(".lines").innerText();
  const seek = (ms: number) => deck(page).locator("input").evaluate((e: HTMLInputElement, ms) => ((e.value = String(ms)), e.dispatchEvent(new Event("input", { bubbles: true }))), ms);
  for (const l of songs[0].lyrics.filter((l) => l.line.includes("'")).slice(0, 6)) {
    await seek(l.atMs);
    await expect(inside(page).locator("button.sung")).toHaveAttribute("data-at", String(l.atMs));
    expect(await read()).toContain("’");
    expect(await read()).not.toContain("'");
  }
});

test("the words are gone before the screen turns into them, and come back the same way", async ({ page }) => {
  await page.goto("/");
  await live(page);
  // (To what a screen can show: WebKit scrolls to whole pixels, which left 0.00001.)
  const shown = () => journey(page).locator(".opening").evaluate((e) => Math.round(255 * Number(getComputedStyle(e).opacity)) / 255);
  for (const [t, least, most] of [[0.01, 1, 1], [0.036, 0.3, 0.7], [0.055, 0, 0], [0.036, 0.3, 0.7], [0, 1, 1]]) {
    await to(page, t);
    expect(await shown(), `${t}`).toBeGreaterThanOrEqual(least);
    expect(await shown(), `${t}`).toBeLessThanOrEqual(most);
  }
});

test("the tray's words are whole at their stop and gone before the monitor's edge is over them, both ways", async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto("/");
  await live(page);
  const shown = () => journey(page).locator(".tray").evaluate((e) => Number(getComputedStyle(e).opacity));
  for (const t of [stops[1], 0.374, 0.385, stops[2], 0.385, 0.374, stops[1]]) {
    await to(page, t);
    if (t === stops[1]) expect(await shown()).toBe(1);
    else expect(await shown(), `${t}`).toBeLessThan(0.15);
  }
});

test("on the plain page too the opening's ground fades into the page below, without an edge", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  for (const theme of ["dark", "light"] as const) {
    await page.emulateMedia({ colorScheme: theme });
    for (const [width, height] of [[1600, 900], [820, 1180]]) {
      await page.setViewportSize({ width, height });
      await page.goto("/");
      const y = await page.evaluate(() => {
        const end = document.querySelector(".j-stage")!.getBoundingClientRect().bottom + scrollY;
        scrollTo({ top: end - innerHeight / 2, behavior: "instant" });
        return Math.round(end - scrollY);
      });
      await page.waitForTimeout(300);
      // A strip of the bare ground at the side, over the end of the opening.
      const strip = await page.screenshot({ clip: { x: 4, y: y - 130, width: 12, height: 160 } });
      const rows = await page.evaluate(async (png) => {
        const image = await createImageBitmap(await (await fetch(`data:image/png;base64,${png}`)).blob());
        const canvas = Object.assign(document.createElement("canvas"), { width: image.width, height: image.height });
        const ctx = canvas.getContext("2d")!;
        ctx.drawImage(image, 0, 0);
        const { data } = ctx.getImageData(0, 0, image.width, image.height);
        return Array.from({ length: image.height }, (_, r) => [0, 1, 2].map((c) => Array.from({ length: image.width }, (_, x) => data[(r * image.width + x) * 4 + c]).reduce((a, b) => a + b, 0) / image.width));
      }, strip.toString("base64"));
      const step = Math.max(...rows.slice(3).map((row, i) => Math.max(...row.map((v, c) => Math.abs(v - rows[i][c])))));
      expect(step, `${theme}, ${width}: the most that three lines differ by`).toBeLessThan(9);
    }
  }
});

test("on a phone's short side the credit's row is above the fold, and nothing is behind the bar", async ({ page }) => {
  for (const [width, height] of [[800, 360], [844, 390], [932, 430], [915, 412]]) {
    await page.setViewportSize({ width, height });
    await page.goto("/");
    await live(page);
    await to(page, 1);
    const edges = await page.evaluate(() => {
      const box = (s: string) => document.querySelector(s)!.getBoundingClientRect();
      return { bar: box("[data-site-bar] .row").bottom, songs: box(".landing .sleeves").top, foot: box(".deck-foot").bottom, sound: box(".deck-foot .sound").bottom };
    });
    expect(edges.songs - edges.bar, `${width}: the songs`).toBeGreaterThanOrEqual(height < 380 ? 0 : 6);
    expect(height - Math.max(edges.foot, edges.sound), `${width}: the credit`).toBeGreaterThanOrEqual(0);
  }
});

test("the picture fades into the page below, under the credit, and only at the end", async ({ page }) => {
  for (const [width, height] of [[1600, 900], [1280, 720], [2560, 1270]]) {
    await page.setViewportSize({ width, height });
    await page.goto("/");
    await live(page);
    const mask = () => journey(page).locator(".view").evaluate((e) => getComputedStyle(e).maskImage);
    await to(page, stops[3]);
    expect(await mask()).toBe("none");
    await to(page, 1);
    // Nothing left of it at its last line, and all of it from 90 px up.
    expect(await mask()).toMatch(/calc\(100% - 90px\).*rgba\(0, 0, 0, 0\)\)?$/);
    expect(await journey(page).locator(".j-stage").evaluate((e) => getComputedStyle(e).backgroundImage + getComputedStyle(e).backgroundColor)).toBe("nonergba(0, 0, 0, 0)");
    const room = await page.evaluate(() => document.querySelector(".j-stage")!.getBoundingClientRect().bottom - document.querySelector(".deck-foot .credit")!.getBoundingClientRect().bottom);
    expect(room, `${width}x${height}`).toBeGreaterThan(60);
    await to(page, stops[2]);
    expect(await mask()).toBe("none");
  }
});

test("the capsule's Download is the quiet one only while the player's own is on screen", async ({ page }) => {
  await page.goto("/");
  await live(page);
  const bar = page.locator("[data-site-bar]");
  const ground = () => bar.locator("[data-dl]").evaluate((e) => getComputedStyle(e).backgroundColor);
  // (The player lies unseen on the pinned stage all along.)
  await to(page, stops[3]);
  await expect(bar).not.toHaveAttribute("data-quiet", /.*/);
  await page.waitForTimeout(400);
  const red = await ground();
  await to(page, 1);
  await expect(bar).toHaveAttribute("data-quiet", "");
  // (Once its colour has faded over.)
  await expect.poll(ground).toMatch(/0\.0\d+\)$/);
  await page.evaluate(() => document.getElementById("lyrics")!.scrollIntoView());
  await expect(bar).not.toHaveAttribute("data-quiet", /.*/);
  await expect.poll(ground).toBe(red);
  await to(page, 1);
  await expect(bar).toHaveAttribute("data-quiet", "");
  await to(page, stops[3]);
  await expect(bar).not.toHaveAttribute("data-quiet", /.*/);
});

test("the sound button stays round and every licence in one piece, whatever the credit says", async ({ page }) => {
  // (Three windows and six songs in each: near the usual limit in WebKit on Windows.)
  test.setTimeout(90_000);
  await page.route("**/music/**", (r) => r.abort());
  // (A phone's credit row is another: tests/phone.spec.ts.)
  for (const [width, height] of [[761, 1024], [1024, 768], [1440, 900]]) {
    await page.setViewportSize({ width, height });
    await page.goto("/");
    await live(page);
    await to(page, 1);
    const right: number[] = [];
    for (const [i, song] of songs.entries()) {
      await journey(page).locator(".sleeve").nth(i).click();
      await expect(journey(page).locator(".deck-foot [data-credit-all]")).toHaveAttribute("href", `/credits#${song.id}`);
      const sound = (await journey(page).locator(".deck-foot .sound").boundingBox())!;
      expect([sound.width, sound.height], `${width}: ${song.title}`).toEqual([36, 36]);
      // Each link on one line, and none on another.
      const lines = await journey(page).locator(".deck-foot a").evaluateAll((all) => all.map((a) => a.getClientRects().length));
      expect(lines, `${width}: ${song.title}`).toEqual(lines.map(() => 1));
      const app = (await journey(page).locator(".deck-foot > a").boundingBox())!;
      const credit = (await journey(page).locator(".deck-foot .credit").boundingBox())!;
      expect(credit.x + credit.width).toBeLessThanOrEqual(app.x);
      right.push(Math.round(app.x + app.width));
    }
    expect(new Set(right).size, `${width}: Try the app stays`).toBe(1);
  }
});

// (Here for WebKit, which tells of a move where the mouse only rests.)
test("a section pressed at the top: what the capsule brings under the still mouse says and opens nothing", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const bar = page.locator("[data-site-bar]");
  for (const name of ["Questions", "Lyrics"]) {
    await page.goto("/");
    await bar.getByRole("link", { name }).click();
    await expect(bar).toHaveAttribute("data-state", "capsule");
    // The part under the mouse now is another one.
    await expect.poll(() => bar.locator("[data-part]:hover").count()).toBeGreaterThan(0);
    await page.waitForTimeout(900);
    await expect(page.locator("[data-bar-tip]")).not.toHaveAttribute("data-on", /.*/);
    await expect(page.locator(".fly:popover-open")).toHaveCount(0);
  }
  // A move of the mouse there is meant.
  const at = (await bar.locator("[data-part][data-tip]:hover").boundingBox())!;
  await page.mouse.move(at.x + at.width / 2, at.y + at.height / 2);
  await expect(page.locator("[data-bar-tip]")).toHaveAttribute("data-on", "");
});
