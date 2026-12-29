#!/usr/bin/env node
/** Serves a tree for capture.mjs and behaviour.mjs on a free port: node scripts/visual/serve.mjs ROOT. Prints "READY URL". */
import { createServer as net } from "node:net";
import { join, resolve } from "node:path";
import { createServer } from "vite";

const root = resolve(process.argv[2] ?? ".");
const port = await new Promise((r) => { const s = net().listen(0, "127.0.0.1", () => { const p = s.address().port; s.close(() => r(p)); }); });
process.chdir(root); // vite.config.ts asks git where it stands
// node_modules may be a link or a parent's: its files are let through, and the cache is this tree's own.
const server = await createServer({ root, configFile: join(root, "vite.config.ts"), cacheDir: join(root, ".local/vite"), server: { host: "127.0.0.1", port, strictPort: true, hmr: false, watch: null, fs: { strict: false } } });
await server.listen();
console.log(`READY http://127.0.0.1:${port}`);
