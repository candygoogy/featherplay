import { expect, test, type Page } from "@playwright/test";
import { grip, wake, windowBox } from "./helpers";
import { opening } from "./set";

// featherplay's window on the page: the app laid out for the window's size, drawn to fit, and
// a window: dragged, maximised and restored, minimised, closed with the app's own question.
test.use({ viewport: { width: 1440, height: 900 } });

const win = (page: Page) => page.locator("[data-window]");
const song = (page: Page) => page.locator("[data-site-bar] [data-np]");
async function showWindow(page: Page, name = "Show featherplay’s window") {
  await song(page).click();
  await page.locator("#fly-song").getByRole("button", { name }).click();
}
const replica = (page: Page) => win(page).locator("[data-replica]");
const caption = (page: Page, name: RegExp) => replica(page).getByRole("button", { name });
/** Maximise and restore are a transition of the window; it can be pressed again once it ends. */
const morphed = (page: Page) => expect(page.locator("html")).not.toHaveAttribute("data-win-morph", /.*/);

test("the window is never wider or taller than the viewport, and on a wide screen it lies wholly inside it", async ({ page }) => {
  // (Thirteen loads of the page.)
  test.setTimeout(120_000);
  for (const [w, h] of [
    [320, 600],
    [390, 844],
    [700, 1000],
    [761, 600],
    [1024, 768],
    [1280, 600],
    [1280, 720],
    [1366, 768],
    [1440, 900],
    [1600, 900],
    [1920, 1080],
    [2560, 1270],
    [3840, 2160],
  ]) {
    await page.setViewportSize({ width: w, height: h });
    // (Across 761 px the page takes two frames to keep its place, place.ts: the link comes after them.)
    await page.evaluate(() => new Promise<void>((done) => {
      const next = (frames: number) => requestAnimationFrame(() => (frames ? next(frames - 1) : done()));
      next(4);
    }));
    await page.goto("/#app");
    await wake(page);
    // At rest: after a resize the story takes the window back to its place over some frames.
    let b = await windowBox(page);
    await expect.poll(async () => {
      const before = b;
      await page.waitForTimeout(150);
      b = await windowBox(page);
      return JSON.stringify(b) === JSON.stringify(before);
    }).toBe(true);
    const vw = await page.evaluate(() => document.documentElement.clientWidth);
    expect(b.width, `${w}x${h}`).toBeLessThanOrEqual(vw + 0.5);
    expect(b.height, `${w}x${h}`).toBeLessThanOrEqual(h + 0.5);
    expect(b.x, `${w}x${h}`).toBeGreaterThanOrEqual(-0.5);
    expect(b.x + b.width, `${w}x${h}`).toBeLessThanOrEqual(vw + 0.5);
    if (w >= 761) {
      expect(b.y, `${w}x${h}`).toBeGreaterThanOrEqual(-0.5);
      expect(b.y + b.height, `${w}x${h}`).toBeLessThanOrEqual(h + 0.5);
    }
  }
});

test("on a phone the window is the app's compact layout, filling the room between its title and the switch, the lyrics readable, never taller than a screen", async ({ page }) => {
  // (390x664 is about what a phone shows with its browser's bars out.)
  for (const [w, h] of [[390, 844], [390, 664], [360, 740]] as const) {
    await page.setViewportSize({ width: w, height: h });
    await page.goto("/#app");
    await wake(page);
    const r = replica(page);
    expect(await r.evaluate((el) => el.clientWidth)).toBeLessThan(800);
    await expect(r.locator("[data-queue]")).toBeHidden();
    // (The player comes first there: the words are the switch's third choice.)
    await page.locator("#after-app label", { hasText: "Lyrics" }).click();
    await expect.poll(() => r.evaluate((el) => {
      const [cover, lines] = [".np-cover", "[data-lyrics]"].map((q) => el.querySelector(q)!.getBoundingClientRect());
      return lines.top - cover.bottom;
    }), `${w}x${h}: the words under the cover`).toBeGreaterThan(-1);
    // Whole in its slot and as large as fits, the lyrics' size, and no taller than a screen.
    const box = await windowBox(page);
    const slot = (await page.locator("[data-win-slot]").boundingBox())!;
    expect(Math.max(box.width - slot.width, box.height - slot.height), `${w}x${h}`).toBeLessThan(1);
    expect(Math.max(box.width - slot.width, box.height - slot.height), `${w}x${h}`).toBeGreaterThan(-1);
    expect(slot.width, `${w}x${h}`).toBeGreaterThan(w * 0.86);
    // (The app's own px times the scale the window is drawn at.)
    const lyric = await r.locator("[data-lyrics] .line").first().evaluate((el) => (parseFloat(getComputedStyle(el).fontSize) * el.getBoundingClientRect().height) / (el as HTMLElement).offsetHeight);
    expect(lyric, `${w}x${h}`).toBeGreaterThan(13);
    expect(box.height, `${w}x${h}`).toBeLessThanOrEqual(h);
    // Nothing round the window moves with the choice, and the queue's songs are 7 px or more.
    const places = () => page.evaluate(() => ["#app-title", "[data-win-slot]", "[data-shape-switch]", "[data-tour-say]", "#light"].map((q) => Math.round(document.querySelector(q)!.getBoundingClientRect().top + scrollY)));
    const before = await places();
    for (const name of ["Up next", "Tray", "Player"]) {
      await page.locator("#after-app label", { hasText: name }).click();
      await page.waitForTimeout(500);
      expect(await places(), `${w}x${h}: ${name}`).toEqual(before);
      if (name !== "Up next") continue;
      const song = await r.locator(".queue [data-row] .t").first().evaluate((el) => (parseFloat(getComputedStyle(el).fontSize) * el.getBoundingClientRect().height) / (el as HTMLElement).offsetHeight);
      expect(song, `${w}x${h}: the queue`).toBeGreaterThan(7);
    }
  }
});

test("the caption buttons keep one row inside the title bar at every width, never on top of each other", async ({ page }) => {
  for (const [w, h] of [
    [320, 700],
    [390, 844],
    [761, 700],
    [900, 700],
    [1440, 900],
  ]) {
    await page.setViewportSize({ width: w, height: h });
    await page.goto("/#app");
    await wake(page);
    const bar = (await replica(page).locator(".titlebar").boundingBox())!;
    const boxes = [];
    for (const name of [/^Minimise/, /^Maximise/, /^Close/]) boxes.push((await caption(page, name).boundingBox())!);
    for (let i = 0; i < 3; i++) {
      expect(Math.abs(boxes[i].y - boxes[0].y), `${w}: one row`).toBeLessThan(1);
      expect(boxes[i].x + boxes[i].width, `${w}: inside the bar`).toBeLessThanOrEqual(bar.x + bar.width + 0.5);
      expect(boxes[i].y, `${w}: inside the bar`).toBeGreaterThanOrEqual(bar.y - 0.5);
      if (i) expect(boxes[i].x, `${w}: apart`).toBeGreaterThanOrEqual(boxes[i - 1].x + boxes[i - 1].width - 0.5);
    }
  }
});

test("dragged by its title bar, the window moves and stays wholly in view", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  const before = await windowBox(page);
  const bar = await grip(page);
  await page.mouse.move(bar.x + 5, bar.y + bar.height / 2);
  await page.mouse.down();
  await page.mouse.move(bar.x - 200, bar.y - 120, { steps: 6 });
  await page.mouse.up();
  const moved = await windowBox(page);
  expect(moved.x).toBeLessThan(before.x - 150);
  // Far past the bottom edge: it stops there.
  await page.mouse.move(moved.x + 60, moved.y + 10);
  await page.mouse.down();
  await page.mouse.move(moved.x + 60, 3000, { steps: 6 });
  await page.mouse.up();
  const end = await windowBox(page);
  expect(end.width).toBeCloseTo(before.width, 0);
  expect(end.y + end.height).toBeLessThanOrEqual(900.5);
});

test("pushed against the screen's side the window snaps to that half, uncovering its desk; the shortcut there takes it home", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  const home = await windowBox(page);
  const desk = page.locator("[data-win-gone]");
  const grab = async () => {
    const t = await grip(page);
    await page.mouse.move(t.x + 5, t.y + t.height / 2);
    await page.mouse.down();
    return t;
  };
  await expect(desk).toBeHidden();
  const t = await grab();
  await page.mouse.move(-300, t.y + 100, { steps: 8 });
  // The place it would take shows first.
  await expect(page.locator("[data-win-snap]")).toHaveAttribute("data-on", "left");
  await page.mouse.up();
  await expect(win(page)).toHaveAttribute("data-tile", "left");
  await expect.poll(async () => Math.round((await windowBox(page)).width)).toBe(720);
  const half = await windowBox(page);
  expect(half.x).toBeCloseTo(0, 0);
  expect(half.y + half.height).toBeCloseTo(900, 0);
  expect(await replica(page).evaluate((el) => el.clientWidth)).toBe(720);
  await morphed(page);
  // The desk is where the window lives (not where it went), its shortcut the way back.
  const back = desk.getByRole("button", { name: "Move featherplay’s window back" });
  await expect(back).toBeVisible();
  await expect(desk).toContainText("this takes it home");
  const b = (await back.boundingBox())!;
  expect(Math.abs(b.x + b.width / 2 - (home.x + home.width / 2))).toBeLessThan(2);
  // A press on its title bar alone leaves it snapped; a drag brings it back to its size.
  const t2 = await grab();
  await page.mouse.up();
  await expect(win(page)).toHaveAttribute("data-tile", "left");
  await grab();
  await page.mouse.move(t2.x + 60, t2.y + 40, { steps: 6 });
  await page.mouse.up();
  await expect(win(page)).not.toHaveAttribute("data-tile", /.*/);
  expect((await windowBox(page)).width).toBeCloseTo(home.width, 0);
  await back.click();
  await expect.poll(async () => Math.round((await windowBox(page)).x)).toBe(Math.round(home.x));
  await expect(desk).toBeHidden();
  // Snapped again and sent to the tray, it forgets the side: its shortcut opens it at home.
  const t3 = await grab();
  await page.mouse.move(-300, t3.y + 100, { steps: 8 });
  await page.mouse.up();
  await expect(win(page)).toHaveAttribute("data-tile", "left");
  await morphed(page);
  await caption(page, /^Minimise/).click();
  const show = desk.getByRole("button", { name: "Show featherplay’s window" });
  await expect(show).toBeVisible();
  expect(Math.abs((await show.boundingBox())!.x - b.x)).toBeLessThan(2);
  await show.click();
  await expect(win(page)).not.toHaveAttribute("data-minimised", /.*/);
  await expect(win(page)).not.toHaveAttribute("data-tile", /.*/);
  await expect.poll(async () => Math.round((await windowBox(page)).x)).toBe(Math.round(home.x));
  expect((await windowBox(page)).width).toBeCloseTo(home.width, 0);
  await expect(desk).toBeHidden();
});

test("maximise fills the screen under the bar; restore and a double-click on the title bar bring it back", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  const before = await windowBox(page);
  await caption(page, /^Maximise/).click();
  await expect(win(page)).toHaveAttribute("data-max", "");
  // Its name says what it does next, as Windows' does; not also "pressed".
  await expect(caption(page, /^Restore/)).toBeVisible();
  expect(await caption(page, /^Restore/).getAttribute("aria-pressed")).toBeNull();
  await expect.poll(async () => (await windowBox(page)).width).toBeGreaterThan(before.width + 200);
  // The whole screen under the bar, the app laid out for it at its real size.
  const max = await windowBox(page);
  expect(max.y).toBeGreaterThan(await page.locator("[data-site-bar] [data-row]").evaluate((e) => e.getBoundingClientRect().bottom));
  expect(max.x).toBeCloseTo(0, 0);
  expect(max.width).toBeCloseTo(1440, 0);
  expect(max.y + max.height).toBeCloseTo(900, 0);
  expect(await replica(page).evaluate((el) => el.clientWidth)).toBe(1440);
  await morphed(page);
  await caption(page, /^Restore/).click();
  await expect.poll(async () => Math.round((await windowBox(page)).width)).toBe(Math.round(before.width));
  expect(await replica(page).evaluate((el) => el.clientWidth)).toBe(1440);
  await morphed(page);
  const g = await grip(page);
  await page.mouse.dblclick(g.x + 5, g.y + g.height / 2);
  await expect(win(page)).toHaveAttribute("data-max", "");
});

test("dragged out of maximised, the window's button says Maximise again", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  await caption(page, /^Maximise/).click();
  await expect(win(page)).toHaveAttribute("data-max", "");
  await morphed(page);
  const t = await grip(page);
  await page.mouse.move(t.x + 5, t.y + t.height / 2);
  await page.mouse.down();
  await page.mouse.move(t.x + 200, t.y + 160, { steps: 6 });
  await page.mouse.up();
  await expect(win(page)).not.toHaveAttribute("data-max", /.*/);
  await expect(caption(page, /^Maximise/)).toBeVisible();
});

test("on a phone the window can't be maximised, and its button says so", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto("/#app");
  await wake(page);
  await expect(caption(page, /^Maximise/)).toHaveAttribute("aria-disabled", "true");
  await page.setViewportSize({ width: 1440, height: 900 });
  await expect(caption(page, /^Maximise/)).toHaveAttribute("aria-disabled", "false");
});

test("minimised from the keyboard, the keys go to the song the window went into", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  await caption(page, /^Minimise/).focus();
  await page.keyboard.press("Enter");
  await expect(win(page)).toHaveAttribute("data-minimised", "");
  await expect(song(page)).toBeFocused();
});

test("closed to the tray from the keyboard, the keys go to the song too", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  await caption(page, /^Close/).focus();
  await page.keyboard.press("Enter");
  await page.getByRole("button", { name: "Hide in tray" }).focus();
  await page.keyboard.press("Enter");
  await expect(win(page)).toHaveAttribute("data-minimised", "");
  await expect(song(page)).toBeFocused();
});

test("restored part-way into the tray, the window glides back from where it had got to, no jump", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  // Restore from the song 60 ms into the glide.
  const { mid, first } = await page.evaluate(
    () =>
      new Promise<{ mid: { x: number; y: number }; first: { x: number; y: number } }>((r) => {
        const el = document.querySelector<HTMLElement>("[data-window]")!;
        const at = () => {
          const m = new DOMMatrixReadOnly(getComputedStyle(el).transform);
          return { x: m.e, y: m.f };
        };
        el.querySelector<HTMLElement>('[data-act="minimise"]')!.click();
        setTimeout(() => {
          const mid = at();
          document.querySelector<HTMLElement>("[data-site-bar] [data-np]")!.click();
          document.querySelector<HTMLElement>("[data-show-window]")!.click();
          r({ mid, first: at() });
        }, 60);
      }),
  );
  expect(Math.hypot(first.x - mid.x, first.y - mid.y)).toBeLessThan(12);
  await expect(win(page)).not.toHaveAttribute("data-minimised", /.*/);
});

test("laid out again part-way through the story (a resize there), the window is still its size back at the top", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  const home = await windowBox(page);
  await page.evaluate(() => scrollBy(0, 0.12 * 2400));
  await page.waitForTimeout(500);
  await page.setViewportSize({ width: 1441, height: 900 });
  await page.waitForTimeout(200);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.waitForTimeout(200);
  await page.locator("#app").evaluate((el) => el.scrollIntoView());
  await expect.poll(async () => Math.round((await windowBox(page)).height)).toBe(Math.round(home.height));
  expect(Math.round((await windowBox(page)).width)).toBe(Math.round(home.width));
});

test.describe("where the story doesn't run (a short screen)", () => {
  test.use({ viewport: { width: 1280, height: 560 } });
  test("a maximised window stays on the first screen: scrolled down and resized, it never covers the sections after it", async ({ page }) => {
    await page.goto("/#app");
    await wake(page);
    await caption(page, /^Maximise/).click();
    await expect(win(page)).toHaveAttribute("data-max", "");
    await page.evaluate(() => scrollBy(0, 700));
    await page.setViewportSize({ width: 1260, height: 560 });
    await page.waitForTimeout(400);
    // (Both in one look: how far the window's foot is past the stage's.)
    await expect
      .poll(() => page.locator("[data-stage]").evaluate((s) => document.querySelector("[data-window]")!.getBoundingClientRect().bottom - s.getBoundingClientRect().bottom))
      .toBeLessThanOrEqual(1);
  });
});

test("while the window is away its shortcut lies where it stood and brings it back, with the note for how it went", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  const home = await windowBox(page);
  const place = page.locator("[data-win-gone]");
  await expect(place).toBeHidden();
  await caption(page, /^Close/).click();
  await page.getByRole("dialog").getByRole("button", { name: "Close featherplay" }).click();
  await expect(place).toBeVisible();
  await expect(place).toContainText("now it really isn’t running");
  await expect(place).toHaveAttribute("data-on", "closed");
  // Its shortcut in the middle of where the window stood, a listener's other icons about it,
  // each inside that place: pressed, one says what it has to do with featherplay.
  const b = (await place.getByRole("button", { name: "Open featherplay" }).boundingBox())!;
  expect(Math.abs(b.x + b.width / 2 - (home.x + home.width / 2))).toBeLessThan(2);
  expect(Math.abs(b.y + b.height / 2 - (home.y + home.height / 2))).toBeLessThan(2);
  for (const name of ["Discord", "Last.fm", "OBS Studio", "Recycle Bin"]) {
    const i = (await place.getByRole("button", { name }).boundingBox())!;
    expect(i.x, name).toBeGreaterThanOrEqual(home.x);
    expect(i.x + i.width, name).toBeLessThanOrEqual(home.x + home.width);
    expect(i.y, name).toBeGreaterThanOrEqual(home.y);
    expect(i.y + i.height, name).toBeLessThanOrEqual(home.y + home.height);
  }
  await place.getByRole("button", { name: "Last.fm" }).click();
  await expect(place.getByRole("status")).toHaveText("Connect Last.fm to log the songs you play.");
  await place.getByRole("button", { name: "Open featherplay" }).click();
  await expect(win(page)).not.toHaveAttribute("data-minimised", /.*/);
  await expect(place).toBeHidden();
  await expect(place).not.toHaveAttribute("data-on", /.*/);
  // The note appears each time the app opens after a close.
  const opens = page.locator("[data-note='opens']");
  await expect(opens).toHaveAttribute("data-on", "");
  await wake(page);
  await caption(page, /^Minimise/).click();
  await expect(place).toBeVisible();
  await showWindow(page);
  await expect(win(page)).not.toHaveAttribute("data-minimised", /.*/);
  await expect(opens).not.toHaveAttribute("data-on", /.*/);
  await wake(page);
  // It remembers the answer, so it closes without asking again.
  await caption(page, /^Close/).click();
  await expect(place).toBeVisible();
  await expect(page.getByRole("dialog")).toBeHidden();
  await expect(place).toHaveAttribute("data-on", "closed");
  await showWindow(page, "Open featherplay");
  await expect(win(page)).not.toHaveAttribute("data-minimised", /.*/);
  await expect(opens).toHaveAttribute("data-on", "");
  await wake(page);
  await caption(page, /^Minimise/).click();
  await expect(place.getByRole("button", { name: "Show featherplay’s window" })).toBeVisible();
  await expect(place).toContainText("still running. easy to forget");
});

test("minimise hides the window at the capsule’s song and the flyout brings it back", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  await caption(page, /^Minimise/).click();
  await expect(win(page)).toHaveAttribute("data-minimised", "");
  expect(await win(page).evaluate((el) => el.inert)).toBe(true);
  await expect(win(page)).toBeHidden();
  const gap = await win(page).evaluate((el) => {
    const w = el.getBoundingClientRect();
    const song = document.querySelector("[data-site-bar] [data-np]")!.getBoundingClientRect();
    return Math.hypot(w.x + w.width / 2 - song.x - song.width / 2, w.y + w.height / 2 - song.y - song.height / 2);
  });
  expect(gap).toBeLessThan(1);
  await showWindow(page);
  await expect(win(page)).not.toHaveAttribute("data-minimised", /.*/);
  await expect(win(page)).toBeVisible();
  await expect(page.locator("#fly-song")).toBeHidden();
});

test("close asks first, as the app does; Escape keeps the window and gives the focus back", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  const close = caption(page, /^Close/);
  await close.focus();
  await page.keyboard.press("Enter");
  const dialog = page.getByRole("dialog", { name: "Keep featherplay running?" });
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole("button", { name: "Hide in tray" })).toBeFocused();
  const remember = dialog.getByRole("switch", { name: "Remember my choice" });
  await expect(remember).toBeVisible();
  await expect(remember).toBeChecked();
  await expect(remember).toHaveAccessibleDescription("You can change this later in Settings > General.");
  await page.keyboard.press("Tab");
  await expect(remember).toBeFocused();
  await page.keyboard.press("Space");
  await expect(remember).not.toBeChecked();
  await expect(remember).toHaveAccessibleDescription("featherplay will ask again next time.");
  await remember.check();
  await expect(remember).toHaveAccessibleDescription("You can change this later in Settings > General.");
  await remember.uncheck();
  // Modal: Tab stays inside it.
  for (let i = 0; i < 4; i++) await page.keyboard.press("Tab");
  expect(await dialog.evaluate((d) => d.contains(document.activeElement))).toBe(true);
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await expect(close).toBeFocused();
  await close.click();
  await expect(remember).toBeChecked();
  await page.mouse.click(4, 150);
  await expect(dialog).toBeHidden();
  // A browser without `closedby` does the same.
  await page.locator("[data-closer]").evaluate((d) => d.removeAttribute("closedby"));
  await close.click();
  await dialog.getByRole("heading").click();
  await expect(dialog).toBeVisible();
  await page.mouse.click(4, 150);
  await expect(dialog).toBeHidden();
  await expect(win(page)).not.toHaveAttribute("data-minimised", /.*/);
});

test("closing to the tray keeps the song playing; closing featherplay stops it", async ({ page }) => {
  await page.route("**/music/**", (r) => r.abort());
  await page.goto("/#app");
  await wake(page);
  await replica(page).locator(".bar .fp-play").click();
  await caption(page, /^Close/).click();
  // With a song playing the question is about it.
  const asks = page.getByRole("dialog", { name: "Keep listening?" });
  await expect(asks).toHaveAccessibleDescription(`${opening.title} · ${opening.artist}`);
  // It keeps to that song while it is asked, whatever comes on.
  await replica(page).locator('[data-act="next"]').first().evaluate((el: HTMLElement) => el.click());
  await expect(replica(page)).not.toHaveAttribute("data-song", opening.id);
  await expect(asks).toHaveAccessibleDescription(`${opening.title} · ${opening.artist}`);
  await asks.getByRole("button", { name: "Keep playing in the tray" }).click();
  await expect(win(page)).toHaveAttribute("data-minimised", "");
  await expect(page.locator("html")).toHaveAttribute("data-playing", "true");
  // Open the song menu at the narrowest width that has one, where it also serves as the tray.
  // (A phone's header has none: phone.spec.ts has its way back to the window.)
  await page.setViewportSize({ width: 761, height: 812 });
  const queue = page.locator("[data-site-bar] [data-np]");
  await queue.click();
  // Include the decorative logo in the text check. A second label inside it
  // would spill into the queue without changing the accessible name.
  const show = page.locator("#fly-song [data-show-window]");
  await expect(show).toBeVisible();
  await expect(show).toHaveText("Show featherplay’s window");
  await expect(show).toHaveAccessibleName("Show featherplay’s window");
  await page.reload();
  await wake(page);
  await replica(page).locator(".bar .fp-play").click();
  await caption(page, /^Close/).click();
  await page.getByRole("dialog").getByRole("button", { name: "Close featherplay" }).click();
  await expect(win(page)).toHaveAttribute("data-minimised", "");
  await expect(page.locator("html")).toHaveAttribute("data-playing", "false");
  await queue.click();
  await expect(show).toHaveText("Open featherplay");
  await expect(show).toHaveAccessibleName("Open featherplay");
});

test("the wheel over the window scrolls the page until the visitor clicks into it", async ({ page }) => {
  // The window still (no scroll story), so the wheel's effect on the page is plain to see.
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/#app");
  await wake(page);
  const origin = await page.evaluate(() => scrollY);
  const lines = (await replica(page).locator("[data-lyrics]").boundingBox())!;
  await page.mouse.move(lines.x + lines.width / 2, lines.y + lines.height / 2);
  await page.mouse.wheel(0, 300);
  await expect.poll(() => page.evaluate(() => scrollY)).toBeGreaterThan(origin + 100);
  await page.locator("#app").evaluate((el) => el.scrollIntoView());
  await expect.poll(() => page.evaluate(() => scrollY)).toBe(origin);
  // Clicked into: the wheel is the app's (the lyrics move), the page stays.
  await page.mouse.click(lines.x + 4, lines.y + lines.height - 20);
  const shift = () => replica(page).locator("[data-lines]").evaluate((el) => getComputedStyle(el).transform);
  const t0 = await shift();
  await page.mouse.wheel(0, 200);
  await expect.poll(shift).not.toBe(t0);
  expect(await page.evaluate(() => scrollY)).toBe(origin);
});

test("a selection in the window moves with it: its drawn pieces follow a drag", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  // The song's title in the window, selected.
  const sel = () =>
    page.evaluate(() => {
      const r = document.getSelection()!.getRangeAt(0).getBoundingClientRect();
      const p = document.querySelector(".sel-layer > span")!.getBoundingClientRect();
      return { dx: Math.abs(p.left - r.left), dy: Math.abs(p.top - r.top) };
    });
  await page.evaluate(() => {
    const el = document.querySelector("[data-window] [data-replica] .np-title")!;
    const r = document.createRange();
    r.selectNodeContents(el);
    document.getSelection()!.removeAllRanges();
    document.getSelection()!.addRange(r);
  });
  await expect(page.locator(".sel-layer > span").first()).toBeVisible();
  await page.waitForTimeout(300);
  await expect.poll(async () => ((at) => at.dx + at.dy)(await sel())).toBeLessThan(12);
  const at = await sel();
  const bar = await grip(page);
  await page.mouse.move(bar.x + 5, bar.y + bar.height / 2);
  await page.mouse.down();
  await page.mouse.move(bar.x - 200, bar.y + 120, { steps: 6 });
  await page.mouse.up();
  await page.waitForTimeout(300);
  await expect.poll(async () => ((after) => Math.abs(after.dx - at.dx) + Math.abs(after.dy - at.dy))(await sel())).toBeLessThan(3);
});

for (const [scheme, want] of [["light", "rgba(46, 39, 30, 0.38)"], ["dark", "rgba(5, 8, 19, 0.41)"]] as const) {
  test(`the close question dims the page by the theme's own scrim (${scheme})`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: scheme });
    await page.goto("/#app");
    await wake(page);
    await caption(page, /^Close/).click();
    const dialog = page.getByRole("dialog", { name: "Keep featherplay running?" });
    await expect(dialog).toBeVisible();
    expect(await dialog.evaluate((d) => getComputedStyle(d, "::backdrop").backgroundColor)).toBe(want);
  });
}

test("the close question holds the page: the app's scene doesn't run on behind it", async ({ page }) => {
  await page.goto("/#app");
  await wake(page);
  await caption(page, /^Close/).click();
  const dialog = page.getByRole("dialog", { name: "Keep featherplay running?" });
  await expect(dialog).toBeVisible();
  const y = await page.evaluate(() => scrollY);
  await page.mouse.move(300, 700);
  await page.mouse.wheel(0, 600);
  await page.waitForTimeout(500);
  expect(await page.evaluate(() => scrollY)).toBe(y);
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await page.mouse.wheel(0, 600);
  await expect.poll(() => page.evaluate(() => scrollY)).toBeGreaterThan(y);
});
