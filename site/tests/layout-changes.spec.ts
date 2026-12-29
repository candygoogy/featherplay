import { expect, test } from "./test";

const phone = { width: 390, height: 844 };
const desktop = { width: 1600, height: 950 };

test("the release links work while the phone script is missing and a retry opens the files", async ({ page }) => {
  await page.setViewportSize(phone);
  const chunk = /\/_astro\/phone\.[^/]+\.js$/;
  let offline = true;
  await page.route(chunk, (route) => offline ? route.abort() : route.continue());
  const failed = () => page.waitForEvent("requestfailed", (request) => chunk.test(request.url()));
  await Promise.all([failed(), page.goto("/#download")]);
  const files = page.locator("#download [data-detail=files]");
  await Promise.all([failed(), files.click()]);
  const links = page.locator("#download [data-release-link]:visible");
  await expect(links).toHaveCount(6);
  const urls = await links.evaluateAll((list) => list.map((a) => (a as HTMLAnchorElement).href));
  offline = false;
  await files.click();
  const sheet = page.getByRole("dialog", { name: "Desktop files" });
  await expect(sheet).toBeVisible();
  for (const url of urls) await expect(sheet.locator(`a[href="${url}"]`).first()).toBeVisible();
  await expect(links).toHaveCount(0);
});

test("a phone's downloads are one row while its script is on the way", async ({ page }) => {
  await page.setViewportSize(phone);
  let release!: () => void;
  const held = new Promise<void>((done) => (release = done));
  await page.route(/\/_astro\/phone\.[^/]+\.js$/, async (route) => (await held, route.continue()));
  await page.goto("/#download", { waitUntil: "domcontentloaded" });
  const links = page.locator("#download [data-release-link]:visible");
  await expect(page.locator("#download [data-detail=files]")).toBeVisible();
  await expect(links).toHaveCount(0);
  release();
  await expect(page.locator("#download [data-detail=files]")).toBeVisible();
  await expect(links).toHaveCount(0);
});

test("a phone's downloads are a list where the page's own scripts never come", async ({ page }) => {
  await page.setViewportSize(phone);
  await page.route(/\/_astro\/(?!boot\.).+\.js$/, (route) => route.abort());
  await page.goto("/#download");
  await expect(page.locator("#download [data-release-link]:visible")).toHaveCount(6);
});

test("a cleared queue stays cleared on the phone and after a paused skip", async ({ page }) => {
  await page.setViewportSize(desktop);
  await page.goto("/#app");
  const win = page.locator("[data-window]");
  await win.locator("[data-act=clear]").click();
  await expect(win.locator("[data-up-empty]")).toBeVisible();
  await page.setViewportSize(phone);
  await page.locator("[data-shape-switch] label:has([value=queue])").click();
  await expect(win.locator("[data-up-empty]")).toBeVisible();
  const caption = page.locator("[data-tour-say]");
  await expect.soft(caption).toHaveText("That’s the last song in the queue.");
  const current = win.locator("[data-tab-panel=next] li:not([hidden]) [data-row]");
  const song = await current.getAttribute("data-row");
  for (const action of ["next", "previous"]) {
    if (action === "next") await page.locator(".dock [data-do=next]").click();
    else {
      await page.locator(".dock [data-player]").click();
      await page.locator("#player [data-do=previous]").click();
      await page.keyboard.press("Escape");
    }
    await expect(current).toHaveCount(1);
    await expect(current).toHaveAttribute("data-row", song!);
    await expect(win.locator("[data-up-empty]")).toBeVisible();
    await expect(caption).toHaveText("That’s the last song in the queue.");
  }
});

test("a minimised window gains its own tray only while the bar has none", async ({ page }) => {
  await page.setViewportSize(desktop);
  await page.goto("/#app");
  await page.locator("[data-window] [data-act=minimise]").click();
  const tray = page.locator("[data-gone-tray]");
  await expect(page.locator("[data-win-gone]")).toHaveAttribute("data-on", "tray");
  await page.setViewportSize(phone);
  await expect(page.locator("[data-shape-switch] [value=tray]")).toBeChecked();
  await expect(tray).toBeVisible();
  await expect(tray).toHaveJSProperty("tabIndex", 0);
  await page.setViewportSize(desktop);
  await expect(tray).toBeHidden();
  await expect(tray).toHaveJSProperty("tabIndex", -1);
});

test("a malformed fragment leaves the phone player and FAQ links working", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.setViewportSize(phone);
  await page.goto("/#40%");
  await page.locator(".dock [data-player]").click();
  await expect(page.locator("#player")).toBeVisible();
  await page.keyboard.press("Escape");
  await page.setViewportSize(desktop);
  await page.goto("/?desktop#%FF");
  await page.goto("/?desktop#%6Ffficial");
  await expect(page.locator("#official")).toHaveJSProperty("open", true);
  expect(errors).toEqual([]);
});

test("a shared stop opens at its content on the plain page", async ({ page }) => {
  for (const [viewport, reducedMotion] of [[desktop, "reduce"], [{ width: 360, height: 225 }, "no-preference"]] as const) {
    await page.emulateMedia({ reducedMotion });
    await page.setViewportSize(viewport);
    await page.goto(`/?width=${viewport.width}#journey-memory`);
    await expect(page.locator(".journey .icon h2")).toBeInViewport();
  }
});

test("print lays out the stops together without the pinned bar or scroll path", async ({ page }) => {
  await page.setViewportSize(desktop);
  await page.goto("/");
  await expect(page.locator("html")).toHaveAttribute("data-journey-live", "");
  await page.emulateMedia({ media: "print" });
  await expect(page.locator(".j-stage")).toHaveCSS("position", "static");
  await expect(page.locator("#app [data-pin]")).not.toHaveCSS("position", "sticky");
  await expect(page.locator("[data-site-bar]")).toBeHidden();
  await expect(page.locator(".journey .icon h2")).toBeVisible();
  const heights = await page.evaluate(() => [".journey", ".j-stage"].map((s) => document.querySelector(s)!.clientHeight));
  expect(heights[0]).toBe(heights[1]);
});

for (const state of ["on its way", "missing"])
  test(`with the phone's script ${state} there is one song bar on a screen and every question can be read`, async ({ page }) => {
    await page.setViewportSize(phone);
    let failed = 0;
    await page.route(/\/_astro\/phone\.[^/]+\.js$/, (route) => (state === "missing" ? (failed++, route.abort()) : undefined));
    // (Held back, it keeps the page from being called loaded in Firefox and WebKit.)
    await page.goto("/", { waitUntil: "domcontentloaded" });
    if (state === "missing") await expect.poll(() => failed).toBeGreaterThan(0);
    await expect(page.locator("div.dock")).toBeVisible();
    for (const part of ["#app", "#yours"]) {
      await page.locator(part).scrollIntoViewIfNeeded();
      const win = page.locator(`${part} .replica`).first();
      await expect(win).toHaveAttribute("data-transport", "external");
      await expect(win.locator(".bar")).toBeHidden();
    }
    if (state !== "missing") return;
    await page.locator('[data-faq-index] a[href="#q-use"]').click();
    for (const group of await page.locator(".faq-group").all()) await expect(group).toBeVisible();
    const question = page.locator("#q-use details").first();
    await question.locator("summary").click();
    await expect(question.locator(".answer")).toBeVisible();
    await expect(page.locator("#light tbody tr:visible")).toHaveCount(await page.locator("#light tbody tr").count());
  });

test("without the script that readies the page nothing plays, for want of a way to stop it", async ({ page }) => {
  await page.setViewportSize(phone);
  await page.route(/\/_astro\/boot\.[^/]+\.js$/, (route) => route.abort());
  await page.goto("/");
  await expect(page.locator("div.dock")).toBeHidden();
  const cover = page.locator(".sleeves [data-song]").first();
  await cover.scrollIntoViewIfNeeded();
  await cover.click({ force: true });
  await page.waitForTimeout(300);
  expect(await page.evaluate(() => document.documentElement.dataset.playing)).toBeUndefined();
  await expect(page.locator("#download [data-release-link]:visible")).toHaveCount(6);
});

for (const [name, at, opener] of [["the player", "/", ".dock [data-player]"], ["the files", "/#download", "#download [data-detail=files]"]] as const)
  test(`a phone turned before its script is here isn't answered with ${name} over a desktop's page`, async ({ page }) => {
    await page.setViewportSize(phone);
    let release!: () => void;
    const held = new Promise<void>((done) => (release = done));
    await page.route(/\/_astro\/phone\.[^/]+\.js$/, async (route) => (await held, route.continue()));
    await page.goto(at, { waitUntil: "domcontentloaded" });
    await expect(page.locator("#yours .replica").first()).toHaveAttribute("data-transport", "external");
    await page.locator(opener).click();
    await page.setViewportSize({ width: 844, height: 390 });
    await expect(page.locator("#yours .replica").first()).toHaveAttribute("data-transport", "own");
    const came = page.waitForResponse(/\/_astro\/phone\.[^/]+\.js$/);
    release();
    await came;
    await page.waitForTimeout(400);
    await expect(page.locator("dialog[open]")).toHaveCount(0);
    // Back again it opens as ever, once.
    await page.setViewportSize(phone);
    await page.waitForTimeout(300);
    await expect(page.locator("dialog[open]")).toHaveCount(0);
    await page.locator(opener).click();
    await expect(page.locator("dialog[open]")).toHaveCount(1);
  });

test("a shared stop opens at its content where the page can't place it by anchor", async ({ page }) => {
  await page.route("**/*.css", async (route) => {
    const answer = await route.fetch();
    await route.fulfill({ response: answer, body: (await answer.text()).replaceAll("anchor(", "no-anchor(") });
  });
  await page.addInitScript(() => {
    const supports = CSS.supports.bind(CSS) as (...a: string[]) => boolean;
    CSS.supports = (...a: string[]) => !a[0].includes("anchor(") && supports(...a);
  });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.setViewportSize(desktop);
  await page.goto("/#journey-memory");
  await expect(page.locator(".journey .icon h2")).toBeInViewport();
});

for (const [from, tap, place] of [
  ["/#questions", '[data-faq-index] a[href="#q-use"]', "#q-use"],
  ["/#privacy", '#leaves a[href="#connects"]', "#connects"],
  ["/#light", "", "#light"],
  ["/#q-use", "", "#q-use"],
] as const)
  test(`the phone's script failing late leaves the reader at ${place} (${tap ? "a link" : "as the page"} from ${from})`, async ({ page }) => {
    await page.setViewportSize(phone);
    let fail!: () => void;
    const held = new Promise<void>((done) => (fail = done));
    await page.route(/\/_astro\/phone\.[^/]+\.js$/, async (route) => (await held, route.abort()));
    await page.goto(from, { waitUntil: "domcontentloaded" });
    await expect(page.locator("#yours .replica").first()).toHaveAttribute("data-transport", "external");
    await page.waitForTimeout(500);
    if (tap) await page.locator(tap).first().click();
    await page.waitForTimeout(tap ? 400 : 0);
    fail();
    await expect(page.locator("html")).toHaveAttribute("data-phone-less", "");
    await page.waitForTimeout(600);
    const top = await page.locator(place).evaluate((e) => e.getBoundingClientRect().top);
    expect(top).toBeGreaterThan(-60);
    expect(top).toBeLessThan(300);
    if (place === "#connects") await expect(page.locator(`${place} .answer`)).toBeInViewport();
  });

test("a reader who has moved on isn't taken back to a link when the phone's script fails", async ({ page }) => {
  await page.setViewportSize(phone);
  let fail!: () => void;
  const held = new Promise<void>((done) => (fail = done));
  await page.route(/\/_astro\/phone\.[^/]+\.js$/, async (route) => (await held, route.abort()));
  await page.goto("/#questions", { waitUntil: "domcontentloaded" });
  await expect(page.locator("#yours .replica").first()).toHaveAttribute("data-transport", "external");
  await page.mouse.move(200, 400);
  await page.mouse.wheel(0, -500);
  await page.waitForTimeout(500);
  const top = () => page.locator("#questions").evaluate((e) => Math.round(e.getBoundingClientRect().top));
  const was = await top();
  expect(was).toBeGreaterThan(300);
  fail();
  await expect(page.locator("html")).toHaveAttribute("data-phone-less", "");
  await page.waitForTimeout(500);
  expect(Math.abs((await top()) - was)).toBeLessThan(40);
});

test("a step back before the phone's script fails isn't undone by it", async ({ page }) => {
  await page.setViewportSize(phone);
  let fail!: () => void;
  const held = new Promise<void>((done) => (fail = done));
  await page.route(/\/_astro\/phone\.[^/]+\.js$/, async (route) => (await held, route.abort()));
  await page.goto("/#privacy", { waitUntil: "domcontentloaded" });
  await expect(page.locator("#yours .replica").first()).toHaveAttribute("data-transport", "external");
  await page.waitForTimeout(500);
  const top = () => page.locator("#privacy").evaluate((e) => Math.round(e.getBoundingClientRect().top));
  const was = await top();
  await page.locator('#leaves a[href="#connects"]').first().click();
  await page.waitForTimeout(900);
  await page.evaluate(() => history.back());
  await expect.poll(async () => Math.abs((await top()) - was)).toBeLessThan(4);
  await page.waitForTimeout(300);
  fail();
  await expect(page.locator("html")).toHaveAttribute("data-phone-less", "");
  await page.waitForTimeout(600);
  expect(Math.abs((await top()) - was)).toBeLessThan(40);
  await expect(page.locator("#connects")).toHaveJSProperty("open", false);
});

test("the phone's script coming at the second try answers what was pressed, and nothing from before", async ({ page }) => {
  await page.setViewportSize(phone);
  let offline = true;
  await page.route(/\/_astro\/phone\.[^/]+\.js$/, (route) => (offline ? route.abort() : route.continue()));
  await page.goto("/#connects");
  await expect(page.locator("html")).toHaveAttribute("data-phone-less", "");
  await expect(page.locator("#connects")).toHaveJSProperty("open", true);
  await page.locator("#connects summary").click();
  offline = false;
  await page.locator("div.dock [data-player]").click();
  await expect(page.locator("#player")).toBeVisible();
  await expect(page.locator("dialog[open]")).toHaveCount(1);
  await page.keyboard.press("Escape");
  await expect(page.locator("dialog[open]")).toHaveCount(0);
  await expect(page.locator("html")).not.toHaveAttribute("data-phone-less", /.*/);
});

test("the phone's script failing, and coming after all, moves nothing that is being read", async ({ page }) => {
  await page.setViewportSize(phone);
  let fail!: () => void;
  let offline = true;
  const held = new Promise<void>((done) => (fail = done));
  await page.route(/\/_astro\/phone\.[^/]+\.js$/, async (route) => (await held, offline ? route.abort() : route.continue()));
  await page.goto("/#download", { waitUntil: "domcontentloaded" });
  await expect(page.locator("#yours .replica").first()).toHaveAttribute("data-transport", "external");
  const title = page.locator("#lyrics h2").first();
  await title.evaluate((e) => (e.scrollIntoView({ behavior: "instant" }), scrollBy(0, -200)));
  await page.keyboard.press("Shift");
  await page.waitForTimeout(500);
  const top = () => title.evaluate((e) => Math.round(e.getBoundingClientRect().top));
  const was = await top();
  fail();
  await expect(page.locator("html")).toHaveAttribute("data-phone-less", "");
  await page.waitForTimeout(400);
  expect(Math.abs((await top()) - was), "failed").toBeLessThan(5);
  offline = false;
  await page.locator("div.dock [data-player]").click();
  await expect(page.locator("#player")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.locator("dialog[open]")).toHaveCount(0);
  expect(Math.abs((await top()) - was), "come after all").toBeLessThan(5);
});
