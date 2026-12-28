import { expect, type Page } from "@playwright/test";
import { figureFor } from "../src/data/numbers";

export const memoryHeading = `${figureFor("featherplay").memoryMB} MB of memory.`;

// The opening and its stage, for the specs about it (journey, opening).
export const root = (page: Page) => page.locator("html");
export const journey = (page: Page) => page.locator("[data-opening]");
export const inside = (page: Page) => journey(page).locator(".unit");
export const deck = (page: Page) => journey(page).locator(".deck");
export const live = (page: Page) => expect(root(page)).toHaveAttribute("data-journey-live", "");

/** A first use for software rendering, without moving the page or changing the song. */
export async function useStage(page: Page) {
  await live(page);
  await page.mouse.move(1, 1);
}

/** Scrolls to a place in the journey, 0 to 1, and waits until the stage has caught up. */
export async function to(page: Page, t: number) {
  await page.evaluate((t) => {
    const el = document.querySelector<HTMLElement>(".journey")!;
    scrollTo(0, el.offsetTop + t * (el.offsetHeight - el.querySelector<HTMLElement>(".j-stage")!.offsetHeight));
  }, t);
  await settled(page);
}
/** Everything the scroll moves at rest: the same five frames running. (Without a GPU, and
 *  with other tests beside it, that can take a while.) */
export const settled = (page: Page) =>
  expect.poll(() => page.evaluate(async () => {
    const read = () => [...document.querySelectorAll(".journey [data-stop], .journey .landing, .journey nav, .journey .ticks i, .journey .mini")].map((e) => e.getAttribute("style")).join();
    // (What comes later is drawn ahead at a rest, too faint to see: journey.ts, story.ts. That is over too.)
    const ahead = () => !!document.querySelector('.journey [style*="opacity: 0.004"], #app [data-warming]');
    const before = read();
    let calm = !ahead();
    for (let i = 0; i < 5; i++) {
      await new Promise(requestAnimationFrame);
      calm &&= !ahead();
    }
    return calm && read() === before;
  }), { timeout: 20_000 }).toBe(true);
/** The scene's picture as it stays: a slow machine draws the moving ones smaller, and the last at
 *  full size 0.3 s after the view has stopped (src/scene/pace.ts). Nothing may play meanwhile. */
export const sharp = (page: Page) =>
  expect.poll(() => journey(page).locator("canvas").evaluate(async (c: HTMLCanvasElement) => {
    const before = c.width;
    await new Promise((r) => setTimeout(r, 700));
    return c.width === before;
  }), { timeout: 20_000 }).toBe(true);
