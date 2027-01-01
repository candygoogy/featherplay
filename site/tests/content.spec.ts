import { expect, test } from "@playwright/test";
import { downloadOptions, linuxPackages, release, sizeLabel } from "../src/data/release";

// Copy and release data are the same in every engine. Interaction and layout stay in sections.spec.ts.
/** Apostrophes as the README writes them, spaces as one. */
const plain = (s: string) => s.replace(/’/g, "'").replace(/\s+/g, " ");

// The site says what the repo's README says. Closed answers are in the HTML: textContent.
test("the questions and the sections say what the README says", async ({ page }) => {
  await page.goto("/");
  const text = async (sel: string) => plain(await page.locator(sel).evaluate((el) => el.textContent!));
  for (const selector of ['[data-opening] [data-still="icon"] .copy', "#app .memory", "#light .memory"]) {
    const claim = await text(selector);
    expect(claim).toMatch(/window minimised/i);
    expect(claim).not.toContain("in the tray");
  }
  expect(await text("#after-app")).not.toMatch(/\d+ MB/);
  const q = await text("#questions");
  for (const t of [
    "doesn't read your password; the code is open",
    "Use Microsoft Edge, Use Google Chrome, Use Brave or Use Vivaldi",
    "another channel of Chrome, Edge or Brave, or Yandex Browser",
    "Sign out",
    "ListenBrainz token",
    "experimental Linux build",
    "Linux has no sign-in window",
    "on Linux in your desktop's keyring",
    "Look up YouTube directly in Settings > Network",
    "then close the browser",
    "its entry for starting when you sign in",
    "title, artist, album and length",
    "only while lyrics are on screen",
    "first four characters of a hash",
    "through the Discord app on your own PC",
    "SHA256",
    "at most once a day",
    "Without signing in, featherplay searches",
    "Opus",
    "Settings > Sound > Streaming quality",
    "YouTube Music Premium",
    "about 256 kbps",
    "falls back to High",
    "Settings > Network",
    "port 9863",
    "type browse in its filter",
    "right-click the browse request",
    "a .deb (Ubuntu, Debian), an .rpm (Fedora, openSUSE)",
    "sudo zypper remove featherplay",
    "featherplay's own title bar",
    "The relay shares the song, position, play or pause",
    "checks the invite with the relay before you confirm",
    "DLNA",
  ]) {
    expect(q, t).toContain(t);
  }
  expect(q).not.toContain("There's no macOS or Linux version");
  expect(q).not.toContain("the services you turn on, nothing else");
  // Signing in in a browser: the browser closed by the visitor, then the session read.
  expect(q).toContain("Once it has closed, featherplay opens that profile again without a window");
  const kept = await text("#kept");
  expect(kept).toContain("checks the invite with the relay before they join");
  expect(kept).not.toContain("Nothing connects until you join");
  expect(kept).toContain("past halfway");
  expect(q).toContain("They need to accept a token");
  expect(q).not.toContain("never the music itself");
  expect(kept).toContain("Network playback is experimental");
  expect(kept).toContain("remember");
  expect(kept).toContain("clears after a minute");
  for (const t of ["Listen together", "Play on speakers", "Playlist tools", "Listening filters"]) {
    expect(kept, t).toContain(t);
  }
  const lyrics = await text("#lyrics");
  expect(lyrics).toContain("reading in Latin letters lights up with the voice");
  expect(lyrics).toContain("the translation stays below it. Long lines turn a phrase at a time");
  expect(q).toContain("0.5× to 2× in 1% steps");
  expect(lyrics).toContain("by tapping");
  expect(lyrics).toContain("karaoke");
  const yours = await text("#yours");
  expect(yours).toContain("Bars or Line visualizer");
  expect(yours).toContain("80% to 150% zoom");
  expect(yours).toContain("High contrast");
  const out = await text("[data-out]");
  expect(out.toLowerCase()).toContain("small relay for listen together");
  expect(out).toContain("your own browser, which you close when you're in");
});

test("the download card: the version, Windows 10 and 11, each way to get it with its size", async ({ page }) => {
  await page.goto("/");
  const card = page.locator("[data-download-card]");
  await expect(card.locator("[data-version]")).toHaveText(release.version);
  await expect(card).toContainText("Windows 10 and 11, 64-bit");
  const options = downloadOptions();
  const rows = card.locator("[data-download-option]");
  await expect(rows).toHaveCount(options.length);
  for (const [i, o] of options.entries()) {
    const row = rows.nth(i);
    await expect(row).toHaveAttribute("data-download-option", o.id);
    await expect(row.locator("[data-size]")).toHaveText(sizeLabel(o.file).replace(" ", " "));
    const link = row.getByRole("link", { name: o.action });
    await expect(link).toHaveAttribute("href", o.file.url);
    if (o.primary) await expect(link).not.toHaveClass(/tonal/);
    else await expect(link).toHaveClass(/tonal/);
    await expect(row).toContainText(o.file.name);
  }
  await expect(card.locator('[data-download-option="installer"]')).toContainText(/recommended/i);
  await expect(page.locator("#download").getByRole("link", { name: /all releases and checksums/i })).toHaveAttribute("href", release.url);
});

test("Linux has its own row outside the Windows card: experimental, the AppImage, the rest pointed to", async ({ page }) => {
  await page.goto("/");
  const linux = page.locator("#download [data-download-linux]");
  expect(await linux.evaluate((el) => !!el.closest("[data-download-card]"))).toBe(false);
  await expect(linux).toContainText("Also for Linux, experimental");
  const appImage = release.linux!.appImage;
  const get = linux.getByRole("link", { name: "Download the AppImage" });
  await expect(get).toHaveAttribute("href", appImage.url);
  await expect(get).toHaveClass(/tonal/);
  await expect(linux).toContainText(appImage.name);
  await expect(linux.getByRole("link", { name: "release page" })).toHaveAttribute("href", release.linux!.page);
  await expect(linux.getByRole("link", { name: "README" })).toHaveAttribute("href", "https://github.com/candygoogy/featherplay#linux-experimental");
  await expect(linux).toContainText("glibc 2.35");
  await expect(linux).toContainText("Weekly tests also cover openSUSE Leap 16.0 and Tumbleweed");
  // The packages, once the release has them (release.ts's deb and rpm), link straight to
  // their files; until then the row names none.
  const packages = linuxPackages(release.linux!);
  await expect(linux.locator("[data-package]")).toHaveCount(packages.length);
  for (const p of packages) {
    await expect(linux.getByRole("link", { name: p.label, exact: true })).toHaveAttribute("href", p.file.url);
    await expect(linux).toContainText(`the ${p.label} for ${p.systems}`);
  }
  if (packages.length === 0) await expect(linux).not.toContainText(".deb");
});

test('the page never says "Ads" or offers to download music', async ({ page }) => {
  for (const path of ["/", "/method"]) {
    await page.goto(path);
    const text = await page.evaluate(() => document.body.innerText);
    expect(text).not.toMatch(/\bads?\b/i);
    expect(text).not.toMatch(/ad[- ]?block/i);
    expect(text).not.toMatch(/download (the |your )?(music|songs?|tracks?)/i);
  }
});
