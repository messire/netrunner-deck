/** Which Rust files are nothing but tests of their own package, proven from the sources: a name such as x_tests.rs proves nothing. */
import { posix } from "node:path";

const DECLARED = /^([ \t]*)((?:#\[[^\n]*\]\s*)*)(?:pub(?:\([^)\n]*\))?\s+)?mod\s+(\w+)\s*;/gm;
const TEST = /^[ \t]*#\[cfg\((?:test|all\(test\b[^\n]*\))\)\]/m, PATH = /#\[path\s*=\s*"([^"\n]+)"\]/;

/**
 * A test module: every `mod x;` that leads to it is under #[cfg(test)], or stands in a test module, and all of them are in its own package.
 * Whatever this reading does not understand (a module within a module, any other string that ends in the file's name, a target of its own) is a doubt:
 * the file then counts as code of the product.
 * files: all of the tree; read: path → text. → Set of paths
 */
export function testModules(files, read) {
  const known = new Set(files), rust = files.filter((f) => f.endsWith(".rs")), manifests = files.filter((f) => /(^|\/)Cargo\.toml$/.test(f));
  const homes = manifests.map((f) => posix.dirname(f)).sort((a, b) => b.length - a.length), home = (f) => homes.find((d) => d === "." || f.startsWith(`${d}/`));
  const from = new Map(), doubt = new Set(), unread = new Set();
  for (const f of [...rust, ...manifests]) {
    let text = read(f);
    const dir = posix.dirname(f), stem = posix.basename(f, ".rs");
    if (f.endsWith(".rs")) text = text.replace(DECLARED, (all, indent, attributes, name) => {
      const path = PATH.exec(attributes)?.[1];
      // An attribute that takes its path from a condition, or one that only a comment holds, is not read.
      if (/cfg_attr|\/[/*]/.test(attributes)) { doubt.add(`${name}.rs`).add("mod.rs"); return all; }
      if (indent) { doubt.add(`${name}.rs`).add("mod.rs"); return all; }
      // Where a crate's root lies is not known here, so both places are taken: one too many only adds a way in.
      const at = path ? [posix.join(dir, path)] : [dir, posix.join(dir, stem)].flatMap((d) => [posix.join(d, `${name}.rs`), posix.join(d, name, "mod.rs")]);
      for (const x of at) if (known.has(x)) from.set(x, [...(from.get(x) ?? []), { by: f, test: TEST.test(attributes) }]);
      return "";
    });
    for (const [, name] of text.matchAll(/([\w-]+\.rs)"/g)) doubt.add(name);
    // A macro that declares modules: which ones, its callers say. Nothing is proven for this package.
    if (/\bmod\s+\$/.test(text)) unread.add(home(f));
  }
  const only = (f, way = []) => !way.includes(f) && !doubt.has(posix.basename(f)) && !unread.has(home(f)) && from.has(f) && from.get(f).every((x) => home(x.by) === home(f) && (x.test || only(x.by, [...way, f])));
  // Another package that takes in the file above takes in its tests as well.
  const abroad = (f, way = []) => !way.includes(f) && (from.get(f) ?? []).some((x) => home(x.by) !== home(f) || abroad(x.by, [...way, f]));
  const target = (f) => /^(src\/bin|tests|examples|benches)\//.test(posix.relative(home(f) ?? ".", f));
  return new Set(rust.filter((f) => !target(f) && only(f) && !abroad(f)));
}
