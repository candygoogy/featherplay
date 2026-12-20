import { expect, test, type Page } from "@playwright/test";
import { wake, withoutLyrics } from "./helpers";
import { textContrast } from "./contrast";
import { releases, set, songs } from "../src/data/songs";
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

test("Home's first row: the card beside the Shortcuts, no label on its art, and N more counts the rest", async ({ page }) => {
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
  await expect(r.locator("[data-band-next-title]")).toHaveText(second.title);
  // Shown tiles and the count behind "N more" add up to the shortcuts (Liked songs, the
  // playlists, the releases).
  const all = 1 + set.playlists.length + releases.length;
  const shown = await r.locator(".shortcuts > li:not(.sc-more-li):visible").count();
  await expect(r.locator(".sc-more .t")).toHaveText(`${all - shown} more`, { useInnerText: true });
  // Its square is a pile of the first hidden ones' covers, three at most.
  await expect(r.locator(".sc-pile img:visible")).toHaveCount(Math.min(3, all - shown));
  // Playing: Resume steps aside.
  await r.locator(".band-resume").click({ scroll: "none" });
  await expect(r).toHaveAttribute("data-playing", "true");
  await expect(r.locator(".band-resume")).toBeHidden();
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
  // Playing from opens the panel on Up next, from Related and with the panel hidden.
  await r.getByRole("tab", { name: "Related" }).click();
  await upNext.click();
  await expect(panel).toBeHidden();
  await r.getByRole("button", { name: `Playing from ${set.source}` }).click();
  await expect(panel).toBeVisible();
  await expect(r.getByRole("tab", { name: "Up next" })).toHaveAttribute("aria-selected", "true");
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
  const r = replica(page);
  const controls = await r.evaluate((root) =>
    [...root.querySelectorAll<HTMLElement>("button, a[href], input, [tabindex]")]
      .filter((el) => el.tabIndex >= 0 && el.offsetParent !== null && !el.closest("[inert]"))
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
 *  the way down the panel, within [0, the list's range] (pages/lyrics.slint). */
const placement = (page: Page) =>
  replica(page)
    .locator("[data-lines]")
    .evaluate((list) => {
      const view = list.parentElement!.clientHeight;
      const li = list.querySelector('[aria-current="true"]')!.parentElement as HTMLElement;
      const top = li.offsetParent === list ? li.offsetTop : li.offsetTop - list.offsetTop;
      const rule = Math.min(Math.max(0, top + li.offsetHeight / 2 - view / 3), Math.max(0, list.offsetHeight - view));
      return { shift: -new DOMMatrixReadOnly(getComputedStyle(list).transform).m42, rule };
    });

test("on load, and on a new song, the lines are placed at once, not glided in from the top", async ({ page }) => {
  await page.goto("/#app");
  const lines = replica(page).locator("[data-lines]");
  // The first placement is instant: no transition on the list, already at the current line.
  expect(await lines.evaluate((el) => el.style.transition)).toBe("none");
  const p = await placement(page);
  expect(p.shift).toBeCloseTo(p.rule, 0);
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
    replica(page).evaluate((r) => {
      const scale = r.getBoundingClientRect().height / r.offsetHeight;
      const cover = r.querySelector(".np-cover")!.getBoundingClientRect();
      // The line's own box (its hover tile), as the app's LyricLine rectangle.
      const line = r.querySelector<HTMLElement>("[data-lines] .line")!.getBoundingClientRect();
      return { lineTop: (line.top - cover.top) / scale };
    });

  test("at a song's start the first line's top is level with the cover's top edge", async ({ page }) => {
    await page.goto("/#app");
    await wake(page);

    await replica(page).locator("[data-lines] .line").first().evaluate((b: HTMLElement) => b.click());
    // The lines move to the start on the next frames; a busy machine takes longer than 100 ms.
    await expect.poll(async () => Math.abs((await measure(page)).lineTop)).toBeLessThan(2);
  });

  test("mid-song the line playing is held a third of the way down; at the end the list stops at its end", async ({ page }) => {
    await page.goto("/#app");
    await wake(page);

    const lines = replica(page).locator("[data-lines] .line");
    await lines.nth(7).evaluate((b: HTMLElement) => b.click());
    await page.waitForTimeout(100);
    const mid = await replica(page)
      .locator("[data-lines]")
      .evaluate((list) => {
        const view = list.parentElement!.clientHeight;
        const li = list.querySelector('[aria-current="true"]')!.parentElement as HTMLElement;
        const shift = -new DOMMatrixReadOnly(getComputedStyle(list).transform).m42;
        const top = li.offsetParent === list ? li.offsetTop : li.offsetTop - list.offsetTop;
        return { shift, centre: top + li.offsetHeight / 2 - shift, view };
      });
    expect(mid.shift).toBeGreaterThan(0);
    expect(Math.abs(mid.centre - mid.view / 3)).toBeLessThan(2);

    await lines.last().evaluate((b: HTMLElement) => b.click());
    await page.waitForTimeout(100);
    const end = await replica(page)
      .locator("[data-lines]")
      .evaluate((list) => ({
        shift: -new DOMMatrixReadOnly(getComputedStyle(list).transform).m42,
        range: Math.max(0, list.offsetHeight - list.parentElement!.clientHeight),
      }));
    // The last line would sit higher than a third; the list stops at its end instead.
    expect(end.range).toBeGreaterThan(0);
    expect(Math.abs(end.shift - end.range)).toBeLessThan(1);
  });

  test("the lyrics view has the app's metrics beside the side panel: a line every 45.1 px (and its romanization row) with no verse gaps, the 208 px cover, the title in its width", async ({ page }) => {
    await page.goto("/#app");
    await wake(page);

    await replica(page).locator("[data-lines] .line").first().evaluate((b: HTMLElement) => b.click());
    await page.waitForTimeout(100);
    const m = await replica(page).evaluate((r) => {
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
        text: rel(r.querySelector("[data-lines] .line")!).x + 12,
      };
    });
    for (const s of m.steps) expect(s).toBeCloseTo(45.12, 0);
    // (fl-top 56 under the title bar's row, then s5.)
    for (const [k, v] of Object.entries({ x: 40, y: 80, w: 208, h: 208 })) expect(m.cover[k as keyof typeof m.cover]).toBeCloseTo(v, 1);
    // s5 under the cover, wrapping in its width.
    expect(m.title.y).toBeCloseTo(80 + 208 + 24, 0);
    expect(m.title.w).toBeLessThanOrEqual(208.5);
    expect(m.text).toBeCloseTo(312, 0);
  });

  test("with the side panel hidden the lyrics view is the app's at 1440 px: the 280 px cover, 26 px lines every 49.4 px (and their romanization rows)", async ({ page }) => {
    await page.goto("/#app");
    await wake(page);

    await replica(page).locator('.bar [data-act="queue"]').click();
    await page.waitForTimeout(100);
    const m = await replica(page).evaluate((r) => {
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
    for (const s of m.steps) expect(s).toBeCloseTo(49.35, 0);
    for (const [k, v] of Object.entries({ x: 188, y: 80, w: 280, h: 280 })) expect(m.cover[k as keyof typeof m.cover]).toBeCloseTo(v, 1);
    expect(m.text).toBeCloseTo(532, 0);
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
  await page.waitForTimeout(600);
  const first = panel.locator(".line").first();
  const [p0, l0] = await Promise.all([panel.boundingBox(), first.boundingBox()]);
  expect(l0!.y).toBeLessThan(p0!.y);
  await first.focus();
  await page.waitForTimeout(600);
  expect(await panel.evaluate((el) => el.scrollTop)).toBe(0);
  const [p, l] = await Promise.all([panel.boundingBox(), first.boundingBox()]);
  expect(l!.y).toBeGreaterThanOrEqual(p!.y);
  expect(l!.y + l!.height).toBeLessThanOrEqual(p!.y + p!.height);
});

for (const scheme of ["dark", "light"] as const) {
  test(`Now playing's field resolves to the cover's bands in the ${scheme} theme`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: scheme });
    await page.goto("/#app");
    const wash = replica(page).locator(".stage-wash").first();
    const image = await wash.evaluate((el) => getComputedStyle(el).backgroundImage);
    expect(image).toContain("linear-gradient");
    // The opening song's top band (fields.css): deep in dark, near white in light.
    expect(image).toContain(srgb(field(opening.id, scheme === "dark" ? "--fd-top" : "--fl-top")));
  });
}

/** WCAG contrast of two computed colours (rgb() or color(srgb ...) strings, opaque). */
function contrast(a: string, b: string) {
  const lum = (c: string) => {
    const unit = c.startsWith("color(") ? 1 : 255;
    const [r, g, bl] = c.replace(/^color\(srgb/, "").match(/[\d.]+/g)!.slice(0, 3).map(Number).map((v) => {
      const s = v / unit;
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
      await page.waitForTimeout(1200);
      await page.keyboard.press("Tab");
      for (const sel of [".stage .back", ".stage .line", ".side-card .line"]) {
        const el = r.locator(sel).first();
        if (!(await el.isVisible())) continue;
        await el.focus();
        const [ring, ...grounds] = await el.evaluate((e) => {
          const card = e.closest(".side-card");
          const wash = getComputedStyle(e.closest(".replica")!.querySelector(".stage-wash")!);
          return [getComputedStyle(e).outlineColor, ...(card ? [getComputedStyle(card).backgroundColor] : ["--w-top", "--w-mid", "--w-low"].map((p) => wash.getPropertyValue(p)))];
        });
        for (const ground of grounds) expect(contrast(ring, ground), `${sel}: ${ring} on ${ground}`).toBeGreaterThanOrEqual(3);
      }
    });
  }
});

// Small text on the song-tinted grounds, in both themes: the pill saying "No lyrics", "Playing
// from" over the cover view's wash, a hovered row's length; and the lyric card's lines (large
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
      await page.waitForTimeout(1300);
      if ((await r.getAttribute("data-has-lyrics")) === "false") {
        low(await textContrast(page, "[data-window] .lyrics-pill .pill-none"), 4.5, `${id} pill`);
        low(await textContrast(page, "[data-window] .src-l"), 4.5, `${id} playing from`);
      }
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
