import { existsSync, readdirSync } from "node:fs";
import { expect, test, type Page } from "@playwright/test";
import { wranglerPort } from "../playwright.config";
import { formatTime } from "../src/demo/player";
import { songs } from "../src/data/songs";

// The demo plays tracks under free licences, whole (the free song set):
// nothing loads until the visitor presses play, the clock and the lyrics keep to what's heard,
// the playing song's credit sits by the controls, and the sound stops with the clock when the
// tab is hidden.

/** Records every audio element the page plays, so a test can ask whether it's sounding. */
async function watchAudio(page: Page) {
  await page.addInitScript(() => {
    const w = window as unknown as { __audio: HTMLMediaElement[] };
    w.__audio = [];
    const play = HTMLMediaElement.prototype.play;
    HTMLMediaElement.prototype.play = function (this: HTMLMediaElement) {
      if (!w.__audio.includes(this)) w.__audio.push(this);
      return play.call(this);
    };
  });
}
const sounding = (page: Page) =>
  page.evaluate(() => (window as unknown as { __audio: HTMLMediaElement[] }).__audio.some((a) => !a.paused));
/** Loaded, playing and past its first placement. */
const underWay = (page: Page) =>
  page.evaluate(() => {
    const a = (window as unknown as { __audio: HTMLMediaElement[] }).__audio[0];
    return !!a && !a.paused && a.readyState >= 3 && !a.seeking && a.currentTime > 0;
  });

function musicRequests(page: Page) {
  const urls: string[] = [];
  page.on("request", (r) => {
    if (new URL(r.url()).pathname.startsWith("/music/")) urls.push(new URL(r.url()).pathname);
  });
  return urls;
}

const heroPlay = (page: Page) => page.locator("[data-window] .bar .fp-play").first();
const heroCredit = (page: Page) => page.locator("[data-stage] [data-credit]");

/** The clip's place (ms) and the window's highlighted line: its time and the next line's. */
const clipAndLine = (page: Page) =>
  page.evaluate(() => {
    const a = (window as unknown as { __audio: HTMLMediaElement[] }).__audio[0];
    const lines = [...document.querySelectorAll<HTMLElement>("[data-window] [data-lyrics] .line[data-at]")];
    const i = lines.findIndex((l) => l.dataset.state === "current");
    return {
      clipMs: a.currentTime * 1000,
      lineAt: i < 0 ? -1 : Number(lines[i].dataset.at),
      nextAt: i + 1 < lines.length ? Number(lines[i + 1].dataset.at) : Infinity,
    };
  });
/** The highlighted line is the one the clip is in (a step of the clock either side). */
async function lineFollowsClip(page: Page) {
  await expect
    .poll(async () => {
      const { clipMs, lineAt, nextAt } = await clipAndLine(page);
      return lineAt >= 0 && lineAt <= clipMs + 300 && nextAt > clipMs - 300;
    })
    .toBe(true);
}

test("pressing play loads the song's clip, and its credit sits by the controls", async ({ page }) => {
  await watchAudio(page);
  const music = musicRequests(page);
  await page.goto("/#app");
  const first = songs[0];
  // The credit is there for the loaded song from the start: title, artist, site, licence.
  await expect(heroCredit(page)).toBeVisible();
  await expect(heroCredit(page)).toContainText(`“${first.title}” by ${first.artist}`);
  for (const part of first.credit.flat()) {
    if (typeof part === "object" && part.href) await expect(heroCredit(page).getByRole("link", { name: part.text })).toHaveAttribute("href", part.href);
  }
  await heroPlay(page).click();
  await expect.poll(() => music).toContain(first.clip!.opus);
  await expect.poll(() => sounding(page)).toBe(true);
  // The sound switch is on, and mutes.
  const sound = page.locator("[data-stage] [data-sound]");
  await expect(sound).toBeVisible();
  await expect(sound).toHaveAttribute("aria-pressed", "true");

  // Another song: its clip, its credit.
  await page.locator("[data-window] [data-replica]").getByRole("button", { name: "Next", exact: true }).click();
  const second = songs[1];
  await expect.poll(() => music).toContain(second.clip!.opus);
  await expect(heroCredit(page)).toContainText(`“${second.title}” by ${second.artist}`);
  for (const player of ["[data-opening]", "[data-stage]"]) {
    // Every one of them (the opening has one more for a phone, and one on its credits' sheet).
    const links = await page.locator(`${player} [data-credit-all]`).all();
    expect(links.length).toBeGreaterThan(0);
    for (const link of links) await expect(link).toHaveAttribute("href", `/credits#${second.id}`);
  }
  // Only the playing song's clip loads, never the others.
  expect(music.every((u) => u === first.clip!.opus || u === second.clip!.opus)).toBe(true);
});

test("the Sound switch mutes and unmutes the clip", async ({ page }) => {
  await watchAudio(page);
  await page.goto("/#app");
  await heroPlay(page).click();
  const sound = page.locator("[data-stage] [data-sound]");
  // One icon at a time: the speaker while on, the struck speaker while muted.
  await expect(sound.locator("svg:visible")).toHaveCount(1);
  await sound.click();
  await expect(sound).toHaveAttribute("aria-pressed", "false");
  await expect(sound.locator("svg:visible")).toHaveCount(1);
  await expect.poll(() => page.evaluate(() => (window as unknown as { __audio: HTMLMediaElement[] }).__audio[0]?.muted)).toBe(true);
  await sound.click();
  await expect(sound).toHaveAttribute("aria-pressed", "true");
  await expect.poll(() => page.evaluate(() => (window as unknown as { __audio: HTMLMediaElement[] }).__audio[0]?.muted)).toBe(false);
});

test("the media keys' note asks for play first, for the sound while muted, then for the visitor's own keys", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await watchAudio(page);
  await page.goto("/#app");
  const stage = page.locator("#kept [data-keys-stage]");
  await expect(stage).toHaveAttribute("data-idle", "");
  await heroPlay(page).click();
  await expect.poll(() => underWay(page)).toBe(true);
  await expect(stage).not.toHaveAttribute("data-idle");
  await page.locator("[data-stage] [data-sound]").click();
  await expect(stage).toHaveAttribute("data-idle", "muted");
  await stage.scrollIntoViewIfNeeded();
  await expect(stage.locator(".n-keys-muted")).toBeVisible();
  await expect(stage.locator(".n-keys-first")).toBeHidden();
  await expect(stage.locator(".n-keys-own")).toBeHidden();
});

test("the lyric line follows the clip's time, from the start and after a seek", async ({ page }) => {
  await watchAudio(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/#app");
  await heroPlay(page).click();
  await expect.poll(() => underWay(page)).toBe(true);
  await lineFollowsClip(page);
  // A click on a later line seeks there: the clip moves, and the line stays the clip's.
  const target = page.locator("[data-window] [data-lyrics] .line[data-at]").nth(8);
  const at = Number(await target.getAttribute("data-at"));
  await target.evaluate((b: HTMLElement) => b.click());
  await expect.poll(async () => (await clipAndLine(page)).clipMs).toBeGreaterThanOrEqual(at);
  await expect.poll(() => underWay(page)).toBe(true);
  await lineFollowsClip(page);
  await page.waitForTimeout(1500);
  await lineFollowsClip(page);
});

/** Seeks the window's player with its seek bar, as a drag there would. Where the clip was sent (ms),
 *  read when the seek is made: it plays on as soon as it lands, and a slow machine can handle
 *  `seeked` seconds later. */
const seekTo = (page: Page, ms: number) =>
  page.locator("[data-window] [data-seek]").evaluate((el: HTMLInputElement, v) => new Promise<number>((there) => {
    const clip = (window as unknown as { __audio: HTMLMediaElement[] }).__audio[0];
    let at = NaN;
    clip.addEventListener("seeked", () => there(at), { once: true });
    el.value = String(v);
    el.dispatchEvent(new Event("input", { bubbles: true }));
    at = clip.currentTime * 1000;
  }), ms);
const playingSrc = (page: Page) =>
  page.evaluate(() => new URL((window as unknown as { __audio: HTMLMediaElement[] }).__audio[0]?.currentSrc || "about:blank").pathname);

test("the audio and lyrics follow forward and backward seeks on Cloudflare’s runtime", async ({ page }) => {
  await watchAudio(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto(`http://127.0.0.1:${wranglerPort}/#app`);
  await heroPlay(page).click();
  await expect.poll(() => underWay(page)).toBe(true);
  const first = songs[0];
  // Into the song's last chorus, far past where the old clip ended.
  const late = first.lyrics.at(-3)!.atMs - 1000;
  for (const target of [late, first.lyrics[3].atMs]) {
    expect(Math.abs((await seekTo(page, target)) - target)).toBeLessThan(2000);
    await expect.poll(() => underWay(page)).toBe(true);
    await lineFollowsClip(page);
    const start = (await clipAndLine(page)).clipMs;
    await expect.poll(async () => (await clipAndLine(page)).clipMs).toBeGreaterThan(start + 1000);
    await lineFollowsClip(page);
  }
  // The bar's time says where the sound is, of the song's whole length.
  await expect(page.locator("[data-window] [data-bar-duration]")).toHaveText(formatTime(first.durationMs));
});

test("at the song's end the next one starts, with its sound, its credit and its lines", async ({ page }) => {
  test.slow();
  await watchAudio(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/#app");
  await heroPlay(page).click();
  await expect.poll(() => underWay(page)).toBe(true);
  const [first, second] = songs;
  // Four seconds before the end: the sound runs out, and the next song takes over.
  await seekTo(page, first.durationMs - 4000);
  await expect.poll(() => playingSrc(page), { timeout: 15_000 }).toBe(second.clip!.opus);
  await expect(heroCredit(page)).toContainText(`“${second.title}” by ${second.artist}`);
  await expect.poll(() => underWay(page), { timeout: 10_000 }).toBe(true);
  // The clock started the new song with its sound, from the top.
  expect((await clipAndLine(page)).clipMs).toBeLessThan(6000);
  // Its first line comes, in step with the sound.
  await expect.poll(async () => (await clipAndLine(page)).clipMs, { timeout: second.lyrics[0].atMs + 5000 }).toBeGreaterThan(second.lyrics[0].atMs + 300);
  await lineFollowsClip(page);
});

test("a hidden tab stops the sound with the clock, and the song stays playing to go on when it shows", async ({ page }) => {
  await watchAudio(page);
  await page.goto("/#app");
  await heroPlay(page).click();
  await expect.poll(() => sounding(page)).toBe(true);
  const setHidden = (hidden: boolean) =>
    page.evaluate((h) => {
      Object.defineProperty(document, "visibilityState", { value: h ? "hidden" : "visible", configurable: true });
      Object.defineProperty(document, "hidden", { value: h, configurable: true });
      document.dispatchEvent(new Event("visibilitychange"));
    }, hidden);
  // Wait for the clip and its line to run together. Buffering on return would restart the
  // line on its own and hide a missed restart after the tab was away.
  const drift = () => page.locator("[data-window] [data-progress]:visible").evaluate((line) => {
    const clip = (window as unknown as { __audio: HTMLMediaElement[] }).__audio[0];
    if (clip.readyState < clip.HAVE_ENOUGH_DATA || !line.getAnimations().some((a) => a.playState === "running")) return Infinity;
    const fraction = new DOMMatrix(getComputedStyle(line).transform).a;
    return Math.abs(fraction * clip.duration - clip.currentTime);
  });
  await expect.poll(() => underWay(page)).toBe(true);
  await expect.poll(drift).toBeLessThan(0.5);
  await setHidden(true);
  await expect.poll(() => sounding(page)).toBe(false);
  await expect(page.locator("[data-window] [data-replica]")).toHaveAttribute("data-playing", "true");
  await page.waitForTimeout(1500);
  await setHidden(false);
  await expect.poll(() => sounding(page)).toBe(true);
  await expect.poll(() => underWay(page)).toBe(true);
  await expect.poll(drift).toBeLessThan(0.5);
});

test("scrolling on down the page keeps the song playing, as the app plays on in the tray", async ({ page }) => {
  await watchAudio(page);
  await page.goto("/#app");
  await heroPlay(page).click();
  await expect.poll(() => sounding(page)).toBe(true);
  await page.locator("#download").scrollIntoViewIfNeeded();
  await page.waitForTimeout(400);
  expect(await sounding(page)).toBe(true);
  await expect(page.locator("[data-window] [data-replica]")).toHaveAttribute("data-playing", "true");
});

test("while it plays, the clip is seeked only when the position jumps, not on the clock's ticks", async ({ page }) => {
  await watchAudio(page);
  await page.goto("/#app");
  await heroPlay(page).click();
  await expect.poll(() => underWay(page)).toBe(true);
  await page.evaluate(() => {
    const w = window as unknown as { __audio: HTMLMediaElement[]; __seeks: number };
    w.__seeks = 0;
    w.__audio[0].addEventListener("seeking", () => w.__seeks++);
  });
  await page.waitForTimeout(1500);
  expect(await page.evaluate(() => (window as unknown as { __seeks: number }).__seeks)).toBe(0);
  // A click on a line is a jump: one seek.
  await page.locator("[data-window] [data-lyrics] .line").nth(5).evaluate((b: HTMLElement) => b.click());
  await expect.poll(() => page.evaluate(() => (window as unknown as { __seeks: number }).__seeks)).toBe(1);
});

test("when the browser refuses to start the sound, the demo goes on muted and doesn't retry each frame", async ({ page }) => {
  await page.addInitScript(() => {
    const w = window as unknown as { __plays: number };
    w.__plays = 0;
    HTMLMediaElement.prototype.play = function () {
      w.__plays++;
      return Promise.reject(new DOMException("blocked", "NotAllowedError"));
    };
  });
  await page.goto("/#app");
  await heroPlay(page).click();
  const sound = page.locator("[data-stage] [data-sound]");
  await expect(sound).toHaveAttribute("aria-pressed", "false");
  await expect(page.locator("[data-window] [data-replica]")).toHaveAttribute("data-playing", "true");
  await page.waitForTimeout(800);
  expect(await page.evaluate(() => (window as unknown as { __plays: number }).__plays)).toBe(1);
});

test("the credits page credits all six tracks with their licence links, and says how the files were made", async ({ page }) => {
  await page.goto("/credits");
  const credits = page.locator("[data-music-credits]");
  for (const s of songs) {
    await expect(credits.locator(`#${s.id}`), s.title).toContainText(`“${s.title}”`);
    const licence = s.credit[1][0] as { href: string };
    await expect(credits.locator(`a[href="${licence.href}"]`).first()).toBeVisible();
  }
  // CC BY 3.0 is the one seabirds track's: once in its row, once in the artists' wording.
  await expect(credits.locator('a[href="https://creativecommons.org/licenses/by/3.0/"]')).toHaveCount(2);
  await expect(credits).toContainText("plays whole, as the artist released it, with its loudness levelled and transcoded");
});

test("the built site ships only the free set's web clips: no raw downloads, no unused lyrics", () => {
  const dist = new URL("../dist/", import.meta.url);
  expect(existsSync(dist)).toBe(true);
  const all = readdirSync(dist, { recursive: true }).map(String);
  expect(all.filter((f) => /raw|unused|novox|\.mp3$|\.flac$|\.wav$|\.lrc$/i.test(f))).toEqual([]);
  expect(readdirSync(new URL("music/", dist)).sort()).toEqual(songs.flatMap((s) => [`${s.id}.m4a`, `${s.id}.webm`]).sort());
});

for (const theme of ["dark", "light"]) {
  test(`every credit line's separators show, with the same gap either side, and only between two parts of one line (${theme})`, async ({ page }) => {
    await page.addInitScript((t) => localStorage.setItem("fp-theme", t), theme);
    let ends = 0;
    for (const width of [320, 360, 390, 1560]) {
      await page.setViewportSize({ width, height: 900 });
      await page.goto("/");
      // On a phone the opening's sheet of credits too, which gives the song a line of its own.
      const phone = width < 761;
      if (phone) {
        await page.locator(".dock").getByRole("button", { name: /^Open player/ }).click();
        await page.getByRole("button", { name: "Song credits" }).click();
      }
      for (const song of songs) {
        await page.locator(`.crate [data-song="${song.id}"]`).first().evaluate((e: HTMLElement) => e.click());
        await expect(page.locator(".deck-foot [data-credit-all]")).toHaveAttribute("href", `/credits#${song.id}`);
        // The opening's line, and the app's or on a phone the sheet's. (Laid out, if not in view: the opening's
        // comes at its last stop.) All in one question to the page: over the scene each takes its time.
        const lines = await page.evaluate(() => {
          // The words' own boxes, by line.
          const words = (e: Element) => {
            const range = document.createRange();
            range.selectNodeContents(e);
            return [...range.getClientRects()].filter((r) => r.width);
          };
          const middle = (r: DOMRect) => r.top + r.height / 2;
          return [...document.querySelectorAll<HTMLElement>("[data-credit]")].filter((el) => el.getClientRects().length).map((el) => ({
            sheet: !!el.closest("dialog"),
            dots: [...el.querySelectorAll<HTMLElement>(".dot")].filter((dot) => getComputedStyle(dot).display !== "none").map((dot) => {
              // The part before's last line and the next visible part's first (past the comma for screen readers).
              let next = dot.nextElementSibling!;
              while (next.classList.contains("visually-hidden") || !words(next).length) next = next.nextElementSibling!;
              const [before, after, box, style] = [words(dot.previousElementSibling!).at(-1)!, words(next)[0], dot.getBoundingClientRect(), getComputedStyle(dot)];
              return {
                together: Math.abs(middle(before) - middle(after)) < 6,
                width: box.width,
                size: parseFloat(style.fontSize),
                // Painted in the middle of its own box, so the gaps are the box's sides.
                painted: style.backgroundImage.includes("radial-gradient") && style.backgroundPosition === "50% 50%",
                opacity: Number(style.opacity),
                colour: style.color === getComputedStyle(el).color,
                gaps: [box.left - before.right, after.left - box.right],
              };
            }),
          }));
        });
        for (const { sheet, dots } of lines) {
          expect(dots.length).toBeGreaterThanOrEqual(sheet ? 1 : 2);
          for (const dot of dots) {
            // At a line's end there is nothing to see, nor at the next one's start.
            if (!dot.together) {
              ends++;
              expect(dot.width, `${width}, ${song.title}`).toBe(0);
              continue;
            }
            expect(dot.painted).toBe(true);
            expect(dot.colour).toBe(true);
            expect(dot.opacity).toBeGreaterThan(0.6);
            expect(dot.width, `${width}, ${song.title}`).toBeGreaterThan(dot.size);
            for (const gap of dot.gaps) expect(Math.abs(gap)).toBeLessThan(1);
          }
        }
        expect(lines).toHaveLength(2);
      }
    }
    expect(ends, "lines that end between two parts").toBeGreaterThan(0);
  });
}

// The owner's rule: nothing plays by default. Sound starts only from the visitor's own press.
test("nothing plays on its own: not on load, not through a whole scroll down and back, and no clip is even asked for", async ({ page }) => {
  test.setTimeout(60_000);
  const asked = musicRequests(page);
  const playing = () => page.evaluate(() => [...document.querySelectorAll("audio, video")].filter((m) => !(m as HTMLMediaElement).paused).length);
  await page.goto("/");
  await page.waitForTimeout(1500);
  expect(await playing()).toBe(0);
  await expect(page.locator("html")).not.toHaveAttribute("data-playing", "true");
  // Down the whole page a screen at a time, the story's holds and every section on the way, and
  // back up to the top.
  const height = await page.evaluate(() => document.documentElement.scrollHeight);
  for (let y = 0; y <= height; y += 600) {
    await page.mouse.wheel(0, 600);
    await page.waitForTimeout(120);
  }
  await page.waitForTimeout(800);
  expect(await playing()).toBe(0);
  for (let y = height; y > 0; y -= 1200) {
    await page.mouse.wheel(0, -1200);
    await page.waitForTimeout(100);
  }
  await page.evaluate(() => scrollTo(0, 0));
  await page.waitForTimeout(1200);
  expect(await playing()).toBe(0);
  await expect(page.locator("html")).not.toHaveAttribute("data-playing", "true");
  await expect(page.locator("audio")).toHaveCount(0);
  expect(asked).toEqual([]);
});
