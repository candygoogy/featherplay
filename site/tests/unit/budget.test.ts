import { mkdtempSync, mkdirSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { randomBytes } from "node:crypto";
import { afterEach, describe, expect, it } from "vitest";
// @ts-expect-error: plain ESM script without types
import { check, measure, measureScene, measureVisitors } from "../../scripts/budget.mjs";

const dirs: string[] = [];
function dist(files: Record<string, string | Buffer>) {
  const dir = mkdtempSync(join(tmpdir(), "fp-budget-"));
  dirs.push(dir);
  for (const [name, body] of Object.entries(files)) {
    const path = join(dir, name);
    mkdirSync(join(path, ".."), { recursive: true });
    writeFileSync(path, body);
  }
  return dir;
}
afterEach(() => {
  for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});

describe("budget", () => {
  it("counts the page and what it references, following script imports", () => {
    const dir = dist({
      "index.html": `<link rel="stylesheet" href="/_astro/a.css"><script type="module" src="/_astro/m.js"></script><img src="/covers/x.webp">`,
      "_astro/a.css": `@font-face{src:url(/fonts/f.woff2)}`,
      "_astro/m.js": `import "./chunk.js";`,
      "_astro/chunk.js": `export const s = "/covers/y.webp";`,
      "fonts/f.woff2": Buffer.alloc(1000),
      "covers/x.webp": Buffer.alloc(2000),
      "covers/y.webp": Buffer.alloc(3000),
      "unused.png": Buffer.alloc(50_000),
    });
    const m = measure(dir, "index.html");
    expect(m.files.sort()).toEqual(
      ["_astro/a.css", "_astro/chunk.js", "_astro/m.js", "covers/x.webp", "covers/y.webp", "fonts/f.woff2", "index.html"].sort(),
    );
    expect(m.totalBytes).toBeGreaterThan(6000);
    expect(m.totalBytes).toBeLessThan(10_000);
  });

  it("fails when the JavaScript is over 60 KB compressed", () => {
    const dir = dist({
      "index.html": `<script type="module" src="/_astro/big.js"></script>`,
      // Random bytes don't compress, so this stays ~90 KB gzipped.
      "_astro/big.js": `const x = "${randomBytes(70_000).toString("base64")}";`,
    });
    const result = check(dir);
    expect(result.ok).toBe(false);
    expect(result.lines.join("\n")).toMatch(/JS/);
  });

  it("counts inline scripts as JavaScript too", () => {
    const dir = dist({
      "index.html": `<script type="module">const x = "${randomBytes(70_000).toString("base64")}";</script>`,
    });
    const m = measure(dir, "index.html");
    expect(m.jsBytes).toBeGreaterThan(60 * 1024);
    expect(check(dir).ok).toBe(false);
  });

  it("passes a small site", () => {
    const dir = dist({
      "index.html": `<p>hi</p>`,
      "404.html": `<p>not found</p>`,
    });
    expect(check(dir).ok).toBe(true);
  });

  it("fails a 404 page over 100 KB", () => {
    const dir = dist({
      "index.html": `<p>hi</p>`,
      "404.html": `<img src="/big.png">`,
      "big.png": randomBytes(120_000),
    });
    expect(check(dir).ok).toBe(false);
  });

  describe("a visitor's scripts", () => {
    const script = (bytes: number) => `const x = "${randomBytes(bytes).toString("base64")}";`;
    // 30 KB shared, and 25 KB more on a desktop or on a phone: 80 KB in all, 55 KB each.
    const files = {
      "index.html": `<script type="module" src="/_astro/player.a1.js"></script>`,
      "_astro/player.a1.js": `import "./page.b2.js";innerWidth<761?import(\`./phone.c3-_D.js\`):import(\`./desk.d4.js\`);`,
      "_astro/page.b2.js": script(30_000),
      "_astro/phone.c3-_D.js": `import "./page.b2.js";import "./own.e5.js";`,
      "_astro/own.e5.js": script(25_000),
      "_astro/desk.d4.js": `import "./page.b2.js";${script(25_000)}`,
    };
    const lists = (dir: string) => Object.fromEntries(measureVisitors(dir, measure(dir, "index.html")).map((v: { visitor: string; scripts: string[] }) => [v.visitor, v.scripts]));
    const failed = (extra: Record<string, string>) => check(dist({ ...files, ...extra })).lines.filter((l: string) => l.startsWith("FAIL"));

    it("are counted for a desktop and for a phone, each without the other's; the first load has both", () => {
      const dir = dist(files);
      expect(lists(dir)).toEqual({
        desktop: ["_astro/desk.d4.js", "_astro/page.b2.js", "_astro/player.a1.js"],
        phone: ["_astro/own.e5.js", "_astro/page.b2.js", "_astro/phone.c3-_D.js", "_astro/player.a1.js"],
      });
      const result = check(dir);
      expect(result.ok).toBe(true);
      expect(result.index.files).toHaveLength(6);
      expect(result.index.jsBytes).toBeGreaterThan(75 * 1024);
    });

    it("fail for the one visitor who is over", () => {
      expect(failed({ "_astro/own.e5.js": script(35_000) })).toEqual([expect.stringMatching(/JS on a phone/)]);
      expect(failed({ "_astro/desk.d4.js": script(35_000) })).toEqual([expect.stringMatching(/JS on a desktop/)]);
    });

    it("count for both where a phone's part leaks into the desktop's load", () => {
      const player = files["_astro/player.a1.js"];
      for (const leak of [
        { "_astro/player.a1.js": `import "./phone.c3-_D.js";${player}` },
        { "_astro/desk.d4.js": `${files["_astro/desk.d4.js"]}import{a}from"./own.e5.js";` },
        { "index.html": `${files["index.html"]}<link rel="modulepreload" href="/_astro/phone.c3-_D.js">` },
      ])
        expect(failed(leak), JSON.stringify(leak).slice(0, 80)).toEqual([expect.stringMatching(/JS on a desktop/)]);
      expect(failed({ "_astro/phone.c3-_D.js": `import "./own.e5.js";import "./desk.d4.js";` })).toEqual([expect.stringMatching(/JS on a phone/)]);
    });

    it("count for both where nothing says whose they are", () => {
      // Another name behind an import().
      const other = dist({ ...files, "_astro/player.a1.js": `import(\`./page.b2.js\`);import(\`./below.f6.js\`);`, "_astro/below.f6.js": script(35_000) });
      expect(lists(other)).toEqual({ desktop: lists(other).phone, phone: expect.arrayContaining(["_astro/below.f6.js"]) });
      expect(check(other).ok).toBe(false);
      // The desktop's asked for only by the phone's, so on neither list.
      const lost = dist({ ...files, "_astro/player.a1.js": `import(\`./phone.c3-_D.js\`);`, "_astro/phone.c3-_D.js": `import(\`./desk.d4.js\`);` });
      expect(lists(lost).desktop).toContain("_astro/desk.d4.js");
      expect(lists(lost).phone).toContain("_astro/desk.d4.js");
    });
  });

  describe("the scene", () => {
    const manifest = {
      project: { file: "project.webp" },
      cells: { file: "cells.bin" },
      stills: { dark: [{ file: "a.webp" }, { file: "b.webp" }], light: [{ file: "a.webp" }] },
    };
    const files = {
      "index.html": `<img src="/scene/a.webp"><script type="module" src="/_astro/m.js"></script>`,
      "_astro/m.js": `import "./shared.js";const open=()=>import(\`./scene.a1-_B.js\`);`,
      "_astro/shared.js": `export const x = 1;`,
      "_astro/scene.a1-_B.js": `import "./shared.js";import "./own.js";`,
      "_astro/own.js": `export const y = 1;`,
      "scene/project.webp": Buffer.alloc(700_000),
      "scene/cells.bin": Buffer.alloc(3000),
      "scene/a.webp": Buffer.alloc(2000),
      "scene/b.webp": Buffer.alloc(1000),
    };

    it("is weighed apart from the first load, which keeps the still it shows", () => {
      const dir = dist(files);
      const result = check(dir, manifest);
      expect(result.ok).toBe(true);
      expect(result.index.files.sort()).toEqual(["_astro/m.js", "_astro/shared.js", "index.html", "scene/a.webp"]);
      const { jsBytes, themes } = measureScene(dir, manifest, result.index.files);
      expect(themes).toEqual([
        { theme: "dark", live: jsBytes + 703_000, stills: 3000 },
        { theme: "light", live: jsBytes + 703_000, stills: 2000 },
      ]);
      // Its script and what only it imports, not what the page already has.
      expect(jsBytes).toBe(measure(dir, "_astro/scene.a1-_B.js").jsBytes - measure(dir, "_astro/shared.js").jsBytes);
    });

    it("weighs the worker the scene starts with a bundled URL", () => {
      const entry = "_astro/scene.a1-_B.js";
      const worker = "_astro/device-X1.js";
      const dir = dist({ ...files, [entry]: 'new Worker(new URL(`/_astro/device-X1.js`, import.meta.url))', [worker]: "postMessage(true);" });
      expect(measure(dir, entry).files).toContain(worker);
      expect(measureScene(dir, manifest).jsBytes).toBe(measure(dir, entry).jsBytes);
    });

    it("is the only dynamic import left out", () => {
      const m = measure(dist({ ...files, "_astro/m.js": "import(`./own.js`)" }), "index.html");
      expect(m.files).toContain("_astro/own.js");
    });

    it("counts as first load when the page reaches it any other way", () => {
      for (const reach of [`<link rel="modulepreload" href="/_astro/scene.a1-_B.js">`, `<link rel="preload" as="image" href="/scene/project.webp">`]) {
        const result = check(dist({ ...files, "index.html": files["index.html"] + reach }), manifest);
        expect(result.index.files.some((f: string) => /scene\.a1|project/.test(f)), reach).toBe(true);
        expect(result.ok, reach).toBe(!reach.includes("project"));
      }
      const plain = check(dist({ ...files, "_astro/m.js": `import{o}from"./scene.a1-_B.js";` }), manifest);
      expect(plain.index.files).toContain("_astro/scene.a1-_B.js");
    });

    it("fails over 1.2 MB in either theme, or over 25 KB of script", () => {
      const heavy = check(dist({ ...files, "scene/b.webp": Buffer.alloc(1_300_000) }), manifest);
      expect(heavy.ok).toBe(false);
      expect(heavy.lines.filter((l: string) => l.startsWith("FAIL"))).toEqual([expect.stringMatching(/scene, dark/)]);
      const script = check(dist({ ...files, "_astro/own.js": `const x = "${randomBytes(30_000).toString("base64")}";` }), manifest);
      expect(script.lines.filter((l: string) => l.startsWith("FAIL"))).toEqual([expect.stringMatching(/scene JS/)]);
    });
  });
});
