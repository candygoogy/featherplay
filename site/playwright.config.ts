import { defineConfig, devices } from "@playwright/test";

// The browser tests run against the built site (`astro build` + `astro preview`), so they
// see exactly what ships: no dev-server scripts, no HMR.
const port = Number(process.env.SITE_PORT) || 4329;
export const wranglerPort = Number(process.env.SITE_WRANGLER_PORT) || 8788;

/** Specs that time motion or the page's cost in real time: the scroll story and its settling,
 *  the bar's glide, the window's glides, the theme switch, the lyrics' glide, the sound, the
 *  colour picker's fades and the speed checks. The 3D scene and the journey it's in are here
 *  too: without a GPU their frames take every core there is. */
const timing = ["**/story.spec.ts", "**/bar.spec.ts", "**/window.spec.ts", "**/theme.spec.ts", "**/lyrics.spec.ts", "**/sound.spec.ts", "**/customise.spec.ts", "**/speed.spec.ts", "**/scene.spec.ts", "**/still.spec.ts", "**/journey.spec.ts"];

/** Specs worth running in every engine (playwright install firefox webkit). */
const engines = ["**/journey.spec.ts", "**/opening.spec.ts", "**/first-picture.spec.ts", "**/sections.spec.ts", "**/no-js.spec.ts", "**/controls.spec.ts"];

/** Without a GPU the home page's scene is drawn in software. On Windows that is the system's own
 *  renderer (WARP), what a visitor's browser has there too: with Chromium's own, SwiftShader, painting
 *  the page alone takes seconds a frame. On Linux Playwright's own settings do: the page is painted
 *  without a GPU process to wait for, and SwiftShader draws only the scene. */
const software = process.platform === "win32" ? { launchOptions: { args: ["--use-angle=d3d11-warp"] } } : {};

// On CI (a smaller, shared Linux runner, .github/workflows/site.yml): twice the waits, one
// retry with a trace, an HTML report the workflow uploads when a test fails, and the list of
// what ran, from which it checks that its parts left nothing out.
const ci = !!process.env.CI;
// In Site both browser projects use the same files that passed the weight budget.
const build = process.env.SITE_PREBUILT === "1" ? "" : "pnpm run build && ";

export default defineConfig({
  testDir: "./tests",
  testIgnore: ["unit/**"],
  fullyParallel: true,
  forbidOnly: ci,
  retries: ci ? 1 : 0,
  reporter: ci ? [["list"], ["html", { open: "never", outputFolder: "./playwright-report" }], ["json", { outputFile: "./ran.json" }]] : [["list"]],
  outputDir: "./test-results",
  expect: { timeout: ci ? 10_000 : 5_000 },
  use: {
    baseURL: `http://localhost:${port}`,
    colorScheme: "dark",
    actionTimeout: ci ? 10_000 : 5_000,
    trace: ci ? "on-first-retry" : "off",
  },
  projects: [
    // (On Windows four at a time: each draws the page on several threads, and one for every two
    // cores, Playwright's own number, had single tests take two minutes.)
    { name: "chromium", testIgnore: ["unit/**", ...timing], ...(process.platform === "win32" ? { workers: 4 } : {}), use: { ...devices["Desktop Chrome"], ...software } },
    // The specs that time animations frame by frame or against the clock run one at a time,
    // in their own worker, so a busy neighbour never stretches a frame they're measuring.
    // The rest stay parallel.
    { name: "timing", testMatch: timing, fullyParallel: false, workers: 1, use: { ...devices["Desktop Chrome"], ...software } },
    // Firefox and WebKit for what differs between engines most: the opening's journey and
    // which of its pictures is fetched, the questions' accordion (one open at a time, the page left where it is), the demo's controls and the page without
    // script. (CI runs
    // the two projects above by name; these run locally, or by name.)
    { name: "firefox", testMatch: engines, use: { ...devices["Desktop Firefox"] } },
    { name: "webkit", testMatch: engines, use: { ...devices["Desktop Safari"], deviceScaleFactor: 1 } },
  ],
  webServer: [
    {
      command: `${build}pnpm exec astro preview --ignore-lock --port ${port}`,
      url: `http://localhost:${port}/`,
      reuseExistingServer: !process.env.CI,
      timeout: 120_000,
      env: { ASTRO_TELEMETRY_DISABLED: "1" },
    },
    // The same files on Cloudflare's runtime (local), for real status codes (tests/notfound.spec.ts).
    {
      command: `node scripts/wrangler-dev.mjs ${wranglerPort}`,
      url: `http://127.0.0.1:${wranglerPort}/`,
      reuseExistingServer: !process.env.CI,
      timeout: 120_000,
    },
  ],
});
