import { expect, test, type Page } from "./test";
import { wake } from "./helpers";
import { songs } from "../src/data/songs";
import { esc } from "./set";

// The replica's controls behave as the app's do (apps/featherplay/ui: bottom_bar.slint,
// parts.slint, pages/now_playing.slint, sidebar.slint).

test.use({ viewport: { width: 1440, height: 900 } });
const replica = (page: Page) => page.locator("[data-window] [data-replica]");
const bar = (page: Page) => replica(page).locator("[data-bar]");

async function ready(page: Page) {
  await page.goto("/#app");
  await wake(page);

}

/** "Not for me", in the bar's menu. */
async function notForMe(page: Page) {
  await bar(page).locator(".more summary").click();
  await bar(page).getByRole("button", { name: "Not for me" }).click();
}

test("Ctrl+K in the demo opens Search and the hint fits the field", async ({ page }) => {
  await ready(page);
  const r = replica(page);
  await r.locator(".back").press("Control+k");
  const input = r.getByRole("searchbox", { name: "Search", exact: true });
  await expect(input).toBeFocused();
  await expect(input).toHaveAttribute("aria-keyshortcuts", "Control+k");
  await expect(input).toHaveAttribute("placeholder", "Search songs, videos, albums, artists");
  await expect(r.locator(".field .fp-tip")).toHaveText("Ctrl+K");
  await input.fill("blue");
  await page.setViewportSize({ width: 762, height: 844 });
  await expect(input).toHaveAttribute("placeholder", "Search");
  await expect(input).toHaveValue("blue");
});

test("the shortcut appears only over an empty, unfocused field with room for it", async ({ page }) => {
  await filling(page, 1280, 800);
  const field = replica(page).locator(".field");
  const input = field.locator("input");
  const keys = field.locator(".keys");
  await expect(keys.locator("kbd")).toHaveText(["Ctrl", "K"]);
  await expect(keys).toHaveCSS("opacity", "0");
  await input.hover();
  await expect(keys).toHaveCSS("opacity", "1");
  await expect(keys).toHaveCSS("transition-duration", "0s");
  await input.focus();
  await expect(keys).toHaveCSS("opacity", "0");
  await input.fill("blue");
  await input.blur();
  await expect(keys).toHaveCSS("opacity", "0");
});

test("language tools follow Lyrics and English has no Romanize action", async ({ page }) => {
  await ready(page);
  const tools = replica(page).locator(".languages:visible");
  await expect(tools).toHaveCount(1);
  await tools.locator("summary").click();
  await expect(tools.getByRole("checkbox")).toHaveCount(1);
  await tools.getByRole("checkbox", { name: /Translation/ }).check();
  await expect(tools.getByText("No different translation to show.")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(tools.locator("summary")).toBeFocused();
  await replica(page).locator(".lyrics-pill").click();
  await expect(tools).toHaveCount(0);
});

test("the play button morphs into a rounded square while playing, the glyph turning", async ({ page }) => {
  await ready(page);
  const play = bar(page).locator(".fp-play");
  await expect(play).toHaveCSS("border-top-left-radius", "22px");
  await play.click();
  await expect(play).toHaveAttribute("aria-label", "Pause");
  await expect.poll(() => play.evaluate((el) => getComputedStyle(el).borderTopLeftRadius)).toBe("13.2px");
  await expect(play.locator(".i-pause")).toHaveCSS("opacity", "1");
  await expect(play.locator(".i-play")).toHaveCSS("opacity", "0");
});

test("like fills the heart in text1, everywhere it shows, and lists the song in Library", async ({ page }) => {
  await ready(page);
  const like = bar(page).getByRole("button", { name: "Like", exact: true });
  await like.click();
  await expect(bar(page).getByRole("button", { name: "Remove like" })).toHaveAttribute("aria-pressed", "true");
  const fill = await bar(page).locator(".transport .like svg").evaluate((el) => getComputedStyle(el).fill);
  expect(fill).not.toBe("none");
  await replica(page).getByRole("button", { name: "Back", exact: true }).click();
  await replica(page).getByRole("button", { name: "Library", exact: true }).click();
  await expect(replica(page).locator("[data-liked-list] [data-row]")).toHaveCount(1);
});

test("Not for me skips the song, says so in a toast, and Undo brings it back", async ({ page }) => {
  await ready(page);
  const title = bar(page).locator("[data-bar-title]");
  const before = await title.textContent();
  await notForMe(page);
  await expect(title).not.toHaveText(before!);
  const toast = replica(page).locator("[data-toast]");
  await expect(toast).toContainText("Marked as not for me");
  // Undo must be reachable here. A click retry can scroll the pinned window away mid-press.
  await toast.getByRole("button", { name: "Undo" }).click({ scroll: "none" });
  await expect(title).toHaveText(before!);
  await expect(toast).toBeHidden();
});

test("the bar's menu opens and works by keyboard, and Escape or a press elsewhere closes it", async ({ page }) => {
  await ready(page);
  const more = bar(page).locator(".more");
  const button = more.locator("summary");
  const item = more.getByRole("button", { name: "Not for me" });
  await button.press("Enter");
  await expect(item).toBeVisible();
  await page.keyboard.press("Tab");
  await expect(item).toBeFocused();
  const speed = more.getByRole("slider", { name: "Playback speed" });
  await speed.press("ArrowRight");
  await expect(speed).toHaveValue("1.01");
  await expect(bar(page).locator(".bar-artist")).toContainText("1.01×");
  await speed.press("PageDown");
  await expect(speed).toHaveValue("0.96");
  await more.getByRole("button", { name: "1×", exact: true }).click();
  await expect(speed).toHaveValue("1");
  await page.keyboard.press("Escape");
  await expect(item).toBeHidden();
  await expect(button).toBeFocused();
  await button.press("Enter");
  await expect(item).toBeVisible();
  await replica(page).locator("[data-np-title]").click();
  await expect(item).toBeHidden();
});

test("the bar's menu closes when the keys or a press go outside the window, and keeps the keys after a pick", async ({ page }) => {
  await ready(page);
  const button = bar(page).locator(".more summary");
  const item = bar(page).getByRole("button", { name: "Not for me" });
  await button.press("Enter");
  await page.locator("h1, h2").first().dispatchEvent("pointerdown");
  await expect(item).toBeHidden();
  await button.press("Enter");
  await item.press("Shift+Tab");
  await page.keyboard.press("Shift+Tab");
  await expect(item).toBeHidden();
  await button.press("Enter");
  await item.press("Enter");
  await expect(item).toBeHidden();
  await expect(button).toBeFocused();
});

test("the open menu keeps the volume away", async ({ page }) => {
  await ready(page);
  const volume = bar(page).locator("[data-volume-wrap]");
  await bar(page).locator(".mute").hover();
  await expect(volume).toBeVisible();
  await bar(page).locator(".more summary").click();
  await bar(page).locator(".mute").hover();
  await expect(volume).toBeHidden();
});

/** The app filling the screen, on one of its pages. */
async function filling(page: Page, width: number, height: number, name = "") {
  await page.setViewportSize({ width, height });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await ready(page);
  await replica(page).locator('[data-act="maximise"]').click();
  await wake(page);
  await replica(page).getByRole("button", { name: "Back", exact: true }).click();
  if (name) await replica(page).getByRole("button", { name, exact: true }).click();
}

test("what opens from the bar comes over the queue's sheet", async ({ page }) => {
  await filling(page, 900, 820);
  await bar(page).locator('[data-act="queue"]').click();
  await expect(replica(page)).toHaveAttribute("data-sheet", "true");
  await bar(page).locator(".more summary").click();
  const like = bar(page).locator(".menu").getByRole("button", { name: "Like", exact: true });
  await like.click();
  await expect(bar(page).locator(".more")).not.toHaveAttribute("open");
  await bar(page).locator(".mute").hover();
  await bar(page).getByRole("slider", { name: "Volume" }).click({ position: { x: 4, y: 20 } });
  await expect(replica(page).locator("[data-liked-list] [data-row]")).toHaveCount(1);
});

test("where the bar has no heart, Library says where Like is", async ({ page }) => {
  await filling(page, 900, 820, "Library");
  await expect(replica(page).getByText("Press Like in the bar's menu.")).toBeVisible();
  await expect(replica(page).getByText("Press the heart in the bar.")).toBeHidden();
});

test("the keys on a song low on Home bring it up whole, above the bar", async ({ page }) => {
  await filling(page, 1280, 720);
  const cards = replica(page).locator('[data-pane="home"] .card');
  await replica(page).locator("[data-search-input]").focus();
  for (let i = 0; i < 30 && !(await cards.first().evaluate((el) => el === document.activeElement)); i++) await page.keyboard.press("Tab");
  await expect(cards.first()).toBeFocused();
  await expect(cards.first().locator(".card-play")).toHaveCSS("border-top-color", "rgba(255, 255, 255, 0.36)");
  const cover = cards.first().locator(".card-cover");
  await expect.poll(() => cover.evaluate((el) => getComputedStyle(el, "::after").opacity)).toBe("0.35");
  const top = (await bar(page).boundingBox())!.y;
  await expect.poll(async () => { const b = (await cards.first().boundingBox())!; return b.y + b.height; }).toBeLessThanOrEqual(top - 5);
});

test("Home and Explore run to both edges and finish on a whole cover", async ({ page }) => {
  await filling(page, 1100, 800);
  const r = replica(page);
  const left = async () => (await r.locator(".home .band").boundingBox())!.x - (await r.boundingBox())!.x;
  await expect.poll(left).toBe(232 + 40);
  await bar(page).locator('[data-act="queue"]').click();
  await expect.poll(left).toBe(72 + 40);
  for (const name of ["Home", "Explore"]) {
    if (name === "Explore") await r.getByRole("button", { name, exact: true }).click();
    const pane = r.locator(`[data-pane="${name.toLowerCase()}"]`);
    const shelf = pane.locator(".song-shelf");
    const next = pane.getByRole("button", { name: "Scroll right" });
    const prev = pane.getByRole("button", { name: "Scroll left" });
    await expect(prev).toBeDisabled();
    await expect(next).toBeEnabled();
    expect((await shelf.boundingBox())!.width).toBe((await pane.boundingBox())!.width);
    await expect(shelf).toHaveCSS("scroll-behavior", "auto");
    // At 1100 px the rail and the queue leave 548 px between the two insets.
    // Both shelves fit three covers, then move by that span and one gap.
    await next.press("Enter");
    await expect.poll(() => shelf.evaluate((el) => el.scrollLeft)).toBeCloseTo(568, 0);
    await expect(next).toBeDisabled();
    await expect(prev).toBeFocused();
    const edge = (await shelf.boundingBox())!;
    const last = (await shelf.locator(".card").last().boundingBox())!;
    expect(edge.x + edge.width - last.x - last.width).toBeCloseTo(40, 0);
    await prev.click();
    await expect(next).toBeEnabled();
    await expect.poll(() => shelf.evaluate((el) => el.scrollLeft)).toBe(0);
  }
});

test("Library's playlists keep their room beside Up next", async ({ page }) => {
  await filling(page, 1100, 768, "Library");
  await bar(page).locator('[data-act="queue"]').click();
  for (const card of (await replica(page).locator(".lib .card").all()).slice(0, 2))
    expect((await card.boundingBox())!.width).toBeGreaterThan(120);
});

test("in a low window Home's card holds its three songs, and the pages scroll to their last card", async ({ page }) => {
  await filling(page, 1280, 720);
  const card = (await replica(page).locator(".band").boundingBox())!;
  const row = (await replica(page).locator("[data-band-rows] .row").last().boundingBox())!;
  expect(row.y + row.height).toBeLessThanOrEqual(card.y + card.height);
  const last = replica(page).locator('[data-pane="home"] .card').last();
  await page.mouse.move(card.x + 300, card.y + card.height + 20);
  const top = (await bar(page).boundingBox())!.y;
  // (A turn moves a page at most in Firefox.)
  await expect.poll(async () => { await page.mouse.wheel(0, 100); const b = (await last.boundingBox())!; return b.y + b.height; }).toBeLessThanOrEqual(top);
  // A song picked there by keyboard: the keys stay in the list, which now starts one song on.
  await replica(page).locator("[data-band-rows] .row").first().press("Enter");
  await expect(replica(page).locator("[data-band-rows] .row").first()).toBeFocused();
});

test("a folded sidebar takes no room in a narrow window", async ({ page }) => {
  await filling(page, 1280, 800);
  await replica(page).locator('[data-act="sidebar"]').click();
  await expect(replica(page)).toHaveAttribute("data-rail", "true");
  await page.locator("[data-window]").evaluate((w) => (w.style.width = "500px"));
  await expect(replica(page).locator(".sidebar")).toBeHidden();
  const nav = (await replica(page).locator(".tb-nav").boundingBox())!;
  const field = (await replica(page).locator(".field").boundingBox())!;
  expect(nav.x + nav.width).toBeLessThanOrEqual(field.x);
});

test("Comments shows only the sample thread for the current song", async ({ page }) => {
  await ready(page);
  const r = replica(page);
  await r.getByRole("tab", { name: "Comments" }).click();
  const panel = r.getByRole("tabpanel", { name: "Comments" });
  await expect(panel.locator(".comment:visible")).toHaveCount(2);
  await expect(panel.locator("[data-comments]:visible")).toHaveAttribute("data-comments", songs[0].id);
  await bar(page).getByRole("button", { name: "Next", exact: true }).click();
  await expect(panel.locator("[data-comments]:visible")).toHaveAttribute("data-comments", songs[1].id);
  await expect(panel.locator(".comment:visible")).toHaveCount(2);
});

test("Up next and Related are tabs; Related lists songs like this one", async ({ page }) => {
  await ready(page);
  const related = replica(page).getByRole("tab", { name: "Related" });
  await related.click();
  await expect(related).toHaveAttribute("aria-selected", "true");
  await expect(replica(page).locator("[data-similar]")).toHaveText(/^Similar to /);
  await expect(replica(page).locator("[data-related-list] [data-row]")).toHaveCount(5);
  await replica(page).locator("[data-related-list] [data-row]").first().click();
  await expect(bar(page).locator(".fp-play")).toHaveAttribute("aria-label", "Pause");
});

test("the sidebar opens its pages, and History lists what was played", async ({ page }) => {
  await ready(page);
  await bar(page).locator(".fp-play").click();
  await replica(page).getByRole("button", { name: "Back", exact: true }).click();
  for (const name of ["Library", "Explore", "History", "Stats"]) {
    await replica(page).getByRole("button", { name, exact: true }).click();
    await expect(replica(page).getByRole("button", { name, exact: true })).toHaveAttribute("aria-current", "page");
    await expect(replica(page).locator(`[data-pane="${name.toLowerCase()}"]`)).toBeVisible();
  }
  await expect(replica(page).locator("[data-history-list] [data-row]").first()).toContainText(songs[0].title);
});

test("the sidebar's toggle folds the sidebar to its icon rail and back", async ({ page }) => {
  await ready(page);
  await replica(page).getByRole("button", { name: "Back", exact: true }).click();
  const sidebar = replica(page).locator(".sidebar");
  const width = () => sidebar.evaluate((e: HTMLElement) => e.offsetWidth);
  await expect.poll(width).toBe(232);
  await replica(page).getByRole("button", { name: "Collapse sidebar" }).click();
  await expect.poll(width).toBe(72);
  await expect(sidebar.getByRole("button", { name: "Home", exact: true }).locator("span")).toBeHidden();
  // The gear is above the picture there, and beside the name in the full sidebar.
  const gear = () => sidebar.locator(".rail-gear").evaluate((e: HTMLElement) => [e.offsetHeight, getComputedStyle(e).opacity]);
  await expect.poll(gear).toEqual([40, "1"]);
  await expect(sidebar.locator(".account svg")).toBeHidden();
  await replica(page).getByRole("button", { name: "Expand sidebar" }).click();
  await expect.poll(width).toBe(232);
  await expect.poll(gear).toEqual([0, "0"]);
  await expect(sidebar.getByRole("button", { name: "Home", exact: true }).locator("span")).toBeVisible();
});

for (const rail of [true, false]) {
  test(`the drawer opens over the page ${rail ? "beside the rail" : "in a narrow window"} and closes on a pick`, async ({ page }) => {
    if (rail) await filling(page, 900, 820);
    else {
      await page.setViewportSize({ width: 1280, height: 900 });
      await ready(page);
      await replica(page).getByRole("button", { name: "Back", exact: true }).click();
    }
    const sidebar = replica(page).locator(".sidebar");
    const width = () => sidebar.evaluate((e: HTMLElement) => e.offsetWidth);
    const app = await replica(page).evaluate((e: HTMLElement) => e.clientWidth);
    expect(app).toBeLessThan(1040);
    expect(app >= 800).toBe(rail);
    await expect.poll(width).toBe(rail ? 72 : 0);
    const main = replica(page).locator(".main");
    const mainX = await main.evaluate((e: HTMLElement) => e.offsetLeft);
    await replica(page).getByRole("button", { name: "Expand sidebar" }).click();
    await expect.poll(width).toBe(232);
    expect(await main.evaluate((e: HTMLElement) => e.offsetLeft)).toBe(mainX);
    await sidebar.getByRole("button", { name: "Stats", exact: true }).click();
    await expect(replica(page).locator('[data-pane="stats"]')).toBeVisible();
    await expect.poll(width).toBe(rail ? 72 : 0);
    await expect(replica(page).getByRole("button", { name: "Expand sidebar" })).toBeVisible();
  });
}

test("the volume slider, its wheel and the mute button", async ({ page }) => {
  await ready(page);
  const volume = bar(page).getByRole("slider", { name: "Volume" });
  await volume.focus();
  await page.keyboard.press("ArrowLeft");
  await expect(volume).toHaveValue("69");
  await page.keyboard.press("ArrowDown");
  await expect(volume).toHaveValue("68");
  await page.keyboard.press("ArrowRight");
  await expect(volume).toHaveValue("69");
  await page.keyboard.press("End");
  await expect(volume).toHaveValue("100");
  await page.keyboard.press("Home");
  await expect(volume).toHaveValue("0");
  await page.keyboard.press("ArrowRight");
  await expect(volume).toHaveValue("1");
  await bar(page).getByRole("button", { name: "Mute" }).click();
  await expect(bar(page).getByRole("button", { name: "Unmute" })).toBeVisible();
  await expect(volume).toHaveAttribute("aria-valuetext", "Muted");
  const box = (await bar(page).locator("[data-volume-wrap]").boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.wheel(0, -100);
  await expect(bar(page).getByRole("button", { name: "Mute" })).toBeVisible();
});

test("shuffle and repeat toggle on a neutral round fill, not the accent; repeat cycles off, all, one", async ({ page }) => {
  await ready(page);
  const shuffle = bar(page).getByRole("button", { name: "Shuffle" });
  const previous = bar(page).getByRole("button", { name: "Previous" });
  await shuffle.click();
  await expect(shuffle).toHaveAttribute("aria-pressed", "true");
  await expect(shuffle).toHaveAttribute("aria-label", "Shuffle on");
  // On: a fill behind it, and the glyph in the bar's first ink, as Previous's.
  await expect(shuffle).not.toHaveCSS("background-color", "rgba(0, 0, 0, 0)");
  await expect(shuffle).toHaveCSS("color", await previous.evaluate((el) => getComputedStyle(el).color));
  const repeat = bar(page).locator('[data-act="repeat"]');
  await repeat.click();
  await expect(repeat).toHaveAttribute("aria-label", "Repeat the list");
  await repeat.click();
  await expect(repeat).toHaveAttribute("aria-label", "Repeat this song");
  await expect(repeat.locator(".one")).toBeVisible();
});

test("the lyrics toggle glides the cover to its place and fades the lines", async ({ page }) => {
  await ready(page);
  const pill = replica(page).locator(".lyrics-pill");
  await pill.click();
  await expect(replica(page)).toHaveAttribute("data-view", "now");
  await expect(replica(page).locator(".lyrics")).toHaveCSS("opacity", "0");
  // The cover glides from the click on. (Read right after it: a click made from here may be over
  // later than the glide on a busy machine.)
  const moving = await pill.evaluate((el: HTMLElement) => {
    el.click();
    return document.querySelector("[data-window] [data-replica] .np-cover")!.getAnimations().length;
  });
  expect(moving).toBeGreaterThan(0);
  await expect(replica(page).locator(".lyrics")).toHaveCSS("opacity", "1");
});

test("the playing row's cover shows the app's bars, moving only while playing", async ({ page }) => {
  await ready(page);
  const cover = replica(page).locator('.queue [data-row][aria-current="true"] .cover-play');
  await expect(cover).toHaveCSS("opacity", "1");
  await expect(cover.locator(".bars")).toBeHidden();
  await expect(cover.locator(".i-pause")).toBeVisible();
  await bar(page).locator(".fp-play").click();
  await expect(cover.locator(".bars")).toBeVisible();
  await expect(cover.locator(".i-pause")).toBeHidden();
  await expect(cover.locator(".bars i").first()).toHaveCSS("animation-name", "bar-dance");
  await page.evaluate(() => window.dispatchEvent(new Event("blur")));
  await expect(cover.locator(".bars i").first()).toHaveCSS("animation-name", "none");
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await expect(cover.locator(".bars i").first()).toHaveCSS("animation-name", "bar-dance");
});

test("hovering the microphone for a moment shows what it does", async ({ page }) => {
  await ready(page);
  const tip = bar(page).locator(".lyr .fp-tip");
  // hover() can scroll the pinned window back into the fold. Move straight
  // to the visible button, as a pointer crossing the bar would.
  await page.evaluate(() => document.fonts.ready);
  const box = (await bar(page).locator("[data-lyrics-toggle]").boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await expect(tip).toHaveCSS("opacity", "1", { timeout: 2000 });
});

test("the toast stays while the pointer rests on it, whatever the other players' toasts do", async ({ page }) => {
  // The window still (no scroll story moving it from under the resting pointer).
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.clock.install();
  await ready(page);
  await notForMe(page);
  const toast = replica(page).locator("[data-toast]");
  await expect(toast).toBeVisible();
  await toast.hover();
  await page.clock.runFor(8000);
  await expect(toast).toBeVisible();
  await page.mouse.move(5, 5);
  await page.clock.runFor(5500);
  await expect(toast).toBeHidden();
});

test("the toast is announced once, from one live region that's always on the page", async ({ page }) => {
  await ready(page);
  const live = page.locator("[data-toast-live]");
  await expect(live).toHaveCount(1);
  await expect(live).toHaveAttribute("role", "status");
  await expect(live).toBeAttached();
  // The visual toasts aren't live regions themselves (one per player would repeat it).
  await expect(page.locator('[data-toast][role="status"]')).toHaveCount(0);
  await notForMe(page);
  await expect(live).toHaveText("Marked as not for me");
});

test("rows built for History say Pause only for the song that's playing", async ({ page }) => {
  await ready(page);
  await bar(page).locator(".fp-play").click();
  await bar(page).getByRole("button", { name: "Next", exact: true }).click();
  await replica(page).getByRole("button", { name: "Back", exact: true }).click();
  await replica(page).getByRole("button", { name: "History", exact: true }).click();
  const rows = replica(page).locator("[data-history-list] [data-row]");
  await expect(rows.nth(0)).toHaveAccessibleName(new RegExp(`^Pause ${esc(songs[1].title)} ${esc(songs[1].artist)}`));
  await expect(rows.nth(1)).toHaveAccessibleName(new RegExp(`^Play ${esc(songs[0].title)}`));
});

test("wide Home gives the spare width to Shortcuts and leaves all six covers clear", async ({ page }) => {
  await filling(page, 2560, 1440);
  const r = replica(page);
  await expect.poll(() => r.evaluate((el) => el.clientWidth)).toBe(2560);
  const home = r.locator(".home");
  const feature = (await home.locator(".band").boundingBox())!;
  expect(feature.x - (await r.boundingBox())!.x).toBeCloseTo(272, 0);
  expect(feature.width).toBeCloseTo(1100, 0);
  const tiles = home.locator(".sc-tile");
  const top = async (i: number) => (await tiles.nth(i).boundingBox())!.y;
  expect(await top(2)).toBe(await top(0));
  expect(await top(3)).toBeGreaterThan(await top(0));
  const shelf = home.locator(".song-shelf");
  await expect(shelf.locator(".card")).toHaveCount(6);
  await expect.poll(() => shelf.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
  await expect(home.locator(".rail-head button").last()).toBeHidden();
});

test("New folder folds away with New playlist and Up next leaves the song at the same height", async ({ page }) => {
  await filling(page, 1100, 800, "Library");
  const r = replica(page);
  const folder = r.locator(".new-folder");
  await expect(folder).toHaveAccessibleName("New folder");
  const box = (await folder.boundingBox())!;
  expect(box.x - (await r.boundingBox())!.x).toBeCloseTo(186, 0);
  expect([box.width, box.height]).toEqual([32, 32]);
  // The gear at the end of the last row is under it.
  const gear = (await r.locator(".account svg").boundingBox())!;
  expect(gear.x + gear.width / 2).toBeCloseTo(box.x + box.width / 2, 0);
  await bar(page).getByRole("button", { name: "Like", exact: true }).click();
  const row = r.locator("[data-liked-list] [data-row]");
  const top = async () => (await row.boundingBox())!.y;
  await r.locator(".library").evaluate((el) => { el.scrollTop = 60; });
  await expect.poll(() => r.locator(".library").evaluate((el) => el.scrollTop)).toBe(60);
  const start = await top();
  const queue = bar(page).locator('[data-act="queue"]');
  await queue.click();
  await expect(folder).toBeHidden();
  await expect.poll(top).toBeCloseTo(start, 0);
  await queue.click();
  await expect(folder).toBeVisible();
  await expect.poll(top).toBeCloseTo(start, 0);
});

test("a second press of Lyrics carries the cover through the turn", async ({ page }) => {
  await page.setViewportSize({ width: 1100, height: 800 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await ready(page);
  const r = replica(page);
  await r.locator('[data-act="maximise"]').click();
  await wake(page);
  await bar(page).locator('[data-act="queue"]').click();
  await r.locator(".lyrics-pill").click();
  const cover = r.locator(".np-cover");
  await expect(r).toHaveAttribute("data-view", "now");
  expect(await cover.evaluate((el) => el.getAnimations().length)).toBe(0);
  await expect(cover).toHaveAttribute("src", (await bar(page).locator(".bar-cover").getAttribute("src"))!);
  await expect(cover).toHaveAttribute("decoding", "sync");
  await expect(cover).not.toHaveAttribute("loading", "lazy");
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const samples = await r.evaluate((el) => {
    const pill = el.querySelector<HTMLButtonElement>(".lyrics-pill")!;
    const parts = [...el.querySelectorAll(".np-cover, .np-text")];
    const sample = (ms: number) => parts.flatMap((part) => {
      for (const move of part.getAnimations()) {
        move.pause();
        move.currentTime = ms;
      }
      const { x, y, width } = part.getBoundingClientRect();
      return [x, y, width];
    });
    const start = sample(0);
    pill.click();
    const before = sample(1000 / 15);
    pill.click();
    return { start, before, press: sample(0), next: sample(1000 / 60), end: sample(350) };
  });
  const { start, before, press, next, end } = samples;
  expect(before[0]).toBeLessThan(start[0] - 50);
  expect(next[0]).toBeLessThan(before[0]);
  for (let i = 0; i < start.length; i++) {
    expect(press[i]).toBeCloseTo(before[i], 0);
    expect(end[i]).toBeCloseTo(start[i], 0);
  }
});

for (const width of [480, 780]) {
  test(`in a narrow window the title changes sides without crossing the cover at ${width} px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 844 });
    const tour = width === 480;
    if (!tour) await page.emulateMedia({ reducedMotion: "reduce" });
    await ready(page);
    const r = replica(page);
    if (!tour) {
      await r.locator('[data-act="maximise"]').click();
      await wake(page);
      await r.locator(".lyrics-pill").click();
      await expect(r).toHaveAttribute("data-view", "now");
      await page.emulateMedia({ reducedMotion: "no-preference" });
    }
    const { halfway, turn, after } = await r.evaluate(async (el, tour) => {
      const cover = el.querySelector(".np-cover")!;
      const title = el.querySelector(".np-text")!;
      const lyrics = el.querySelector(".lyrics")!;
      const press = async (label: string, view: string) => {
        if (tour) {
          const buttons = document.querySelectorAll<HTMLLabelElement>("#after-app label");
          [...buttons].find((item) => item.innerText === label)!.click();
        } else el.querySelector<HTMLButtonElement>(".lyrics-pill")!.click();
        while (el.dataset.view !== view) await new Promise(requestAnimationFrame);
      };
      const sample = (ms: number) => {
        for (const part of [cover, title, lyrics]) {
          for (const move of part.getAnimations()) {
            move.pause();
            move.currentTime = ms;
          }
        }
        const a = cover.getBoundingClientRect(), b = title.getBoundingClientRect();
        return { width: a.width, gap: Math.max(b.left - a.right, b.top - a.bottom), opacity: Number(getComputedStyle(title).opacity) };
      };
      await press("Lyrics", "lyrics");
      const halfway = sample(1000 / 15);
      await press("Player", "now");
      return { halfway, turn: sample(0), after: [16, 33, 50, 100, 200, 333].map(sample) };
    }, tour);
    expect(halfway.opacity).toBeGreaterThan(0);
    if (tour) expect(halfway.opacity).toBe(1);
    else expect(halfway.opacity).toBeLessThan(1);
    expect(halfway.gap).toBeGreaterThan(0);
    expect(turn.width).toBeCloseTo(halfway.width, 0);
    expect(turn.opacity).toBeCloseTo(halfway.opacity, 2);
    for (const frame of after) {
      expect(frame.gap).toBeGreaterThan(0);
      if (tour) expect(frame.opacity).toBe(1);
    }
  });
}
