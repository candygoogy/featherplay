import { expect, test, type Page } from "./test";
import { faded, rests, wake, wears, withoutLyrics } from "./helpers";
import { textContrast } from "./contrast";
import { set, songs } from "../src/data/songs";
import { albumLine, formatTime } from "../src/demo/player";
import { aimLine, esc, field, lineName, lineText, nearLine, opening, rgb, srgb, startLine } from "./set";

// The whole app: at a size where the first screen shows the wide layout (at 1280 x 720 it is
// the app's narrow one).
test.use({ viewport: { width: 1920, height: 1200 } });

const replica = (page: Page) => page.locator("[data-replica]").first();

// The songs are the built set's: the one every player starts on, the one after it, one between
// with a colour of its own, and the last (the list's end, without lyrics here).
const second = songs[songs.indexOf(opening) + 1];
const mid = songs[3];
const last = songs.at(-1)!;
/** The last song made a song without lyrics, if the set gives it some. Call before goto. */
const lastWithoutLyrics = (page: Page) => (last.lyrics.length ? withoutLyrics(page, last.id) : Promise.resolve());

/** The song's colour on the page: on its colour roots (the bar always), src/demo/glow.ts. */
async function rootGlow(page: Page) {
  return page.evaluate(() => getComputedStyle(document.querySelector("[data-site-bar]")!).getPropertyValue("--song").trim());
}

test("the replica is a labelled demo with a text summary", async ({ page }) => {
  await page.goto("/#app");
  const r = replica(page);
  await expect(r).toHaveAttribute("role", "group");
  await expect(r).toHaveAttribute("aria-label", "featherplay demo");
  const describedBy = await r.getAttribute("aria-describedby");
  expect(describedBy).toBeTruthy();
  await expect(page.locator(`#${describedBy}`)).toContainText(/demo/i);
});

test("clicking a Home card plays it and the glow takes its colour", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);

  const r = replica(page);
  // The hero starts on Now playing: Back goes Home.
  await r.getByRole("button", { name: "Back", exact: true }).click();
  await expect(r.getByRole("button", { name: "Home", exact: true })).toHaveAttribute("aria-current", "page");
  await r.locator(".cards").getByRole("button", { name: `Play ${mid.title}` }).click();
  await expect(r.locator("[data-bar-title]")).toHaveText(mid.title);
  await expect(r.getByRole("button", { name: "Pause" }).first()).toBeVisible();
  await expect.poll(() => rootGlow(page)).toMatch(new RegExp(`^(${mid.colour}|${esc(rgb(mid.colour))})$`, "i"));
});

test("Home's first row: the card beside the Shortcuts, no label on its art, and what comes next on it", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);

  const r = replica(page);
  // Both buttons are in view. Scrolling on a click retry can fold the demo away.
  await r.getByRole("button", { name: "Back", exact: true }).click({ scroll: "none" });
  // The card and tiles rise together. Measure them in the same frame.
  const row = () =>
    r.locator(".home-top").evaluate((el) => {
      const card = el.querySelector(".band")!.getBoundingClientRect();
      const tiles = el.querySelector(".shortcuts")!.getBoundingClientRect();
      return tiles.left > card.right && Math.abs(tiles.top - card.top) < 1;
    });
  await expect.poll(row).toBe(true);
  // No "Playing" or "Paused" on the art (the app dropped it in 0.6.1): paused shows through Resume.
  await expect(r.locator(".band-art")).toHaveText("");
  await expect(r.locator(".band-resume")).toBeVisible();
  // The three songs after this one, and how many there are.
  await expect(r.locator("[data-band-rows] .t")).toHaveText(songs.slice(1, 4).map((s) => s.title));
  await expect(r.locator("[data-band-all]")).toHaveText(`Show all ${songs.length - 1}`);
  // Both in one frame: the page can still be moving between two reads.
  const apart = () =>
    r.locator(".band").evaluate((el) => {
      const top = (part: string) => el.querySelector(part)!.getBoundingClientRect().top;
      return Math.abs(top("[data-band-all]") - top(".band-from"));
    });
  await expect.poll(apart).toBeLessThan(0.5);
  // Every shortcut shows: Liked songs, the playlists and an album (then the app's hint to pin).
  await expect(r.locator(".shortcuts > li:not(.sc-pin):visible")).toHaveCount(1 + set.playlists.length + 1);
  // Playing: the same button pauses.
  await expect(r.locator(".band-resume")).toHaveAccessibleName("Resume");
  await r.locator(".band-resume").click({ scroll: "none" });
  await expect(r).toHaveAttribute("data-playing", "true");
  await expect(r.locator(".band-resume")).toHaveAccessibleName("Pause");
});

test("the lyrics view highlights the current line and clicking a line seeks to it", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);

  const r = replica(page);
  const lyrics = r.locator("[data-lyrics]");
  await expect(lyrics).toBeVisible();
  const current = lyrics.locator('[aria-current="true"]');
  await expect(current).toHaveCount(1);
  const { line } = aimLine();
  const target = lyrics.getByRole("button", { name: lineName(line) });
  await target.click();
  await expect(target).toHaveAttribute("aria-current", "true");
  await expect(r.locator("[data-bar-time]")).toHaveText(formatTime(line.atMs));
});

test('a song without lyrics keeps the cover view, and the pill says "No lyrics"', async ({ page }) => {
  await lastWithoutLyrics(page);
  await page.goto("/#app");
  await wake(page);

  const r = replica(page);
  await r.getByRole("button", { name: new RegExp(`^Play ${esc(last.title)}`) }).first().click();
  await expect(r.locator("[data-bar-title]")).toHaveText(last.title);
  await expect(r.locator(".lyrics-pill")).toHaveAccessibleName("No lyrics");
  await expect(r.locator("[data-lyrics]")).toBeHidden();
  await expect(r.locator("[data-np-artist]")).toHaveText(last.artist);
  // Its album and year under the artist; no line for a track without an album.
  const album = (song: typeof last) =>
    song.album ? expect(r.locator("[data-np-album]")).toHaveText(albumLine(song)) : expect(r.locator("[data-np-album]")).toBeHidden();
  await album(last);
  // Never pressed, and no note until the visitor presses it.
  const mic = r.locator(".bar [data-lyrics-toggle]");
  await expect(r.locator(".lyrics-pill")).toHaveAttribute("aria-pressed", "false");
  await expect(mic).toHaveAttribute("aria-pressed", "false");
  await expect(r.locator("[data-lyrics-tip]")).toHaveText("No lyrics");
  const note = r.locator("[data-no-lyrics]");
  await expect(note).toBeHidden();
  await r.locator(".lyrics-pill").click();
  await expect(note).toHaveText("No lyrics for this song");
  await expect(r.locator("[data-lyrics]")).toBeHidden();
  // A song with lyrics (Next, from the list's last song, goes back to its first): the note
  // goes, and the lines show (the view stayed on lyrics).
  await r.locator('.bar [data-act="next"]').click();
  await expect(r.locator("[data-bar-title]")).toHaveText(songs[0].title);
  await expect(note).toBeHidden();
  await expect(r.locator("[data-lyrics]")).toBeVisible();
  // Its album, with the year, under the artist ("album · year").
  await album(songs[0]);
});

test("the side panel's Lyrics tab follows the song beside the cover, and steps aside for the full view", async ({ page }) => {
  test.skip(!startLine, "the players start before the opening song's first line");
  await lastWithoutLyrics(page);
  await page.goto("/#app");
  await wake(page);

  const r = replica(page);
  const tab = r.getByRole("tab", { name: "Lyrics" });
  // The full lyrics view shows the lines: no Lyrics tab beside them.
  await expect(tab).toBeHidden();
  await r.locator(".lyrics-pill").click();
  await expect(r.locator(".tabs").getByRole("tab")).toHaveText(["Up next", "Lyrics", "Comments", "Related"]);
  await tab.click();
  await expect(tab).toHaveAttribute("aria-selected", "true");
  const side = r.locator("[data-side-lyrics]");
  await expect(side).toBeVisible();
  await expect(side.locator('.line[aria-current="true"]')).toHaveText(lineText(startLine!));
  // A line there seeks too: one just after the start, which the panel shows whatever the
  // fonts (a line further on can sit below its clipped edge), found by its time.
  const { line } = nearLine();
  await side.locator(`.line[data-at="${line.atMs}"]`).click();
  await expect(r.locator("[data-bar-time]")).toHaveText(formatTime(line.atMs));
  // The lines follow: the song's last line, sung, is moved up into the card.
  const end = Math.min(opening.lyrics.at(-1)!.atMs + 1000, opening.durationMs - 1);
  await r.locator("[data-seek]").evaluate((el: HTMLInputElement, end) => {
    el.value = String(end);
    el.dispatchEvent(new Event("input", { bubbles: true }));
  }, end);
  const lastLine = side.locator(".line").last();
  await expect(lastLine).toHaveAttribute("aria-current", "true");
  await expect
    .poll(async () => {
      const shift = await side
        .locator("[data-side-lines]")
        .evaluate((list) => -new DOMMatrixReadOnly(getComputedStyle(list).transform).m42);
      const [box, line] = await Promise.all([side.boundingBox(), lastLine.boundingBox()]);
      return shift > 0 && !!box && !!line && line.y >= box.y && line.y + line.height <= box.y + box.height;
    })
    .toBe(true);
  // Back to the full view: Up next takes the tab's place; the tab comes back after.
  await r.locator(".lyrics-pill").click();
  await expect(tab).toBeHidden();
  await expect(r.getByRole("tab", { name: "Up next" })).toHaveAttribute("aria-selected", "true");
  await r.locator(".lyrics-pill").click();
  await expect(tab).toHaveAttribute("aria-selected", "true");
  // A song without lyrics: the tab says so.
  await r.locator('.bar [data-act="previous"]').click();
  await r.locator('.bar [data-act="previous"]').click();
  await expect(r.locator("[data-bar-title]")).toHaveText(last.title);
  await expect(r.locator(".side-none")).toContainText("No lyrics for this song");
  await expect(side).toBeHidden();
});

test("when a song advances, focus leaves its hidden row and the other window catches up", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  const r = replica(page);
  const next = r.locator('[data-tab-panel="next"]');
  await next.locator('[data-row][aria-current="true"]').focus();
  // Advance without moving focus to Next, as at the end of a song.
  await r.locator('.bar [data-act="next"]').evaluate((button: HTMLButtonElement) => button.click());
  await expect(next.getByRole("button", { name: "Clear" })).toBeFocused();
  await expect(page.locator("[data-announce]")).toHaveText(`Playing ${second.title} by ${second.artist}`);

  const other = page.locator("[data-yours-window]");
  await other.scrollIntoViewIfNeeded();
  await expect(other.locator("[data-bar-title]")).toHaveText(second.title);
  await expect(other.locator("[data-lines] .line")).toHaveText(second.lyrics.map(lineText));
});

test("Up next pins the song playing over the songs after it, and Clear leaves nothing up next", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);

  const r = replica(page);
  const next = r.locator('[data-tab-panel="next"]');
  const rows = next.locator("[data-row]");
  await r.locator('.bar [data-act="next"]').click();
  await expect(r.locator("[data-bar-title]")).toHaveText(second.title);
  // The opening song is behind it now: the one playing, then every song after it.
  await expect(rows.filter({ visible: true })).toHaveCount(songs.length - 1);
  await expect(rows.filter({ visible: true }).first()).toHaveAttribute("aria-current", "true");
  const clear = next.getByRole("button", { name: "Clear" });
  await clear.click();
  await expect(rows.filter({ visible: true })).toHaveCount(1);
  await expect(next.getByText("Nothing up next")).toBeVisible();
  await expect(clear).toHaveAttribute("aria-disabled", "true");
  // A song from the demo's list queues all of it again.
  await r.getByRole("button", { name: "Back", exact: true }).click();
  await r.locator(".cards").getByRole("button", { name: `Play ${songs[4].title}` }).first().click();
  await r.locator('.bar [data-act="queue"]').click();
  await expect(rows.filter({ visible: true })).toHaveCount(songs.length - 4);
  await expect(clear).toHaveAttribute("aria-disabled", "false");
});

test("on Now playing, Up next hides and shows the side panel, and Playing from opens it", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);

  const r = replica(page);
  const upNext = r.locator('.bar [data-act="queue"]');
  const panel = r.locator("[data-queue]");
  await expect(panel).toBeVisible();
  await upNext.click();
  await expect(panel).toBeHidden();
  await expect(upNext).toHaveAttribute("aria-pressed", "false");
  // Still on Now playing, the stage across the window.
  await expect(r).toHaveAttribute("data-view", "lyrics");
  await upNext.click();
  await expect(panel).toBeVisible();
  await expect(upNext).toHaveAttribute("aria-pressed", "true");
  // Playing from, on Home's card, opens the panel on Up next, from Related and with the panel hidden.
  await r.getByRole("tab", { name: "Related" }).click();
  await upNext.click();
  await expect(panel).toBeHidden();
  await r.locator(".back").press("Enter");
  await r.getByRole("button", { name: `Playing from ${set.source}` }).click();
  await expect(panel).toBeVisible();
  await expect(r.getByRole("tab", { name: "Up next" })).toHaveAttribute("aria-selected", "true");
});

// (The narrowest page whose app has its own bar: a phone's switch opens the sheet instead.)
test("the compact queue opens on its active tab and Escape returns to its opener", async ({ page }) => {
  await page.setViewportSize({ width: 762, height: 844 });
  await page.goto("/#app");
  await wake(page);
  const r = replica(page);
  const button = r.locator(".queue-btn");
  const panel = r.locator("[data-queue]");
  const next = panel.getByRole("tab", { name: "Up next" });
  const related = panel.getByRole("tab", { name: "Related" });
  await expect(panel).toBeHidden();
  await expect(button).toHaveAttribute("aria-pressed", "false");
  await button.press("Enter");
  await expect(next).toBeFocused();
  await expect(panel.getByRole("tab")).toHaveText(["Up next", "Comments", "Related"]);
  await page.keyboard.press("ArrowRight");
  await expect(panel.getByRole("tab", { name: "Comments" })).toBeFocused();
  await expect(panel.getByRole("tabpanel", { name: "Comments" })).toBeVisible();
  await page.keyboard.press("Home");
  await expect(next).toBeFocused();
  await expect(button).toHaveAttribute("aria-pressed", "true");
  await page.keyboard.press("ArrowLeft");
  await expect(related).toBeFocused();
  await expect(next).toHaveAttribute("tabindex", "-1");
  await expect(panel.getByRole("tabpanel", { name: "Related" })).toBeVisible();
  await page.keyboard.press("Tab");
  await expect(panel.locator("[data-related-list] .row").first()).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(related).toBeFocused();
  await page.keyboard.press("ArrowRight");
  await expect(next).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(panel.getByRole("button", { name: "Clear" })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(panel).toBeHidden();
  await expect(button).toBeFocused();
  await expect(button).toHaveAttribute("aria-pressed", "false");
});

test("the compact queue gives way to another page and to a second search", async ({ page }) => {
  await page.setViewportSize({ width: 762, height: 844 });
  await page.goto("/#app");
  await wake(page);
  const r = replica(page);
  const button = r.locator(".queue-btn");
  const field = r.locator("[data-search-input]");
  await button.press("Enter");
  // Back takes its own button away: the focus goes on to one that shows.
  await r.locator(".back").press("Enter");
  await expect(field).toBeFocused();
  await field.fill("light");
  await field.press("Enter");
  await button.press("Enter");
  await expect(r).toHaveAttribute("data-sheet", "true");
  await field.fill("piano");
  await field.press("Enter");
  await expect(r).not.toHaveAttribute("data-sheet", "true");
  expect(await r.locator('[data-pane="search"]').evaluate((el: HTMLElement) => el.inert)).toBe(false);
});

test("emptying the search field takes its result away", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  const r = replica(page);
  const field = r.locator("[data-search-input]");
  const found = r.locator("[data-search-result] > *");
  await r.locator(".back").press("Enter");
  await field.fill("light");
  await field.press("Enter");
  await expect(found).toHaveCount(1);
  await field.fill("");
  await expect(found).toHaveCount(0);
});

test("the queue opens at a width between two pixels, and is there in the frame the app is resized", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  const r = replica(page);
  // Half of a 1,903 px screen: the styles lay it out as under 952.
  await r.evaluate((el) => (el.style.width = "951.5px"));
  await expect(r.locator("[data-queue]")).toBeHidden();
  await r.locator(".queue-btn").evaluate((el: HTMLElement) => el.click());
  await expect(r.locator("[data-queue]")).toBeVisible();
  const width = await r.evaluate((el) => {
    el.style.width = "";
    el.dispatchEvent(new Event("fp-resized"));
    return el.querySelector<HTMLElement>("[data-queue]")!.offsetWidth;
  });
  expect(width).toBeGreaterThan(300);
});

test("the compact queue leaves the wide panel preference alone across resizes", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  const r = replica(page);
  const button = r.locator(".queue-btn");
  const panel = r.locator("[data-queue]");
  await button.click();
  await expect(panel).toBeHidden();
  await page.setViewportSize({ width: 762, height: 844 });
  await expect.poll(() => r.evaluate((el) => el.clientWidth)).toBeLessThan(952);
  await button.click();
  await expect(panel).toBeVisible();
  await page.setViewportSize({ width: 1920, height: 1200 });
  await expect.poll(() => r.evaluate((el) => el.clientWidth)).toBeGreaterThan(952);
  await expect(panel).toBeHidden();
  await expect(button).toHaveAttribute("aria-pressed", "false");
  await page.setViewportSize({ width: 762, height: 844 });
  await expect.poll(() => r.evaluate((el) => el.clientWidth)).toBeLessThan(952);
  await expect(panel).toBeHidden();
});

test("the play button pauses and plays, and time moves only while playing", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);

  const r = replica(page);
  const time = r.locator("[data-bar-time]");
  const before = await time.textContent();
  await r.getByRole("button", { name: "Play", exact: true }).first().click();
  await expect(time).not.toHaveText(before!, { timeout: 3000 });
  await r.getByRole("button", { name: "Pause", exact: true }).first().click();
  const paused = await time.textContent();
  await page.waitForTimeout(1500);
  await expect(time).toHaveText(paused!);
});

test("Tab reaches every control in the replica and leaves it", async ({ page }) => {
  await page.goto("/#app");
  // (Until the window is placed the app takes no focus.)
  await wake(page);
  const r = replica(page);
  const controls = await r.evaluate((root) =>
    [...root.querySelectorAll<HTMLElement>("button, summary, a[href], input, [tabindex]")]
      .filter((el) => el.tabIndex >= 0 && el.offsetParent !== null && el.checkVisibility() && !el.closest("[inert]"))
      .map((el) => el.dataset.testKey ?? (el.getAttribute("aria-label") || el.textContent?.trim() || el.tagName)),
  );
  expect(controls.length).toBeGreaterThan(10);

  await page.locator("[data-before-replica]").focus();
  const seen: string[] = [];
  let left = false;
  for (let i = 0; i < 200; i++) {
    await page.keyboard.press("Tab");
    const where = await page.evaluate(() => {
      const el = document.activeElement as HTMLElement | null;
      const inside = !!el?.closest("[data-replica]");
      return {
        inside,
        key: el ? (el.dataset.testKey ?? (el.getAttribute("aria-label") || el.textContent?.trim() || el.tagName)) : "",
        // The ring is on the control, or on the field or rail that wraps it.
        ring: (() => {
          for (let n: HTMLElement | null = el, k = 0; n && k < 3; n = n.parentElement, k++) {
            const cs = getComputedStyle(n);
            if (cs.outlineStyle !== "none" && n.matches(":focus-visible, :focus-within")) return true;
            if (n.matches(":focus-within") && cs.boxShadow.includes("inset") && n.classList.contains("field")) return true;
          }
          return false;
        })(),
      };
    });
    if (where.inside) {
      expect(where.ring, `focus is visible on ${where.key}`).toBe(true);
      seen.push(where.key);
    } else if (seen.length) {
      left = true;
      break;
    }
  }
  expect(left, "focus leaves the replica").toBe(true);
  expect(new Set(seen)).toEqual(new Set(controls));
});

test.describe("without JavaScript", () => {
  test.use({ javaScriptEnabled: false });
  test("the replica shows a static featherplay frame", async ({ page }) => {
    await page.goto("/#app");
    const r = replica(page);
    await expect(r).toBeVisible();
    await expect(r.locator("[data-bar-title]")).toHaveText(opening.title);
    await expect(r.locator("[data-lyrics]")).toBeVisible();
  });
});

/** The list's shift, and where the app's rule puts it: the current line's centre a third of
 *  the way down the panel, within [0, the list's range] (pages/lyrics.slint); the top before the first. */
const placement = (page: Page) =>
  replica(page)
    .locator("[data-lines]")
    .evaluate((list: HTMLOListElement) => {
      const view = list.parentElement!.clientHeight;
      const li = list.querySelector('[aria-current="true"]')?.parentElement;
      if (!li) return { shift: -new DOMMatrixReadOnly(getComputedStyle(list).transform).m42, rule: 0 };
      const top = li.offsetParent === list ? li.offsetTop : li.offsetTop - list.offsetTop;
      const rule = Math.min(Math.max(0, top + li.offsetHeight / 2 - view / 3), Math.max(0, list.offsetHeight - view));
      return { shift: -new DOMMatrixReadOnly(getComputedStyle(list).transform).m42, rule };
    });

test("on load, and on a new song, the lines are placed at once, not glided in from the top", async ({ page }) => {
  // What is written on the list as it's placed, and any glide it starts, from the first frame on.
  await page.addInitScript(() => {
    const w = window as unknown as { placed: string[]; glided: string[] };
    [w.placed, w.glided] = [[], []];
    const list = "[data-window] [data-replica] [data-lines]";
    new MutationObserver((all) => {
      for (const m of all) if ((m.target as Element).matches(list)) w.placed.push((m.target as HTMLElement).style.transition);
    }).observe(document, { subtree: true, attributeFilter: ["style"] });
    addEventListener("transitionrun", (e) => (e.target as Element).matches?.(list) && w.glided.push(e.propertyName), true);
  });
  await page.goto("/#app");
  // The first placement (a frame or more after the load) is instant: no transition on the list,
  // already at the current line.
  await expect.poll(() => page.evaluate(() => (window as unknown as { placed: string[] }).placed[0])).toBe("none");
  const p = await placement(page);
  expect(p.shift).toBeCloseTo(p.rule, 0);
  const glided = () => page.evaluate(() => (window as unknown as { glided: string[] }).glided);
  expect(await glided()).toEqual([]);
  // Another song, asked for from this one's end: its lines are at their own place at once, not on their way up
  // from there.
  await wake(page);
  const other = songs.find((s) => s !== opening && s.lyrics.length > 12)!;
  await replica(page).locator("[data-lines] .line").last().evaluate((b: HTMLElement) => b.click());
  await expect.poll(async () => (await placement(page)).shift).toBeGreaterThan(20);
  await page.waitForTimeout(600);
  await page.evaluate(() => ((window as unknown as { glided: string[] }).glided = []));
  await page.evaluate((id) => document.querySelector<HTMLElement>(`#fly-song [data-song="${id}"]`)!.click(), other.id);
  await expect(replica(page)).toHaveAttribute("data-song", other.id);
  await expect.poll(async () => { const q = await placement(page); return Math.abs(q.shift - q.rule); }).toBeLessThan(1);
  await page.waitForTimeout(200);
  expect(await glided()).toEqual([]);
});

test("without script the window is a still of the app with the line being sung in view", async ({ browser }) => {
  const still = await browser.newContext({ javaScriptEnabled: false, viewport: { width: 1440, height: 900 } });
  const bare = await still.newPage();
  await bare.goto("/");
  const r = bare.locator("[data-window] [data-replica]");
  const panel = (await r.locator("[data-lyrics]").boundingBox())!;
  const line = (await r.locator("[data-lines] .line[data-state='current']").boundingBox())!;
  expect(line.y).toBeGreaterThanOrEqual(panel.y);
  expect(line.y + line.height).toBeLessThanOrEqual(panel.y + panel.height);
  await still.close();
});

test.describe("the lines start at the top, as in the app", () => {
  // A screen where the window is the app's whole 1440 x 852 layout, scaled.
  test.use({ reducedMotion: "reduce", viewport: { width: 1920, height: 1200 } });

  /** Measures in the replica's own pixels (the hero draws it scaled on the laptop). */
  const measure = (page: Page) =>
    replica(page).evaluate((r: HTMLElement) => {
      const scale = r.getBoundingClientRect().height / r.offsetHeight;
      const panel = r.querySelector("[data-lyrics]")!.getBoundingClientRect();
      // The line's own box (its hover tile), as the app's LyricLine rectangle.
      const line = r.querySelector<HTMLElement>("[data-lines] .line")!.getBoundingClientRect();
      return { lineTop: (line.top - panel.top) / scale };
    });

  test("at a song's start the first line sits 24 px below the panel's top edge", async ({ page }) => {
    await page.goto("/#app");
    await wake(page);

    await replica(page).locator("[data-lines] .line").first().evaluate((b: HTMLElement) => b.click());
    // The lines move to the start on the next frames; a busy machine takes longer than 100 ms.
    await expect.poll(async () => Math.abs((await measure(page)).lineTop - 24)).toBeLessThan(2);
  });

  test("mid-song the line playing is held a third of the way down; at the end the list stops at its end", async ({ page }) => {
    await page.goto("/#app");
    await wake(page);

    const lines = replica(page).locator("[data-lines] .line");
    // The lines move on the next frames; a busy machine takes longer than 100 ms.
    await lines.nth(7).evaluate((b: HTMLElement) => b.click());
    const middle = () => replica(page)
      .locator("[data-lines]")
      .evaluate((list: HTMLOListElement) => {
        const view = list.parentElement!.clientHeight;
        const li = list.querySelector('[aria-current="true"]')!.parentElement as HTMLElement;
        const shift = -new DOMMatrixReadOnly(getComputedStyle(list).transform).m42;
        const top = li.offsetParent === list ? li.offsetTop : li.offsetTop - list.offsetTop;
        return { shift, centre: top + li.offsetHeight / 2 - shift, view };
      });
    await expect.poll(async () => (await middle()).shift).toBeGreaterThan(0);
    await expect.poll(async () => { const mid = await middle(); return Math.abs(mid.centre - mid.view / 3); }).toBeLessThan(2);

    await lines.last().evaluate((b: HTMLElement) => b.click());
    const end = () => replica(page)
      .locator("[data-lines]")
      .evaluate((list: HTMLOListElement) => ({
        shift: -new DOMMatrixReadOnly(getComputedStyle(list).transform).m42,
        range: Math.max(0, list.offsetHeight - list.parentElement!.clientHeight),
      }));
    // The last line would sit higher than a third; the list stops at its end instead.
    expect((await end()).range).toBeGreaterThan(0);
    await expect.poll(async () => { const e = await end(); return Math.abs(e.shift - e.range); }).toBeLessThan(1);
  });

  test("the lyrics view beside Up next has a centred 320 px sleeve, its credits and 544 px of lyrics", async ({ page }) => {
    await page.goto("/#app");
    await wake(page);

    await replica(page).locator("[data-lines] .line").first().evaluate((b: HTMLElement) => b.click());
    await page.waitForTimeout(100);
    const m = await replica(page).evaluate((r: HTMLElement) => {
      const scale = r.getBoundingClientRect().height / r.offsetHeight;
      const stage = r.querySelector(".stage")!.getBoundingClientRect();
      const rel = (el: Element) => {
        const b = el.getBoundingClientRect();
        return { x: (b.x - stage.x) / scale, y: (b.y - stage.y) / scale, w: b.width / scale, h: b.height / scale };
      };
      const lines = [...r.querySelectorAll("[data-lines] .line")];
      const tops = lines.map((l) => rel(l).y);
      // Only count the first row of each lyric in the baseline step.
      const heights = lines.map((l) => rel(l.querySelector(".jp")!).h);
      const single = Math.min(...heights);
      // A line's romanization is a row of its own under it (base.css .ro): taken off the step.
      const ro = lines.map((l) => {
        const el = l.querySelector(".ro");
        return el ? rel(el).h + parseFloat(getComputedStyle(el).marginTop) : 0;
      });
      return {
        steps: tops.slice(1).map((t, i) => t - tops[i] - ro[i] - (heights[i] - single)),
        cover: rel(r.querySelector(".np-cover")!),
        title: rel(r.querySelector(".np-title")!),
        width: rel(r.querySelector("[data-lyrics]")!).w - 24,
        text: rel(r.querySelector("[data-lines] .line")!).x + 12,
      };
    });
    for (const s of m.steps) expect(s).toBeCloseTo(48, 0);
    for (const [k, v] of Object.entries({ x: 72, y: 151, w: 320, h: 320 })) expect(m.cover[k as keyof typeof m.cover]).toBeCloseTo(v, 1);
    // 20 px under the cover, wrapping in its width.
    expect(m.title.y).toBeCloseTo(151 + 320 + 20, 0);
    expect(m.title.w).toBeCloseTo(320, 0);
    if (opening.album) await expect(replica(page).locator("[data-np-album]")).toBeVisible();
    expect(m.text).toBeCloseTo(72 + 320 + 64, 0);
    expect(m.width).toBeCloseTo(544, 0);
  });

  test("with the side panel hidden the lyrics view is the app's at 1440 px: the 346 px cover, 28 px lines every 56 px (and their romanization rows)", async ({ page }) => {
    await page.goto("/#app");
    await wake(page);

    await replica(page).locator('.bar [data-act="queue"]').click();
    await page.waitForTimeout(100);
    const m = await replica(page).evaluate((r: HTMLElement) => {
      const scale = r.getBoundingClientRect().height / r.offsetHeight;
      const stage = r.querySelector(".stage")!.getBoundingClientRect();
      const rel = (el: Element) => {
        const b = el.getBoundingClientRect();
        return { x: (b.x - stage.x) / scale, y: (b.y - stage.y) / scale, w: b.width / scale, h: b.height / scale };
      };
      const lines = [...r.querySelectorAll("[data-lines] .line")];
      const tops = lines.map((l) => rel(l).y);
      // Only count the first row of each lyric in the baseline step.
      const heights = lines.map((l) => rel(l.querySelector(".jp")!).h);
      const single = Math.min(...heights);
      // A line's romanization is a row of its own under it (base.css .ro): taken off the step.
      const ro = lines.map((l) => {
        const el = l.querySelector(".ro");
        return el ? rel(el).h + parseFloat(getComputedStyle(el).marginTop) : 0;
      });
      return {
        steps: tops.slice(1).map((t, i) => t - tops[i] - ro[i] - (heights[i] - single)),
        cover: rel(r.querySelector(".np-cover")!),
        text: rel(r.querySelector("[data-lines] .line")!).x + 12,
      };
    });
    for (const s of m.steps) expect(s).toBeCloseTo(56, 0);
    for (const [k, v] of Object.entries({ x: 259.2, y: 138.2, w: 345.6, h: 345.6 })) expect(m.cover[k as keyof typeof m.cover]).toBeCloseTo(v, 1);
    expect(m.text).toBeCloseTo(259.2 + 345.6 + 64, 0);
  });

  test("on a wide screen Up next fits in the margin without moving the sleeve or lyrics", async ({ page }) => {
    await page.setViewportSize({ width: 2560, height: 1280 });
    await page.goto("/#app");
    await wake(page);
    const r = replica(page);
    await r.getByRole("button", { name: /^Maximise/ }).click();
    await expect.poll(() => r.evaluate((el) => el.clientWidth)).toBe(2560);
    const positions = () => r.locator(".np-cover, [data-lyrics]").evaluateAll((els) => els.map((el) => el.getBoundingClientRect().x));
    const open = await positions();
    await r.locator('.bar [data-act="queue"]').click();
    await expect(r.locator("[data-queue]")).toBeHidden();
    expect(await positions()).toEqual(open);
  });

  test("on a phone the song's words fill their column and stay clear of the lyrics", async ({ page }) => {
    await page.setViewportSize({ width: 320, height: 640 });
    await page.goto("/#app");
    await wake(page);
    const r = replica(page);
    // (The player comes first there: the words are the switch's third choice.)
    await page.locator("#after-app label", { hasText: "Lyrics" }).click();
    await expect(r).toHaveAttribute("data-view", "lyrics");
    await expect.poll(() => r.evaluate((el) => el.getAnimations({ subtree: true }).filter((a) => a.playState === "running" && a.effect?.getComputedTiming().iterations === 1).length)).toBe(0);
    const credits = (await r.locator(".np-text").boundingBox())!;
    const lastCredit = (await r.locator(opening.album ? ".np-album" : ".np-artist").boundingBox())!;
    const lines = (await r.locator("[data-lyrics]").boundingBox())!;
    expect(lastCredit.y + lastCredit.height).toBeLessThan(lines.y);
    expect((await r.locator(".np-title").boundingBox())!.width).toBeCloseTo(credits.width, 0);
  });

  test("the lines fade over the app's 24 px at the panel's edges", async ({ page }) => {
    await page.goto("/#app");
    const mask = await replica(page).locator("[data-lyrics]").evaluate((el) => getComputedStyle(el).maskImage);
    expect(mask).toMatch(/\b24px\b.*calc\(100% - 24px\)/);
  });
});

// The replica doesn't take the app's keys (its Ctrl+L is named in the tooltip only), so Space
// is named the same way: in the play button's tooltip, as the app's shortcut.
test("the play button's tooltip names its shortcut, Space, as the app's", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);

  const r = replica(page);
  const play = r.locator(".bar [data-act='toggle']");
  const tip = r.locator(".bar .fp-tipped:has([data-act='toggle']) > .fp-tip");
  await expect(tip).toContainText("Space");
  await expect(tip).toContainText("Play");
  await play.hover();
  await expect(tip).toHaveCSS("opacity", "1");
  await play.click();
  await expect(tip).toContainText("Pause");
  // Only a name: the shortcut itself stays the page's (Space scrolls it).
  await expect(tip).toHaveAttribute("aria-hidden", "true");
});

test("focusing a line out of view brings it into view by moving the lines, not by scrolling the box", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/#app");
  await wake(page);

  const r = replica(page);
  const panel = r.locator("[data-lyrics]");
  // At the app's pitch the whole song fits the panel from its start, so the song at its end:
  // the list scrolled to its end, the first lines above the top edge.
  await panel.locator(".line").last().evaluate((b: HTMLElement) => b.click());
  const first = panel.locator(".line").first();
  /** How far the first line reaches past the panel, at its top or its foot. */
  const out = async () => {
    const [p, l] = await Promise.all([panel.boundingBox(), first.boundingBox()]);
    return Math.max(p!.y - l!.y, l!.y + l!.height - p!.y - p!.height);
  };
  await expect.poll(out).toBeGreaterThan(0);
  await first.focus();
  await expect.poll(out).toBeLessThanOrEqual(0);
  await page.waitForTimeout(600);
  expect(await out()).toBeLessThanOrEqual(0);
  expect(await panel.evaluate((el) => el.scrollTop)).toBe(0);
});

for (const scheme of ["dark", "light"] as const) {
  test(`Now playing's field resolves to the song's own light in the ${scheme} theme`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: scheme });
    await page.goto("/#app");
    const wash = replica(page).locator(".stage-wash").first();
    const image = await wash.evaluate((el) => getComputedStyle(el).backgroundImage);
    expect(image).toContain("linear-gradient");
    // The opening song's light over its head and foot (fields.css): deep in dark, pale in light.
    for (const part of ["glow", "head", "foot"])
      expect(image, part).toContain(srgb(field(opening.id, `--${scheme === "dark" ? "fd" : "fl"}-${part}`)));
  });
}

/** WCAG contrast of two opaque colours, red, green and blue from 0 to 255. */
function contrast(a: number[], b: number[]) {
  const lum = (c: number[]) => {
    const [r, g, bl] = c.map((v) => {
      const s = v / 255;
      return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
    });
    return 0.2126 * r + 0.7152 * g + 0.0722 * bl;
  };
  const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
}

test.describe("light", () => {
  test.use({ colorScheme: "light" });
  // Every cover of the built set, pale and deep.
  for (const song of songs.map((s) => s.id)) {
    test(`the focus ring shows on the cover's field (${song})`, async ({ page }) => {
      await page.goto("/#app");
      await wake(page);
      const r = replica(page);
      if (song !== opening.id) {
        await page.evaluate((id) => document.querySelector<HTMLElement>(`#fly-song [data-song="${id}"]`)!.click(), song);
        await expect(r).toHaveAttribute("data-song", song);
      }
      await expect(r).toHaveAttribute("data-view", "lyrics");
      await faded(page, "[data-replica]");
      await page.keyboard.press("Tab");
      for (const sel of [".stage .back", ".stage .line", ".side-card .line"]) {
        const el = r.locator(sel).first();
        if (!(await el.isVisible())) continue;
        await el.focus();
        const [ring, ...grounds] = await el.evaluate((e) => {
          const card = e.closest(".side-card");
          const wash = getComputedStyle(e.closest(".replica")!.querySelector(".stage-wash")!);
          // Any colour syntax (color(srgb), oklab for one that has been eased...), by painting it.
          const ctx = Object.assign(document.createElement("canvas"), { width: 1, height: 1 }).getContext("2d", { willReadFrequently: true })!;
          const painted = (c: string) => {
            ctx.clearRect(0, 0, 1, 1);
            ctx.fillStyle = c;
            ctx.fillRect(0, 0, 1, 1);
            return [...ctx.getImageData(0, 0, 1, 1).data];
          };
          return [getComputedStyle(e).outlineColor, ...(card ? [getComputedStyle(card).backgroundColor] : ["--w-top", "--w-mid", "--w-low"].map((p) => wash.getPropertyValue(p)))].map(painted);
        });
        for (const [, , , alpha] of [ring, ...grounds]) expect(alpha, `${sel}: opaque`).toBe(255);
        for (const ground of grounds) expect(contrast(ring.slice(0, 3), ground.slice(0, 3)), `${sel}: ${ring} on ${ground}`).toBeGreaterThanOrEqual(3);
      }
    });
  }
});

// Small text on the song-tinted grounds, in both themes: the pill saying "No lyrics", "Playing
// from" and what is left on the Up next panel, a hovered row's length; and the lyric card's lines (large
// text, 3), for songs light and deep.
for (const scheme of ["light", "dark"] as const) {
  test(`the window's small words on the song's colour, and the lyric card's lines, read at AA (${scheme})`, async ({ page }) => {
    test.setTimeout(120_000);
    await page.emulateMedia({ colorScheme: scheme });
    await page.route("**/music/**", (r) => r.abort());
    await page.goto("/#app");
    await wake(page);
    const r = replica(page);
    const found: string[] = [];
    const low = (rs: { text: string; ratio: number }[], min: number, label: string) => {
      expect(rs.length, label).toBeGreaterThan(0);
      found.push(...rs.filter((x) => x.ratio < min).map((x) => `${label}: "${x.text}" ${x.ratio}`));
    };
    // Every song, the opening one last (a pick of the song already playing changes nothing).
    for (const id of [...songs.filter((s) => s !== opening), opening].map((s) => s.id)) {
      await page.evaluate(() => document.getElementById("app")!.scrollIntoView({ behavior: "instant" }));
      await page.evaluate((id) => document.querySelector<HTMLElement>(`#fly-song [data-song="${id}"]`)!.click(), id);
      await expect(r).toHaveAttribute("data-song", id);
      await wears(page, songs.find((s) => s.id === id)!.colour);
      await rests(page, "[data-window]");
      if (await r.locator(".np-album").isVisible()) {
        low(await textContrast(page, "[data-window] .np-album"), 4.5, `${id} album`);
      }
      if ((await r.getAttribute("data-has-lyrics")) === "false") {
        low(await textContrast(page, "[data-window] .lyrics-pill .pill-none"), 4.5, `${id} pill`);
      }
      low(await textContrast(page, "[data-window] :is(.from-l, .from-t span)"), 4.5, `${id} playing from`);
      const row = r.locator(".queue .row:not([aria-current='true'])").first();
      if (await row.isVisible()) {
        await row.hover();
        await page.waitForTimeout(250);
        low(await textContrast(page, "[data-window] .queue .row:hover .dur"), 4.5, `${id} row length`);
        await page.mouse.move(0, 0);
      }
      if ((await r.getAttribute("data-has-lyrics")) === "true") {
        await page.locator("#lyrics [data-piece='lyrics']").scrollIntoViewIfNeeded();
        await page.waitForTimeout(700);
        low(await textContrast(page, "#lyrics [data-piece='lyrics'] .lc-line", 12), 3, `${id} card line`);
      }
    }
    expect(found).toEqual([]);
  });
}
