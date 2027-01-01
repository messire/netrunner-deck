// Only on the runner: the stand-in's data in the real window, whose own API stays native.
import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
const edit = (file, pairs) => {
  let s = readFileSync(file, "utf8");
  for (const [a, b] of pairs) { if (!s.includes(a)) throw new Error(`${file}: not found: ${a}`); s = s.replace(a, () => b); }
  writeFileSync(file, s);
};
edit("src/tauri.ts", [
  ["inTauri || !import.meta.env.DEV ? tauriInvoke", "!import.meta.env.DEV ? tauriInvoke"],
  ["inTauri || !import.meta.env.DEV ? tauriListen", "!import.meta.env.DEV ? tauriListen"],
  ['name: "deck-server · try"', 'name: "deck-server on a machine with a very long name that goes on and on"'],
  ['{ id: "herdr", name: "herdr"', '{ id: "herdr", name: "another server whose name is a whole sentence of its own"'],
]);
const conf = JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8"));
// wry sets these arguments itself: its own default ones, and the port.
conf.app.windows[0].additionalBrowserArgs = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --remote-debugging-port=9222";
writeFileSync("src-tauri/tauri.conf.json", JSON.stringify(conf, null, 2));
mkdirSync("dist", { recursive: true });
writeFileSync("dist/index.html", "<!doctype html>");
