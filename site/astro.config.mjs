import { defineConfig } from "astro/config";

// Static output only: the site is a few files on Cloudflare's static assets.
export default defineConfig({
  site: "https://featherplay.candygoogy.dev",
  output: "static",
  trailingSlash: "ignore",
  build: { inlineStylesheets: "auto", format: "file" },
  devToolbar: { enabled: false },
  compressHTML: true,
});
