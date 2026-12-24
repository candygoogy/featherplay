// Serves dist/ through Cloudflare's own static-assets runtime (wrangler dev, local only), so
// the tests see real status codes: an unknown path is the 404 page with status 404. Keeps
// wrangler's logs and config off C: and sends no metrics. Never deploys.
import { spawn, spawnSync } from "node:child_process";
import { existsSync } from "node:fs";

const port = process.argv[2] ?? "8788";
const shell = process.platform === "win32";
if (!existsSync("dist/404.html")) spawnSync("pnpm", ["run", "build"], { stdio: "inherit", shell });
const env = {
  ...process.env,
  WRANGLER_SEND_METRICS: "false",
  WRANGLER_LOG_PATH: process.env.WRANGLER_LOG_PATH ?? ".wrangler/logs",
  XDG_CONFIG_HOME: process.env.XDG_CONFIG_HOME ?? ".wrangler/config",
};
const child = spawn("pnpm", ["exec", "wrangler", "dev", "--port", port, "--ip", "127.0.0.1"], { stdio: "inherit", env, shell });
for (const sig of ["SIGINT", "SIGTERM"]) process.on(sig, () => child.kill(sig));
child.on("exit", (code) => process.exit(code ?? 0));
