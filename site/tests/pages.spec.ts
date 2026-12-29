import { expect, test } from "@playwright/test";

// The supporting pages on the system: the same bar as the home page, its sections
// as links back to the home page's (no song, no tray icon, no desktop menu: there is no app
// here), the same footer, and the page's own skip link.
test.use({ viewport: { width: 1440, height: 900 } });

for (const path of ["/method", "/credits", "/join", "/a-page-that-is-not-there"]) {
  test(`${path}: the bar is the home page's, without the app, and it leads home`, async ({ page }) => {
    await page.goto(path);
    const bar = page.locator("[data-site-bar]");
    await expect(bar).toHaveAttribute("data-state", "docked");
    await expect(bar.getByRole("link", { name: "featherplay, home" })).toHaveAttribute("href", "/");
    for (const [name, href] of [
      ["The app", "/#app"],
      ["Numbers", "/#light"],
      ["Lyrics", "/#lyrics"],
      ["Features", "/#kept"],
      ["Questions", "/#questions"],
      ["Download", "/#download"],
    ]) {
      await expect(bar.getByRole("link", { name, exact: true })).toHaveAttribute("href", href);
    }
    await expect(bar.locator("[data-np], [data-tray], [data-ctx]")).toHaveCount(0);
    await expect(bar.locator("[data-clock]")).toBeHidden();
    await expect(bar.locator(".bn")).toBeVisible();
    await expect(page.locator("footer.foot")).toBeVisible();
    // It floats once the page moves, and its theme toggle works.
    await page.evaluate(() => scrollTo(0, 400));
    await expect(bar).toHaveAttribute("data-state", "capsule");
    await page.evaluate(() => scrollTo(0, 0));
    await expect(bar).toHaveAttribute("data-state", "docked");
    await page.setViewportSize({ width: 360, height: 780 });
    await expect(bar.locator(".bn")).toBeVisible();
    await expect(bar.getByRole("button", { name: "Sections" })).toBeVisible();
    const theme = await page.locator("html").getAttribute("data-theme");
    await bar.locator("[data-theme-toggle]").click();
    await expect(page.locator("html")).not.toHaveAttribute("data-theme", theme!);
    // The browser's own menu stays: no app here to have one.
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.mouse.click(1300, 700, { button: "right" });
    await expect(page.getByRole("menu", { name: "Desktop" })).toHaveCount(0);
  });
}

test("the 404 is the page's own words and two ways on, both in view on the first screen, with no window drawn", async ({ page }) => {
  for (const width of [1440, 390, 320]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto("/a-page-that-is-not-there");
    const main = page.locator("main");
    await expect(main.locator("h1")).toHaveText("Not in the queue");
    for (const name of ["Back to featherplay", "Download"]) await expect(main.getByRole("link", { name }), `${width} ${name}`).toBeInViewport();
    const links = main.getByRole("navigation").getByRole("link");
    await expect(links).toHaveCount(5);
    expect(await links.evaluateAll(rows => rows.every(row =>
      [...row.querySelectorAll("span")].every(el => el.scrollWidth <= el.clientWidth + 1)
    ))).toBe(true);
    await expect(page.locator(".nf-win, [data-replica], [data-laptop]")).toHaveCount(0);
  }
});

test("/credits credits the handwriting's face, with its licence beside the font", async ({ page, request }) => {
  await page.goto("/credits");
  const type = page.locator("#type");
  await expect(type).toContainText("Reenie Beanie by James Grieshaber");
  const href = await type.getByRole("link", { name: "licence" }).nth(1).getAttribute("href");
  expect(href).toBe("/fonts/reenie-beanie-OFL.txt");
  const res = await request.get(href!);
  expect(res.status()).toBe(200);
  expect(await res.text()).toContain("SIL OPEN FONT LICENSE Version 1.1");
});

test("a narrow window can read and copy a room code and open it directly in featherplay", async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "clipboard", { value: { writeText: async (code: string) => { document.body.dataset.copied = code; } } });
  });
  await page.setViewportSize({ width: 320, height: 640 });
  await page.goto("/join#ABCD-2345");
  const card = page.getByRole("region", { name: "Your room" });
  await expect(card).toBeVisible();
  await expect(card.locator("[data-join-code]")).toHaveText("ABCD-2345");
  await expect(card.locator("[data-join-code]")).toBeInViewport();
  await expect(card.getByRole("link", { name: "Open in featherplay" })).toHaveAttribute("href", "featherplay://join/ABCD-2345");
  await card.getByRole("button", { name: "Copy the code" }).click();
  await expect(page.locator("body")).toHaveAttribute("data-copied", "ABCD-2345");
  await expect(card.getByRole("status")).toHaveText("Code copied");
  await expect(card).toContainText(/From Listen\stogether in the header/);
  await expect(card).not.toContainText("song menu");

  // A second fragment invite in this tab doesn't reload the document.
  await page.goto("/join#EFGH-6789");
  await expect(card.locator("[data-join-code]")).toHaveText("EFGH-6789");
  await expect(card.getByRole("status")).toBeEmpty();
  await expect(card.getByRole("link", { name: "Open in featherplay" })).toHaveAttribute("href", "featherplay://join/EFGH-6789");
  await card.getByRole("button", { name: "Copy the code" }).click();
  await expect(page.locator("body")).toHaveAttribute("data-copied", "EFGH-6789");

  await page.getByRole("link", { name: "Back to top" }).click();
  await expect(page).toHaveURL(/#EFGH-6789$/);
  await page.goto("/join#invalid");
  await expect(card.locator("[data-join-code]")).toHaveText("No code here");
  await expect(card.locator("[data-join-open], [data-join-copy]").filter({ visible: true })).toHaveCount(0);
  await page.goBack();
  await expect(card.locator("[data-join-code]")).toHaveText("EFGH-6789");
});

test("the measurements index can take a phone straight to a result", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto("/method");
  await page.locator("summary").filter({ hasText: "On this page" }).click();
  await page.getByRole("link", { name: "Click to sound", exact: true }).click();
  await expect(page.locator("#click")).toBeInViewport();
});

test.describe("on a phone, where the app doesn't run", () => {
  test.use({
    viewport: { width: 390, height: 844 },
    userAgent: "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1",
  });

  for (const shares of [true, false]) {
    test(`an invitation goes on to a computer: ${shares ? "shared" : "copied"}`, async ({ page }) => {
      await page.addInitScript((shares) => {
        const keep = async (said: string) => void (document.body.dataset.sent = said);
        Object.defineProperty(navigator, "share", { value: shares ? ({ url }: ShareData) => keep(url!) : undefined });
        Object.defineProperty(navigator, "clipboard", { value: { writeText: keep } });
      }, shares);
      await page.goto("/join#ABCD-2345");
      const card = page.getByRole("region", { name: "Your room" });
      await expect(card.getByRole("link", { name: /Open in featherplay|Download/ })).toHaveCount(0);
      await expect(card).toContainText("featherplay runs on Windows and Linux.");
      await card.getByRole("button", { name: shares ? "Share invite link" : "Copy invite link" }).click();
      await expect(page.locator("body")).toHaveAttribute("data-sent", /\/join#ABCD-2345$/);
      if (!shares) await expect(card).toContainText("Link copied.");
      // Without a code there is nothing to pass on.
      await page.goto("/join#invalid");
      await expect(card.getByRole("button")).toHaveCount(0);
    });
  }

  test("the bar has no installer to press: the files are among the sections, as on the home page", async ({ page }) => {
    await page.goto("/method");
    const bar = page.locator("[data-site-bar]");
    await expect(bar.getByRole("link", { name: "Download", exact: true })).toHaveCount(0);
    // (Nor further down, in the capsule.)
    await page.evaluate(() => scrollTo(0, 900));
    await expect(bar).toHaveAttribute("data-state", "capsule");
    await expect(bar.getByRole("link", { name: "Download", exact: true })).toHaveCount(0);
    await bar.getByRole("button", { name: "Sections" }).click();
    await expect(bar.getByRole("link", { name: "Files for your computer" })).toHaveAttribute("href", "/#download");
  });
});
