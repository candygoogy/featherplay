import { createHash } from "node:crypto";
import { createRequire } from "node:module";
import { readdirSync, readFileSync, unlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { defineConfig } from "astro/config";

// (Vite is Astro's own dependency, not the site's.)
const { minify } = await import(pathToFileURL(createRequire(createRequire(import.meta.url).resolve("astro/package.json")).resolve("vite")));

// The opening's 3D scene (src/scene/) on its own: the dev server gets a page that shows it alone, at
// /scene. No build has that page.
const scene = {
  name: "scene",
  hooks: {
    "astro:config:setup": ({ command, injectRoute }) => {
      if (command === "dev") injectRoute({ pattern: "/scene", entrypoint: "./src/scene/view/view.astro" });
    },
  },
};

/** Combine the home page's below-the-fold styles (footer, below, and phone-below wrapped in its
 *  phone media query) into one atomic stylesheet placed after the opening section with
 *  fetchpriority="low" and data-below, so first paint waits only on opening styles, below-the-fold
 *  sections reveal atomically in exact cascade order (no race between desktop/footer/phone rules),
 *  and inner pages keep their own small footer stylesheet in <head>. Also strip HTML comments. */
const deferBelowStyles = {
  name: "defer-below-styles",
  hooks: {
    "astro:build:done": ({ dir }) => {
      const outDir = fileURLToPath(dir);
      const indexPath = join(outDir, "index.html");
      let indexHtml = readFileSync(indexPath, "utf8");
      const grab = (name) => {
        const re = new RegExp(`<link rel="stylesheet" href="(/_astro/${name}\\.[^"]+\\.css)"[^>]*>`);
        const m = indexHtml.match(re);
        if (!m) throw new Error(`defer-below-styles: missing ${name} stylesheet link in index.html`);
        return { tag: m[0], href: m[1], path: join(outDir, m[1].slice(1)) };
      };
      const footer = grab("footer");
      const below = grab("below");
      const phoneBelow = grab("phone-below");

      // Preserve exact original cascade order: SiteFooter -> below-the-fold index -> phone-below.
      const merged = [
        readFileSync(footer.path, "utf8"),
        readFileSync(below.path, "utf8"),
        `@media (width < 761px){${readFileSync(phoneBelow.path, "utf8")}}`,
      ].join("\n");
      const hash = createHash("sha256").update(merged).digest("base64url").slice(0, 8);
      const mergedHref = `/_astro/below.${hash}.css`;
      const mergedPath = join(outDir, mergedHref.slice(1));
      writeFileSync(mergedPath, merged);
      for (const old of [below.path, phoneBelow.path]) {
        if (old !== mergedPath) unlinkSync(old);
      }

      indexHtml = indexHtml.replace(footer.tag, "").replace(below.tag, "");
      indexHtml = indexHtml.replace(phoneBelow.tag, `<link rel="stylesheet" href="${mergedHref}" fetchpriority="low" data-below>`);
      writeFileSync(indexPath, indexHtml);

      for (const entry of readdirSync(outDir)) {
        if (!entry.endsWith(".html")) continue;
        const p = join(outDir, entry);
        writeFileSync(p, readFileSync(p, "utf8").replace(/<!--[\s\S]*?-->/g, ""));
      }
    },
  },
};

/** Vite wraps every `import()` in a helper that first loads the styles the imported script brings (2 KB in
 *  the home page's script). The scripts loaded this way, the scene, a desktop's and a phone's, bring none:
 *  here the helper only imports, and a build where one does bring some stops. */
const plainImports = {
  name: "plain-imports",
  enforce: "pre",
  apply: "build",
  applyToEnvironment: (environment) => environment.name === "client",
  load: {
    filter: { id: /^\0vite\/preload-helper/ },
    handler: () => "export const __vitePreload = (load) => load();",
  },
  generateBundle(_, bundle) {
    for (const file of Object.values(bundle))
      if (file.type === "chunk" && file.isDynamicEntry && file.viteMetadata?.importedCss.size) this.error(`${file.fileName} brings styles, which a plain import() doesn't load`);
  },
};

/** The script before the first paint (boot.js) is a file taken as it is: here it's minified like the
 *  others. */
const smallBoot = {
  name: "small-boot",
  apply: "build",
  async generateBundle(_, bundle) {
    for (const file of Object.values(bundle)) {
      if (file.type !== "asset" || !/(?:^|\/)boot\.[\w-]+\.js$/.test(file.fileName)) continue;
      const { code, errors } = await minify("boot.js", String(file.source));
      if (errors.length) this.error(errors[0].message);
      file.source = code;
    }
  },
};

/** The home page's own script in one file (src/scripts/home.ts): the demo, its player and the opening.
 *  What the other pages load too, the bar and what it needs, stays apart, in `page`, so they don't
 *  fetch the demo. What only a desktop needs (src/scripts/desk.ts) and what only a phone does
 *  (src/scripts/phone.ts) are loaded with an import(), a file each named after its entry: neither
 *  visitor downloads the other's, and scripts/budget.mjs tells them apart by these names. */
const groups = [
  { name: "page", test: /[\\/]src[\\/]scripts[\\/](?:anchors|bar|clock|moves|page|release|selection|settled|theme|underline)\./, priority: 1 },
  { name: "player", test: /[\\/]src[\\/](?:demo[\\/](?!window-drag)|scripts[\\/](?:faq|first(?:-math)?\.|fit|home|journey|leaves-out|light|notes|numbers|segmented))/ },
];

/** Split below-the-fold home CSS and SiteFooter CSS into their own chunks during prerender so the
 *  home page can move them out of <head> without duplicating CSS across inner pages. */
const styleGroups = [
  { name: "footer", test: /[\\/]src[\\/]components[\\/]SiteFooter\.astro\?astro&type=style/, priority: 2 },
  {
    name: "below",
    test: /[\\/]src[\\/](?:styles[\\/](?:replica|pieces|app-controls|key-guide)\.css|components[\\/](?:(?:Stage|Window|Replica|Shelf|Segmented|Memory|NowPlaying|Kept|Detail|KeyGuide)\.astro|(?:sections|pieces)[\\/][^?]+\.astro)\?astro&type=style)/,
    priority: 1,
  },
];

// Static output only: the site is a few files on Cloudflare's static assets.
//
// Every script and stylesheet is a file under /_astro/, never inlined into a page, so the
// Content-Security-Policy in public/_headers allows scripts and style sheets from 'self' alone
// (no hashes to keep in step). tests/csp.spec.ts fails if a page grows an inline one.
export default defineConfig({
  site: "https://featherplay.candygoogy.dev",
  output: "static",
  trailingSlash: "ignore",
  scopedStyleStrategy: "class",
  build: { inlineStylesheets: "never", format: "file" },
  integrations: [scene, deferBelowStyles],
  vite: {
    plugins: [plainImports, smallBoot],
    build: {
      // Keep native nesting and the prefixes Safari 17 needs, including -webkit-backdrop-filter.
      cssTarget: "safari17.2",
      // Scripts and styles are never inlined (the CSP); other assets keep Vite's default.
      assetsInlineLimit: (file) => (/\.(?:m?js|css)$/.test(file) ? false : undefined),
    },
    environments: {
      client: { build: { rolldownOptions: { output: { codeSplitting: { groups } } } } },
      prerender: { build: { rolldownOptions: { output: { codeSplitting: { groups: styleGroups } } } } },
    },
  },
  devToolbar: { enabled: false },
  compressHTML: true,
});
