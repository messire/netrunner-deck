/// <reference types="vitest/config" />
import { defineConfig } from "vite";
import solid from "vite-plugin-solid";
import { execSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { cssFor, firstPaintVariant } from "./src/theme/css";
import { bootScript } from "./src/theme/boot";
import { netrunner } from "./src/theme/themes/netrunner";
import { zen } from "./src/theme/themes/zen";
import { classic } from "./src/theme/themes/classic";
import { plain } from "./src/theme/fixtures/plain";

// The build line at the bottom of the window: version, commit, build time.
const version = JSON.parse(readFileSync(new URL("./package.json", import.meta.url), "utf8")).version as string;
const git = (args: string) => { try { return execSync(`git ${args}`, { stdio: ["ignore", "pipe", "ignore"] }).toString().trim(); } catch { return ""; } };
const commit = process.env.DECK_BUILD_COMMIT || git("rev-parse --short=7 HEAD") || "unknown";
const dirty = !process.env.DECK_BUILD_COMMIT && git("status --porcelain --untracked-files=no") !== "";

// Tauri expects a fixed port and no HMR overlay noise in the webview.
// The default theme's tokens go into the page itself, so the first paint already has them.
// Right after it, /theme-boot.js (src/theme/boot.ts; a file, not inline, for the CSP) puts the
// stored variant in its place before the body is parsed, if it is another one. The theme engine
// then takes this <style> over. Fixtures are carried in development only, as the registry does.
// Pictures (`url()` tokens) are left out of the inline copy: their files are resolved by Vite inside
// the app bundle (new URL(…, import.meta.url) in the theme file), and the engine applies them
// before the first render (firstPaintVariant, src/theme/css.ts; theme-boot.js does the same).
const firstPaint = firstPaintVariant(netrunner.variants.dark!);
const firstPaintTheme = (dev: boolean) => {
  const boot = bootScript(dev ? [netrunner, zen, classic, plain] : [netrunner, zen, classic]);
  return {
    name: "deck-first-paint-theme",
    transformIndexHtml: () => [
      { tag: "style", attrs: { id: "deck-theme" }, children: cssFor(firstPaint), injectTo: "head-prepend" as const },
      { tag: "script", attrs: { src: "/theme-boot.js" }, injectTo: "head-prepend" as const },
    ],
    configureServer(server: { middlewares: { use: (path: string, fn: (req: unknown, res: { setHeader: (k: string, v: string) => void; end: (s: string) => void }) => void) => void } }) {
      server.middlewares.use("/theme-boot.js", (_req, res) => { res.setHeader("Content-Type", "text/javascript"); res.end(boot); });
    },
    generateBundle(this: { emitFile: (f: { type: "asset"; fileName: string; source: string }) => void }) {
      this.emitFile({ type: "asset", fileName: "theme-boot.js", source: boot });
    },
  };
};

export default defineConfig(({ command }) => ({
  plugins: [solid(), firstPaintTheme(command === "serve")],
  define: {
    __DECK_VERSION__: JSON.stringify(version),
    __DECK_COMMIT__: JSON.stringify(dirty ? `${commit}+` : commit),
    __DECK_BUILT__: JSON.stringify(new Date().toISOString()),
  },
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  // Every bare import the app makes, pre-bundled at server start. Otherwise Vite discovers one
  // late (e.g. @tauri-apps/api/webviewWindow), re-optimises at run time and reloads, and a page
  // caught in between gets two solid-js instances (effects then run synchronously and fail).
  // Keep this list in step with the app's imports.
  optimizeDeps: {
    include: [
      "solid-js", "solid-js/web", "solid-js/store",
      "@tauri-apps/api/core", "@tauri-apps/api/event", "@tauri-apps/api/window", "@tauri-apps/api/webviewWindow",
      "@xterm/xterm", "@xterm/addon-fit", "marked", "dompurify",
    ],
  },
  envPrefix: ["VITE_", "TAURI_"],
  build: { target: "es2022", minify: "esbuild", sourcemap: true },
  test: {
    // Pure-logic modules only (dialogue, keys, events); no DOM, no xterm.
    environment: "node",
    include: ["src/**/*.test.ts", "plugins/**/*.test.mjs", "scripts/check.test.mjs", "scripts/check.runs.test.mjs"],
  },
}));
