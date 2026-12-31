import { expect, test, type Page } from "./test";
import { laidOut, wake, wears } from "./helpers";
import { songs } from "../src/data/songs";
import { luminance, opening, rgb } from "./set";

// Selected text: rounded pieces of a soft wash in the playing song's colour, drawn behind the
// selected lines (src/scripts/selection.ts); native selection stays underneath, so copying
// works as ever.

/** The built set's songs: the one every player starts on, one between with a colour of its own,
 *  and the palest (the faintest wash on light paper). */
const other = songs[3];
const palest = [...songs].sort((a, b) => luminance(b.colour) - luminance(a.colour))[0];
const pick = (page: Page, id: string) => page.evaluate((id) => document.querySelector<HTMLElement>(`#fly-song [data-song="${id}"]`)!.click(), id);

/** Select a block of text in view and count the lines by their vertical centres. */
async function selectIn(page: Page, selector: string) {
  await laidOut(page);
  return page.locator(selector).first().evaluate((p) => {
    p.scrollIntoView({ block: "center", behavior: "instant" });
    const sel = document.getSelection()!;
    sel.selectAllChildren(p);
    const rects = [...sel.getRangeAt(0).getClientRects()];
    const tops = new Set(rects.filter((x) => x.width > 1).map((x) => Math.round((x.top + x.bottom) / 2 / 4)));
    return { text: p.textContent!.trim(), lines: tops.size };
  });
}

const selectLede = (page: Page) => selectIn(page, "#light .t-lede");

for (const theme of ["dark", "light"] as const) {
  test(`selecting a paragraph draws a rounded piece per line, and the native highlight steps aside (${theme})`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: theme });
    await page.goto("/");
    const { lines } = await selectLede(page);
    const pieces = page.locator(".sel-layer > span");
    await expect(pieces).toHaveCount(lines);
    const radius = await pieces.first().evaluate((el) => parseFloat(getComputedStyle(el).borderTopLeftRadius));
    // A wash you can see: the accent at a low alpha, not transparent.
    const wash = await pieces.first().evaluate((el) => getComputedStyle(el).backgroundColor);
    expect(wash).not.toMatch(/rgba\(0, 0, 0, 0\)|transparent/);
    expect(radius).toBeGreaterThanOrEqual(4);
    // Each piece covers its line of text.
    const lede = (await page.locator("#light .t-lede").boundingBox())!;
    for (const b of await pieces.all()) {
      const r = (await b.boundingBox())!;
      expect(r.x).toBeGreaterThanOrEqual(lede.x - 4);
      expect(r.x + r.width).toBeLessThanOrEqual(lede.x + lede.width + 4);
      expect(r.y).toBeGreaterThanOrEqual(lede.y - 4);
      expect(r.y + r.height).toBeLessThanOrEqual(lede.y + lede.height + 4);
    }
    const bg = await page.evaluate(() => getComputedStyle(document.querySelector("#light .t-lede")!, "::selection").backgroundColor);
    expect(bg).toMatch(/rgba\(0, 0, 0, 0\)|transparent/);
    // Collapsed: the pieces fade and go.
    await page.evaluate(() => document.getSelection()!.removeAllRanges());
    await expect(pieces).toHaveCount(0);
  });
}

test("extending the heading selection into the player leaves no highlights travelling between columns", async ({ page }) => {
  await page.setViewportSize({ width: 1920, height: 980 });
  await page.emulateMedia({ colorScheme: "light" });
  await page.goto("/#app");
  await laidOut(page);
  // (Until the window is placed its words aren't shown, so they get no highlight.)
  await wake(page);
  const { counts, offsets } = await page.evaluate(async () => {
    const start = document.querySelector("[data-head] .line")!.firstChild!;
    const end = document.querySelectorAll("[data-window] [data-lines] button")[5];
    const sel = getSelection()!;
    const next = () => new Promise(requestAnimationFrame);
    const offsets = [];
    const counts = [];
    for (const target of [start, end, start]) {
      sel.setBaseAndExtent(end, end.childNodes.length, target, 0);
      await new Promise(resolve => document.addEventListener("selectionchange", resolve, { once: true }));
      await next();
      await next();
      const pieces = document.querySelectorAll<HTMLElement>(".sel-layer > span");
      counts.push(pieces.length);
      for (const piece of pieces) {
        const [x, y] = piece.style.translate.split(" ").map(parseFloat);
        const box = piece.getBoundingClientRect();
        // A new piece can grow about its vertical centre, always on its own line.
        const dx = box.left + scrollX - x;
        const dy = box.top + box.height / 2 + scrollY - y - piece.offsetHeight / 2;
        if (Math.abs(dx) > 2 || Math.abs(dy) > 2) offsets.push([dx, dy]);
      }
    }
    return { offsets, counts };
  });
  expect(counts[0]).toBeGreaterThan(counts[1]);
  expect(offsets).toEqual([]);
});

test("a selected title stays behind the player as the window scrolls into view", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/#app");
  await laidOut(page);
  await page.locator("[data-window] .np-text").evaluate(title => getSelection()!.selectAllChildren(title));
  await expect(page.locator(".sel-layer > span").first()).toBeVisible();
  const frames = await page.evaluate(async () => {
    const bar = document.querySelector("[data-window] .bar")!;
    const title = document.querySelector("[data-window] .np-title")!;
    const app = document.getElementById("app")!.getBoundingClientRect().top + scrollY;
    const frames = [];
    for (const p of [1, .73, .66, .5, .73, 1]) {
      scrollTo(0, Math.round(app - innerHeight * (1 - p)));
      await new Promise(requestAnimationFrame);
      await new Promise(requestAnimationFrame);
      const top = bar.getBoundingClientRect().top;
      const pieces = [...document.querySelectorAll(".sel-layer > span")];
      frames.push({ p, count: pieces.length, seen: title.getBoundingClientRect().top < innerHeight, overlap: pieces.some(el => el.getBoundingClientRect().bottom > top + 1) });
    }
    return frames;
  });
  expect(frames.filter(frame => frame.overlap)).toEqual([]);
  expect(frames[0].count).toBeGreaterThan(0);
  // Halfway the title is still under the screen's foot.
  expect(frames.map((frame) => frame.seen)).toEqual([true, true, true, false, true, true]);
  expect(frames.map((frame) => frame.count)).toEqual(frames.map((frame) => (frame.seen ? frames[0].count : 0)));
});

test("closing or minimising the app leaves no selection on the desktop", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/#app");
  await laidOut(page);
  const win = page.locator("[data-window]");
  const title = win.locator(".np-text");
  const pieces = page.locator(".sel-layer > span");
  for (const close of [true, false]) {
    await title.evaluate(el => getSelection()!.selectAllChildren(el));
    await expect(pieces.first()).toBeVisible();
    await win.getByRole("button", { name: close ? /^Close/ : /^Minimise/ }).click();
    if (close) await page.getByRole("dialog").getByRole("button", { name: "Close featherplay" }).click();
    await expect(win).toBeHidden();
    await expect(pieces).toHaveCount(0);
    await page.locator("[data-site-bar] [data-np]").click();
    await page.locator("#fly-song [data-show-window]").click();
    await expect(win).toBeVisible();
    await expect.poll(() => win.evaluate(el => el.getAnimations().length)).toBe(0);
    if (await title.evaluate(el => getSelection()!.containsNode(el, true))) {
      await expect(pieces.first()).toBeVisible();
      const bounds = (await title.boundingBox())!;
      const piece = (await pieces.first().boundingBox())!;
      expect(piece.y).toBeGreaterThanOrEqual(bounds.y - 4);
      expect(piece.y).toBeLessThan(bounds.y + bounds.height);
    }
  }
});

test("copying the selection still yields the text", async ({ page, context }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await page.goto("/");
  const { text } = await selectLede(page);
  await page.keyboard.press("Control+C");
  const copied = await page.evaluate(() => navigator.clipboard.readText());
  expect(copied.replace(/\s+/g, " ").trim()).toBe(text.replace(/\s+/g, " "));
});

test("text fields keep the native highlight", async ({ page }) => {
  await page.goto("/");
  // Chrome doesn't compute ::selection for form controls, so read the rule itself.
  const rule = await page.evaluate(() => {
    for (const sheet of document.styleSheets) {
      for (const r of sheet.cssRules) {
        if (r instanceof CSSStyleRule && /sel-drawn :is\(input, ?textarea\)(:where\(.*\))?::selection/.test(r.selectorText)) {
          return r.style.cssText;
        }
      }
    }
    return null;
  });
  expect(rule).toMatch(/--song/);
  expect(await page.locator("html").getAttribute("class")).toContain("sel-drawn");
});

test("a live selection follows changes to motion and contrast preferences", async ({ page }) => {
  await page.route("**/music/**", r => r.abort());
  await page.goto("/");
  const { lines } = await selectLede(page);
  const pieces = page.locator(".sel-layer > span");
  await expect(pieces).toHaveCount(lines);
  await page.emulateMedia({ reducedMotion: "reduce" });
  await expect(page.locator(".sel-layer")).toHaveCount(0);
  await pick(page, other.id);
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await expect(pieces).toHaveCount(lines);
  await expect(pieces.first()).toHaveCSS("--song", rgb(other.colour));
  await page.emulateMedia({ forcedColors: "active" });
  await expect(page.locator(".sel-layer")).toHaveCount(0);
  await expect(page.locator("html")).not.toHaveClass(/sel-drawn/);
});

test.describe("reduced motion", () => {
  test.use({ reducedMotion: "reduce" });
  test("the native soft wash stays, under the text's own colour", async ({ page }) => {
    await page.goto("/");
    const sel = await page.evaluate(() => {
      const p = document.querySelector("[data-stage] .col .t-lede")!;
      const s = getComputedStyle(p, "::selection");
      return { bg: s.backgroundColor, color: s.color, text: getComputedStyle(p).color, layer: !!document.querySelector(".sel-layer") };
    });
    expect(sel.layer).toBe(false);
    const alpha = sel.bg.match(/\/\s*([\d.]+)\)|rgba\([^)]*,\s*([\d.]+)\)/);
    expect(alpha, sel.bg).not.toBeNull();
    expect(Number(alpha![1] ?? alpha![2])).toBeLessThan(0.5);
    expect(Number(alpha![1] ?? alpha![2])).toBeGreaterThan(0.1);
    // The text keeps its own colour: no selection rule sets one. (Chrome's computed ::selection
    // colour can come from a sibling's shared style, while the text is drawn in its own.)
    const coloured = await page.evaluate(() =>
      [...document.styleSheets]
        .flatMap((s) => [...s.cssRules])
        .filter((r) => r instanceof CSSStyleRule && r.selectorText.includes("::selection") && r.style.color)
        .map((r) => (r as CSSStyleRule).selectorText),
    );
    expect(coloured).toEqual([]);
  });
  test("the native wash is the playing song's colour too", async ({ page }) => {
    await page.goto("/#app");
    const wash = () => page.evaluate(() => getComputedStyle(document.querySelector("[data-stage] .col .t-lede")!, "::selection").backgroundColor);
    const before = await wash();
    await pick(page, other.id);
    await expect.poll(wash).not.toBe(before);
  });
});

test("the pieces wear the playing song's colour, and ease to the next song's on the colour clock", async ({ page }) => {
  await page.route("**/music/**", (r) => r.abort());
  await page.goto("/");
  await selectLede(page);
  const layer = page.locator(".sel-layer").filter({ has: page.locator("span") });
  await expect(page.locator(".sel-layer > span").first()).toBeVisible();
  const song = () => layer.evaluate((el) => getComputedStyle(el).getPropertyValue("--song").trim());
  // The opening song's colour.
  expect(await song()).toBe(rgb(opening.colour));
  // On its way, by the one colour clock (900 ms), not at once. (Noted as it starts: it can be over
  // by the time it's asked for.)
  await layer.evaluate((el) => el.addEventListener("transitionrun", (e) => e.target === el && el.setAttribute("data-eased", `${el.getAttribute("data-eased") ?? ""} ${e.propertyName}`)));
  await pick(page, other.id);
  await expect(layer).toHaveAttribute("data-eased", /--song/);
  await expect.poll(song, { timeout: 3000 }).toBe(rgb(other.colour));
  // The pieces themselves are a wash of it.
  const bg = await page.locator(".sel-layer > span").first().evaluate((el) => getComputedStyle(el).backgroundColor);
  expect(bg).not.toMatch(/rgba\(0, 0, 0, 0\)|transparent/);
});

test("light ink is screened and dark ink multiplied, so the text keeps its colour on any surface", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "light" });
  await page.goto("/");
  // Dark ink on the paper desk.
  await selectLede(page);
  await expect(page.locator(".sel-layer[data-blend='multiply'] > span").first()).toBeVisible();
  await expect(page.locator(".sel-layer[data-blend='screen'] > span")).toHaveCount(0);
  // Dark lines on the lyric card's near-white field in the light theme...
  await selectIn(page, "[data-piece='lyrics'] [data-lc-lines]");
  await expect(page.locator(".sel-layer[data-blend='multiply'] > span").first()).toBeVisible();
  await expect(page.locator(".sel-layer[data-blend='screen'] > span")).toHaveCount(0);
  // ...and white ones on its deep field in the dark.
  await page.emulateMedia({ colorScheme: "dark" });
  // (The ink is read as the text is selected: on a slow PC the theme can still be fading then.)
  await expect(async () => {
    await selectIn(page, "[data-piece='lyrics'] [data-lc-lines]");
    await expect(page.locator(".sel-layer[data-blend='screen'] > span").first()).toBeVisible({ timeout: 600 });
  }).toPass({ timeout: 8000 });
  await expect(page.locator(".sel-layer[data-blend='multiply'] > span")).toHaveCount(0);
  for (const blend of ["multiply", "screen"]) {
    expect(await page.locator(`.sel-layer[data-blend='${blend}']`).evaluate((el) => getComputedStyle(el).mixBlendMode)).toBe(blend);
  }
});

test("over the bar and in what floats over the page (flyouts, the menu, the dialog) the native wash stays, and nothing is drawn", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator("[data-window]")).toHaveClass(/\bplaced\b/);
  // The drawn pieces lie under the bar, never over its glass.
  const z = await page.evaluate(() => [Number(getComputedStyle(document.querySelector(".sel-layer")!).zIndex), Number(getComputedStyle(document.querySelector("[data-site-bar]")!).zIndex)]);
  expect(z[0]).toBeLessThan(z[1]);
  await page.evaluate(() => document.getElementById("fly-song")!.showPopover());
  await selectIn(page, "#fly-song .fq-title");
  await page.waitForTimeout(200);
  await expect(page.locator(".sel-layer > span")).toHaveCount(0);
  const bg = await page.evaluate(() => getComputedStyle(document.querySelector("#fly-song .fq-title")!, "::selection").backgroundColor);
  expect(bg).not.toMatch(/rgba\(0, 0, 0, 0\)|transparent/);
});

test("a piece is never drawn where its text is clipped away (the lyric card's lines out of its window)", async ({ page }) => {
  await page.goto("/");
  await selectIn(page, "[data-piece='lyrics'] [data-lc-lines]");
  await expect(page.locator(".sel-layer > span").first()).toBeVisible();
  const view = (await page.locator("[data-piece='lyrics'] [data-lc-view]").boundingBox())!;
  for (const p of await page.locator(".sel-layer > span").all()) {
    const r = (await p.boundingBox())!;
    expect(r.y).toBeGreaterThanOrEqual(view.y - 3);
    expect(r.y + r.height).toBeLessThanOrEqual(view.y + view.height + 3);
  }
});

// The wash must show on light paper for every song, the palest included: the drawn piece's
// pixels against the paper just beside it.
test.describe("light", () => {
  test.use({ colorScheme: "light" });
  test("the selection's wash shows on the paper for the palest song too", async ({ page }) => {
    await page.route("**/music/**", (r) => r.abort());
    await page.goto("/");
    await laidOut(page);
    await pick(page, palest.id);
    await wears(page, palest.colour);
    await selectLede(page);
    await expect(page.locator(".sel-layer > span").first()).toBeVisible();
    await page.waitForTimeout(500);
    const piece = (await page.locator(".sel-layer > span").first().boundingBox())!;
    // A strip of the piece's lower edge (under the text's descenders) and one just above it.
    const lum = async (y: number) => {
      const shot = await page.screenshot({ clip: { x: piece.x + piece.width * 0.6, y, width: 40, height: 2 } });
      return page.evaluate(async (b64) => {
        const img = new Image();
        img.src = "data:image/png;base64," + b64;
        await img.decode();
        const c = new OffscreenCanvas(img.width, img.height).getContext("2d")!;
        c.drawImage(img, 0, 0);
        const d = c.getImageData(0, 0, img.width, img.height).data;
        let s = 0;
        for (let i = 0; i < d.length; i += 4) s += 0.2126 * d[i] + 0.7152 * d[i + 1] + 0.0722 * d[i + 2];
        return s / (d.length / 4);
      }, shot.toString("base64"));
    };
    const inside = await lum(piece.y + piece.height - 4);
    const outside = await lum(piece.y - 6);
    expect(outside - inside).toBeGreaterThan(22);
  });
});
