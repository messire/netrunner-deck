#!/usr/bin/env node
// `older-version.mjs A B`: exit 0 when version A comes before B (SemVer order,
// pre-releases included), else 1. release.yml uses it so that a fix of an
// older Stable never moves the Preview channel back.
const parse = (v) => {
  const m = /^v?(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?$/.exec(v ?? "");
  if (!m) { console.error(`not a version: ${v}`); process.exit(2); }
  return { core: m.slice(1, 4).map(Number), pre: m[4]?.split(".") ?? null };
};
const num = (s) => /^\d+$/.test(s);
const compare = (a, b) => {
  for (let i = 0; i < 3; i++) if (a.core[i] !== b.core[i]) return a.core[i] - b.core[i];
  if (!a.pre || !b.pre) return (a.pre ? 0 : 1) - (b.pre ? 0 : 1);
  for (let i = 0; i < Math.max(a.pre.length, b.pre.length); i++) {
    const [x, y] = [a.pre[i], b.pre[i]];
    if (x === undefined || y === undefined) return x === undefined ? -1 : 1;
    if (x === y) continue;
    if (num(x) && num(y)) return x - y;
    if (num(x) !== num(y)) return num(x) ? -1 : 1;
    return x < y ? -1 : 1;
  }
  return 0;
};
const [a, b] = process.argv.slice(2).map(parse);
process.exit(compare(a, b) < 0 ? 0 : 1);
