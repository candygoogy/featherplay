import { expect, test, type Page } from "@playwright/test";
import { skipTour, wake } from "./helpers";

const replica = (page: Page) => page.locator("[data-replica]").first();

async function rootGlow(page: Page) {
  return page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--glow").trim());
}

test("the replica is a labelled demo with a text summary", async ({ page }) => {
  await page.goto("/");
  const r = replica(page);
  await expect(r).toHaveAttribute("role", "group");
  await expect(r).toHaveAttribute("aria-label", "featherplay demo");
  const describedBy = await r.getAttribute("aria-describedby");
  expect(describedBy).toBeTruthy();
  await expect(page.locator(`#${describedBy}`)).toContainText(/demo/i);
});

test("clicking a Home card plays it and the glow takes its colour", async ({ page }) => {
  await page.goto("/");
  await wake(page);
  await skipTour(page);
  const r = replica(page);
  // The hero starts on Now playing: Back goes Home.
  await r.getByRole("button", { name: "Back", exact: true }).click();
  await expect(r.getByRole("button", { name: "Home", exact: true })).toHaveAttribute("aria-current", "page");
  await r.locator(".cards").getByRole("button", { name: "Play Origami" }).click();
  await expect(r.locator("[data-bar-title]")).toHaveText("Origami");
  await expect(r.getByRole("button", { name: "Pause" }).first()).toBeVisible();
  await expect.poll(() => rootGlow(page)).toMatch(/^(#d4a23a|rgb\(212, 162, 58\))$/i);
});

test("the lyrics view highlights the current line and clicking a line seeks to it", async ({ page }) => {
  await page.goto("/");
  await wake(page);
  await skipTour(page);
  const r = replica(page);
  const lyrics = r.locator("[data-lyrics]");
  await expect(lyrics).toBeVisible();
  const current = lyrics.locator('[aria-current="true"]');
  await expect(current).toHaveCount(1);
  const target = lyrics.getByRole("button", { name: "With a California lullabye" });
  await target.click();
  await expect(target).toHaveAttribute("aria-current", "true");
  await expect(r.locator("[data-bar-time]")).toHaveText("0:25");
});

test('the song without lyrics shows the calm layout ("No lyrics for this song")', async ({ page }) => {
  await page.goto("/");
  await wake(page);
  await skipTour(page);
  const r = replica(page);
  await r.getByRole("button", { name: /^Play In This Moment/ }).first().click();
  await expect(r.locator("[data-bar-title]")).toHaveText("In This Moment");
  await expect(r.getByText("No lyrics for this song")).toBeVisible();
  await expect(r.locator("[data-lyrics]")).toBeHidden();
});

test("the play button pauses and plays, and time moves only while playing", async ({ page }) => {
  await page.goto("/");
  await wake(page);
  await skipTour(page);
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
  await page.goto("/");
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

test("the wheel over the laptop scrolls the page", async ({ page }) => {
  await page.goto("/");
  const box = (await page.locator("[data-laptop]").first().boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height * 0.4);
  const before = await page.evaluate(() => scrollY);
  await page.mouse.wheel(0, 500);
  await expect.poll(() => page.evaluate(() => scrollY)).toBeGreaterThan(before + 100);
});

test.describe("without JavaScript", () => {
  test.use({ javaScriptEnabled: false });
  test("the replica shows a static featherplay frame", async ({ page }) => {
    await page.goto("/");
    const r = replica(page);
    await expect(r).toBeVisible();
    await expect(r.locator("[data-bar-title]")).toHaveText("California Lullabye");
    await expect(r.locator("[data-lyrics]")).toBeVisible();
  });
});

test("on load, and on a new song, the lines are placed at once, not glided in from the top", async ({ page }) => {
  await page.goto("/");
  const lines = replica(page).locator("[data-lines]");
  // The first placement is instant: no transition on the list, already at the current line.
  expect(await lines.evaluate((el) => el.style.transition)).toBe("none");
  const y = await lines.evaluate((el) => new DOMMatrixReadOnly(getComputedStyle(el).transform).m42);
  expect(y).toBeLessThan(-50);
});

test("focusing a line below the fold brings it into view by moving the lines, not by scrolling the box", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/");
  await wake(page);
  await skipTour(page);
  const r = replica(page);
  const panel = r.locator("[data-lyrics]");
  // The song at its start: the lines sit at the top, the last ones below the fold.
  await panel.locator(".line").first().evaluate((b: HTMLElement) => b.click());
  await page.waitForTimeout(600);
  const last = panel.locator(".line").last();
  const [p0, l0] = await Promise.all([panel.boundingBox(), last.boundingBox()]);
  expect(l0!.y + l0!.height).toBeGreaterThan(p0!.y + p0!.height);
  await last.focus();
  await page.waitForTimeout(600);
  expect(await panel.evaluate((el) => el.scrollTop)).toBe(0);
  const [p, l] = await Promise.all([panel.boundingBox(), last.boundingBox()]);
  expect(l!.y).toBeGreaterThanOrEqual(p!.y);
  expect(l!.y + l!.height).toBeLessThanOrEqual(p!.y + p!.height);
});

for (const scheme of ["dark", "light"] as const) {
  test(`the cover view's wash from the top resolves in the ${scheme} theme (no light-dark() percentage)`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: scheme });
    await page.goto("/");
    const wash = replica(page).locator(".stage-wash").first();
    const image = await wash.evaluate((el) => getComputedStyle(el).backgroundImage);
    expect(image).toContain("linear-gradient");
    // The app's alphas: 0.36 in light, 0.55 in dark (WASH_ALPHA_LIGHT, _DARK).
    expect(image).toContain(scheme === "dark" ? "0.55" : "0.36");
  });
}
