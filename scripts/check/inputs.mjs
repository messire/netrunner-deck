/** What a check rests on: the key its result is kept under. What is not known here for certain rests on every file of the tree. */
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { homedir, release } from "node:os";
import { join } from "node:path";
import { cleanEnv } from "./run.mjs";
import { CRATES, READERS, SAMPLES, packagesOf } from "./select.mjs";

/** The tool that judges the result. */
const TOOL = /^scripts\/check(\.mjs|\/)/;
/** Settings of cargo and its tools, wherever they lie; every manifest of a workspace is read for each of its packages. */
const CARGO = /(^|\/)(\.cargo\/.*|Cargo\.(toml|lock)|build\.rs|\.?(rustfmt|clippy)\.toml|rust-toolchain(\.toml)?)$/;
const PROSE = /^(docs\/.*|[^/]*\.md)$/;
const SOURCE = { tauri: "src-tauri/src/lib.rs", server: "server/src/main.rs", bench: "tools/sync-bench/client/src/main.rs" };

/** Whether the file is built into the package or read by its tests, also through another package. The table is that of the choice, and the same test proves it. */
const reaches = (f, p) => packagesOf(f).some((q) => q === p || packagesOf(SOURCE[q] ?? `server/crates/${q}/src/lib.rs`).includes(p));

/** → path → whether the check rests on it. Tests that read files as they run must have those among them: scripts/check.test.mjs compares with the sources. */
export function inputsOf(id) {
  const [p] = id.split(" "), of = (rest) => (f) => TOOL.test(f) || rest(f);
  if (id === "typecheck") return of((f) => /^src\/|^(package(-lock)?|tsconfig[^/]*)\.json$/.test(f) || SAMPLES.test(f));
  if (id === "ui") return of((f) => !PROSE.test(f) || READERS.some((r) => r.files.test(f)));
  // tauri.conf.json takes the version from package.json.
  if (SOURCE[p] || CRATES.includes(p)) return of((f) => CARGO.test(f) || reaches(f, p) || (p === "tauri" && f === "package.json"));
  return () => true;
}

/** Settings of the compilers and of Node, time zone and language. Not what differs from one shell or session to the next: then no two would share a result. */
const MATTERS = /^((CARGO|RUSTUP|RUSTC|RUST|RUSTDOC|PKG_CONFIG|ZIG|LIBGHOSTTY_VT|VITE|TAURI)_.*|RUSTC|RUSTFLAGS|RUSTDOCFLAGS|ZIG|NODE_(ENV|PATH)|(HOST_|TARGET_)?(CC|CXX|AR|CFLAGS|CXXFLAGS|CPPFLAGS|LDFLAGS)(_.*)?|(LD_)?LIBRARY_PATH|LIB|INCLUDE|CPATH|C_INCLUDE_PATH|CHROME_PATH|TZ|LANG|LC_ALL|LC_MESSAGES)$/;
const said = new Map();
/** What a program says in this folder: rustup takes another toolchain in each. */
function version(cmd, args, cwd) {
  const k = [cmd, ...args, cwd].join("\0");
  if (!said.has(k)) said.set(k, (() => { try { return execFileSync(cmd, args, { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"], windowsHide: true }); } catch { return "none"; } })());
  return said.get(k);
}
function toolsOf(id, root) {
  const [p] = id.split(" "), own = CRATES.includes(p) || p === "server";
  if (!own && !SOURCE[p]) return [];
  const cwd = own ? join(root, "server") : root, home = process.env.CARGO_HOME ?? join(homedir(), ".cargo");
  const settings = ["config.toml", "config"].map((f) => { try { return readFileSync(join(home, f), "utf8"); } catch { return ""; } });
  return [version("rustc", ["-Vv"], cwd), version("cargo", ["-V"], cwd), p === "server" ? version(process.env.ZIG || "zig", ["version"], cwd) : "", ...settings];
}

/** files: every file of the tree, path → its id. how: the commands and whatever else tells two results of one check apart. */
export function keyOf(id, how, files, root) {
  const rests = inputsOf(id), hash = createHash("sha256");
  // Where the build folder lies changes no result, and each worktree may have its own.
  const env = Object.entries(cleanEnv()).filter(([k]) => MATTERS.test(k.toUpperCase()) && k !== "CARGO_TARGET_DIR").sort(([a], [b]) => (a < b ? -1 : 1));
  hash.update(JSON.stringify([2, id, how, process.platform, process.arch, release(), process.getuid?.(), process.version, env, toolsOf(id, root)]));
  for (const [path, at] of files) if (rests(path)) hash.update(`\0${path}\0${at}`);
  return hash.digest("hex").slice(0, 32);
}
