import { release, sizeLabel } from "../src/data/release";
import { expect, test } from "@playwright/test";
import { wranglerPort } from "../playwright.config";

test("index has title, description, canonical, og:image and SoftwareApplication JSON-LD", async ({ page }) => {
  await page.goto("/");
  await expect(page).toHaveTitle(/featherplay/);
  // YouTube Music is named only to say what the player is for, and as unofficial.
  const title = await page.title();
  expect(title.replace("unofficial YouTube Music player", "")).not.toMatch(/YouTube|YTM|Google/);
  await expect(page.locator('meta[name="description"]')).toHaveAttribute("content", /.{60,}/);
  await expect(page.locator('link[rel="canonical"]')).toHaveAttribute("href", "https://featherplay.candygoogy.dev/");
  const og = await page.locator('meta[property="og:image"]').getAttribute("content");
  expect(og).toBe("https://featherplay.candygoogy.dev/og.jpg?v=tray");
  await expect(page.locator('meta[name="twitter:image"]')).toHaveAttribute("content", og!);
  const alt = await page.locator('meta[property="og:image:alt"]').getAttribute("content");
  expect(alt).toMatch(/tray icon/i);
  await expect(page.locator('meta[name="twitter:image:alt"]')).toHaveAttribute("content", alt!);
  const { pathname, search } = new URL(og!);
  const img = await page.request.get(pathname + search);
  expect(img.ok()).toBe(true);
  expect(img.headers()["content-type"]).toBe("image/jpeg");
  const ld = JSON.parse((await page.locator('script[type="application/ld+json"]').textContent())!);
  expect(ld["@type"]).toBe("SoftwareApplication");
  expect(ld.image).toBe(og);
  expect(ld.screenshot).toBeUndefined();
  expect(ld.name).toBe("featherplay");
  expect(ld.operatingSystem).toMatch(/Windows/);
  expect(ld.operatingSystem).toMatch(/Linux/);
  expect(ld.offers.price).toBe("0");
  expect(ld.softwareVersion).toBe(release.version);
  expect(ld.fileSize).toBe(sizeLabel(release.installer!));
  expect(ld.downloadUrl).toBe(release.installer!.url);
  expect(ld.aggregateRating).toBeUndefined();
  expect(ld.author["@id"]).toBe("https://candygoogy.dev/#candygoogy");
});

test.describe("link previews without JavaScript", () => {
  test.use({ javaScriptEnabled: false });
  test("a room link serves the invitation without putting the code in its metadata", async ({ page }) => {
    const origin = `http://127.0.0.1:${wranglerPort}`;
    const url = origin + "/join/ABCD-2345";
    const response = await page.goto(url);
    expect(response?.status()).toBe(200);
    await expect(page).toHaveURL(url);
    // A chat client sees one static invitation, without room information.
    await expect(page.locator('meta[name="robots"]')).toHaveAttribute("content", "noindex");
    const image = "https://featherplay.candygoogy.dev/og-join.jpg";
    await expect(page.locator('meta[property="og:image"]')).toHaveAttribute("content", image);
    await expect(page.locator('meta[name="twitter:image"]')).toHaveAttribute("content", image);
    await expect(page.locator('meta[property="og:image:alt"]')).toHaveAttribute("content", /listen together/i);
    expect(await page.locator("head").innerHTML()).not.toContain("ABCD-2345");
    expect((await page.request.get(origin + "/og-join.jpg")).headers()["content-type"]).toBe("image/jpeg");
  });
});

test("/method has its own canonical; the 404 is not indexed", async ({ page }) => {
  await page.goto("/method");
  await expect(page.locator('link[rel="canonical"]')).toHaveAttribute("href", "https://featherplay.candygoogy.dev/method");
  await page.goto("/404");
  await expect(page.locator('meta[name="robots"]')).toHaveAttribute("content", "noindex");
});

test("sitemap.xml lists /, /method and /credits, robots.txt points to it", async ({ request }) => {
  const xml = await (await request.get("/sitemap.xml")).text();
  expect(xml).toContain("<loc>https://featherplay.candygoogy.dev/</loc>");
  expect(xml).toContain("<loc>https://featherplay.candygoogy.dev/method</loc>");
  expect(xml).toContain("<loc>https://featherplay.candygoogy.dev/credits</loc>");
  expect(xml).not.toContain("404");
  const robots = await (await request.get("/robots.txt")).text();
  expect(robots).toContain("Sitemap: https://featherplay.candygoogy.dev/sitemap.xml");
});

test("the sharing image is 1200 x 630, and every icon is the Tri-vane at its size", async ({ page, request }) => {
  const png = async (path: string) => {
    const res = await request.get(path);
    expect(res.ok()).toBe(true);
    const buf = await res.body();
    expect(buf.subarray(1, 4).toString()).toBe("PNG");
    return { w: buf.readUInt32BE(16), h: buf.readUInt32BE(20) };
  };
  // Check both JPEGs at their actual decoded size.
  await page.goto("/");
  for (const path of ["/og.jpg", "/og-join.jpg"]) {
    const dimensions = await page.evaluate(async (src) => {
      const img = new Image();
      img.src = src;
      await img.decode();
      return { w: img.naturalWidth, h: img.naturalHeight };
    }, path);
    expect(dimensions, path).toEqual({ w: 1200, h: 630 });
  }
  expect(await png("/apple-touch-icon.png")).toEqual({ w: 180, h: 180 });

  await expect(page.locator('link[rel="icon"][type="image/svg+xml"]')).toHaveAttribute("href", "/favicon.svg");
  await expect(page.locator('link[rel="icon"][sizes]')).toHaveAttribute("href", "/favicon.ico");
  await expect(page.locator('link[rel="apple-touch-icon"]')).toHaveAttribute("href", "/apple-touch-icon.png");
  const svg = await (await request.get("/favicon.svg")).text();
  expect(svg).toContain("Tri-vane");
  expect(svg).toContain("prefers-color-scheme: dark");
  // The ICO holds 16, 32 and 48 px entries.
  const ico = await (await request.get("/favicon.ico")).body();
  expect(ico.readUInt16LE(2)).toBe(1);
  const sizes = Array.from({ length: ico.readUInt16LE(4) }, (_, i) => ico.readUInt8(6 + 16 * i));
  expect(sizes).toEqual([16, 32, 48]);
});
