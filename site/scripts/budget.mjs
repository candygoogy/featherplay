// The weight budget: run after `astro build`.
//   pnpm --dir site run budget
// First load of `/` (index.html and everything it references, followed through CSS and
// script imports) ≤ 600 KB over the wire; the JavaScript one visitor downloads ≤ 60 KB gzipped,
// on a desktop and on a phone; the 404 page and what it references ≤ 100 KB. Text files are
// counted gzipped (what a visitor downloads), binary files (fonts, images) as they are.
// Everything referenced counts, lazy images too, so the numbers are an upper bound.
//
// The 600 KB count both visitors' scripts. For the 60 KB each has a list of their own: all the page
// reaches, less one thing, the other's script where it's behind an import() (`desk.….js` from
// src/scripts/desk.ts is a desktop's, `phone.….js` from src/scripts/phone.ts a phone's). Reached any
// other way it counts for both, and so does a script under any other name, or one that would be on
// neither list. tests/requests.spec.ts holds the lists against what a page really asks for.
//
// The opening's 3D scene (src/scene/) has a budget of its own, because the page only asks for it
// once it has painted: for either theme ≤ 1.2 MB over the wire, its script ≤ 25 KB gzipped. The
// first three leave out exactly one thing, a script's `import("./scene.….js")`. Reach the scene
// any other way (a plain import, a preload, a plate in the markup) and it counts as first load,
// and so does the still the first paint shows. What the scene downloads comes from
// src/scene/manifest.json; the songs' covers it also uses are the page's own, counted there.
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { join, posix } from "node:path";
import { gzipSync } from "node:zlib";
import { fileURLToPath } from "node:url";

export const BUDGET = {
  firstLoad: 600 * 1024,
  js: 60 * 1024,
  notFound: 100 * 1024,
  scene: 1.2 * 1024 * 1024,
  sceneJs: 25 * 1024,
};

/** The scene's script in the build, named after its entry (src/scene/scene.ts). */
const SCENE = /^_astro\/scene\.[\w-]+\.js$/;

/** What only the other visitor's page asks for, by visitor. */
const NOT_FOR = {
  desktop: /^_astro\/phone\.[\w-]+\.js$/,
  phone: /^_astro\/desk\.[\w-]+\.js$/,
};

// (The bundler writes dynamic imports and the scene worker's URL between backticks.)
const TEXT = /\.(html|css|js|mjs|svg|json|txt|xml|webmanifest)$/i;
const REF =
  /(?:href|src|content)\s*=\s*["']([^"']+)["']|url\(\s*["']?([^"')]+)["']?\s*\)|(?:import|from)\s*\(?\s*["'`]([^"'`]+)["'`]|["'`](\/[\w\-./]+\.(?:webp|avif|png|jpe?g|svg|woff2?|js|css))["'`]/g;

function wire(path) {
  const buf = readFileSync(path);
  return TEXT.test(path) ? gzipSync(buf, { level: 9 }).length : buf.length;
}

function resolveRef(from, ref) {
  if (/^(?:[a-z]+:|\/\/|#|data:)/i.test(ref)) return null;
  const clean = ref.split(/[?#]/)[0];
  if (!clean) return null;
  return clean.startsWith("/")
    ? clean.slice(1)
    : posix.normalize(posix.join(posix.dirname(from), clean));
}

/** Everything `entry` (a path inside `dir`) pulls in, and its size over the wire. `skip`: scripts
 *  left out where an import() asks for them. */
export function measure(dir, entry, skip) {
  const seen = new Set();
  const queue = [entry];
  while (queue.length) {
    const file = queue.shift();
    if (seen.has(file)) continue;
    const path = join(dir, file);
    if (!existsSync(path) || !statSync(path).isFile()) continue;
    seen.add(file);
    if (!TEXT.test(file)) continue;
    const text = readFileSync(path, "utf8");
    for (const m of text.matchAll(REF)) {
      const ref = m[1] ?? m[2] ?? m[3] ?? m[4];
      const next = ref && resolveRef(file, ref);
      if (next && (SCENE.test(next) || skip?.test(next)) && /^import\s*\(/.test(m[0])) continue;
      if (next && !seen.has(next)) queue.push(next);
    }
  }
  const files = [...seen];
  const size = (f) => wire(join(dir, f));
  // Scripts inlined into the pages count towards the JavaScript budget as well (their bytes
  // are already in the page's own size).
  const inlineJs = files
    .filter((f) => /\.html$/.test(f))
    .flatMap((f) => [...readFileSync(join(dir, f), "utf8").matchAll(/<script\b(?![^>]*\bsrc=)[^>]*>([\s\S]*?)<\/script>/gi)])
    .filter((m) => m[1].trim() && !/type=["']application\/ld\+json/i.test(m[0]))
    .reduce((n, m) => n + gzipSync(m[1], { level: 9 }).length, 0);
  return {
    files,
    totalBytes: files.reduce((n, f) => n + size(f), 0),
    jsBytes: inlineJs + files.filter(isScript).reduce((n, f) => n + size(f), 0),
  };
}

const isScript = (f) => /\.m?js$/.test(f);

/** The scripts each visitor downloads with the page `index` (its measure), and their size. */
export function measureVisitors(dir, index) {
  const lists = Object.entries(NOT_FOR).map(([visitor, skip]) => ({ visitor, ...measure(dir, "index.html", skip) }));
  const lost = index.files.filter((f) => isScript(f) && !lists.some((l) => l.files.includes(f)));
  return lists.map(({ visitor, files, jsBytes }) => ({
    visitor,
    scripts: [...files.filter(isScript), ...lost].sort(),
    jsBytes: jsBytes + lost.reduce((n, f) => n + wire(join(dir, f)), 0),
  }));
}

/** What the scene adds to a page that has loaded, by theme: `live`, the scene running (its script,
 *  plates and cells), or `stills`, the pictures a visitor gets without it. Null when the build
 *  has no scene. */
export function measureScene(dir, manifest, loaded = []) {
  const entry = existsSync(join(dir, "_astro")) && readdirSync(join(dir, "_astro")).map((f) => `_astro/${f}`).find((f) => SCENE.test(f));
  if (!entry) return null;
  const size = (files) => files.reduce((n, f) => n + wire(join(dir, f)), 0);
  const inFolder = (pieces) => [...new Set(pieces.map((p) => `scene/${p.file}`))];
  const jsBytes = size(measure(dir, entry).files.filter((f) => isScript(f) && !loaded.includes(f)));
  const { stills, markup = {}, ...pieces } = manifest;
  const live = jsBytes + size(inFolder(Object.values(pieces)));
  const themes = Object.entries(stills).map(([theme, set]) => ({ theme, live, stills: size(inFolder(Object.values({ ...set, ...markup[theme] }))) }));
  return { jsBytes, themes };
}

const kb = (n) => `${(n / 1024).toFixed(1)} KB`;

const designed = () => JSON.parse(readFileSync(new URL("../src/scene/manifest.json", import.meta.url), "utf8"));

export function check(dir, manifest = designed()) {
  const lines = [];
  let ok = true;
  const line = (pass, text) => {
    ok &&= pass;
    lines.push(`${pass ? "PASS" : "FAIL"}  ${text}`);
  };
  const index = measure(dir, "index.html");
  line(index.totalBytes <= BUDGET.firstLoad, `first load ${kb(index.totalBytes)} of ${kb(BUDGET.firstLoad)} (${index.files.length} files)`);
  const visitors = measureVisitors(dir, index);
  for (const { visitor, jsBytes } of visitors) line(jsBytes <= BUDGET.js, `JS on a ${visitor} ${kb(jsBytes)} gzipped of ${kb(BUDGET.js)}`);
  if (existsSync(join(dir, "404.html"))) {
    const nf = measure(dir, "404.html");
    line(nf.totalBytes <= BUDGET.notFound, `404 page ${kb(nf.totalBytes)} of ${kb(BUDGET.notFound)}`);
  } else {
    lines.push("SKIP  404 page: not built yet");
  }
  const scene = measureScene(dir, manifest, index.files);
  if (scene) {
    for (const { theme, live, stills } of scene.themes) {
      line(Math.max(live, stills) <= BUDGET.scene, `scene, ${theme} ${kb(live)} of ${kb(BUDGET.scene)} (its stills instead: ${kb(stills)})`);
    }
    line(scene.jsBytes <= BUDGET.sceneJs, `scene JS ${kb(scene.jsBytes)} gzipped of ${kb(BUDGET.sceneJs)}`);
  } else {
    lines.push("SKIP  scene: not in this build");
  }
  return { ok, lines, index, visitors };
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const dir = fileURLToPath(new URL("../dist/", import.meta.url));
  if (!existsSync(join(dir, "index.html"))) {
    console.error("No dist/index.html: run `pnpm build` first.");
    process.exit(2);
  }
  const { ok, lines, index, visitors } = check(dir);
  for (const l of lines) console.log(l);
  if (process.argv.includes("--files")) {
    for (const f of index.files.sort()) {
      const whose = visitors.filter((v) => v.scripts.includes(f)).map((v) => v.visitor);
      console.log(`      ${kb(wire(join(dir, f))).padStart(9)}  ${f}${whose.length === 1 ? `  (${whose[0]} only)` : ""}`);
    }
  }
  process.exit(ok ? 0 : 1);
}
