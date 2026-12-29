#!/usr/bin/env node
/**
 * Compare two capture directories (capture.mjs output).
 *
 *   node scripts/visual/compare.mjs BASE_DIR NEW_DIR [--report out.md] [--diff-dir DIR] [--max-lines 60]
 *
 * Per scenario@dpr:
 *   styles  elements added / removed (by key), and for matched elements every difference in
 *           rect, computed style, ::before/::after/::marker/::placeholder, attributes, own text, scroll
 *   pixels  number of differing pixels; DIFF_DIR/<name>.diff.png shows them red over a dimmed base
 * Full per-file style differences go to DIFF_DIR/<name>.styles-diff.txt; the markdown report
 * (stdout when no --report) summarises. Exit code 1 when anything differs or a file is missing.
 * No dependencies: PNGs are decoded and encoded here with node:zlib.
 */
import { readFileSync, writeFileSync, readdirSync, existsSync, mkdirSync } from "node:fs";
import { resolve } from "node:path";
import zlib from "node:zlib";

const args = process.argv.slice(2);
const opt = (name, dflt) => { const i = args.indexOf(`--${name}`); if (i < 0) return dflt; const v = args[i + 1]; args.splice(i, 2); return v; };
const report = opt("report");
const EXPECT = Object.fromEntries((opt("expect-theme", "theme=netrunner,mode=dark,fx=on")).split(",").map((x) => x.split("=")));
const maxLines = Number(opt("max-lines", "60"));
let diffDir = opt("diff-dir");
const [baseDir, newDir] = args;
if (!baseDir || !newDir) { console.error("usage: node compare.mjs BASE_DIR NEW_DIR [--report out.md] [--diff-dir DIR] [--max-lines 60]"); process.exit(2); }
diffDir ??= resolve(newDir, "diff");
mkdirSync(diffDir, { recursive: true });

// ---- PNG ------------------------------------------------------------------
const CRC = new Int32Array(256).map((_, n) => { let c = n; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; return c; });
const crc32 = (buf) => { let c = -1; for (const b of buf) c = CRC[(c ^ b) & 0xff] ^ (c >>> 8); return (c ^ -1) >>> 0; };

function decodePng(file) {
  const buf = readFileSync(file);
  if (buf.readUInt32BE(0) !== 0x89504e47) throw new Error(`${file}: not a PNG`);
  let pos = 8, width = 0, height = 0, depth = 0, ctype = 0, interlace = 0, palette = null, trns = null;
  const idat = [];
  while (pos < buf.length) {
    const len = buf.readUInt32BE(pos), type = buf.toString("ascii", pos + 4, pos + 8), data = buf.subarray(pos + 8, pos + 8 + len);
    if (type === "IHDR") { width = data.readUInt32BE(0); height = data.readUInt32BE(4); depth = data[8]; ctype = data[9]; interlace = data[12]; }
    else if (type === "PLTE") palette = data;
    else if (type === "tRNS") trns = data;
    else if (type === "IDAT") idat.push(data);
    else if (type === "IEND") break;
    pos += 12 + len;
  }
  if (depth !== 8 || interlace) throw new Error(`${file}: only 8-bit non-interlaced PNGs are supported (depth ${depth}, interlace ${interlace})`);
  const channels = { 0: 1, 2: 3, 3: 1, 4: 2, 6: 4 }[ctype];
  const raw = zlib.inflateSync(Buffer.concat(idat));
  const stride = width * channels;
  const px = Buffer.alloc(width * height * 4);
  let prev = Buffer.alloc(stride), cur = Buffer.alloc(stride);
  for (let y = 0; y < height; y++) {
    const f = raw[y * (stride + 1)];
    const line = raw.subarray(y * (stride + 1) + 1, (y + 1) * (stride + 1));
    for (let x = 0; x < stride; x++) {
      const a = x >= channels ? cur[x - channels] : 0, b = prev[x], c = x >= channels ? prev[x - channels] : 0;
      let v = line[x];
      if (f === 1) v += a; else if (f === 2) v += b; else if (f === 3) v += (a + b) >> 1;
      else if (f === 4) { const p = a + b - c, pa = Math.abs(p - a), pb = Math.abs(p - b), pc = Math.abs(p - c); v += pa <= pb && pa <= pc ? a : pb <= pc ? b : c; }
      cur[x] = v & 0xff;
    }
    for (let x = 0; x < width; x++) {
      const o = (y * width + x) * 4, i = x * channels;
      if (ctype === 6) { px[o] = cur[i]; px[o + 1] = cur[i + 1]; px[o + 2] = cur[i + 2]; px[o + 3] = cur[i + 3]; }
      else if (ctype === 2) { px[o] = cur[i]; px[o + 1] = cur[i + 1]; px[o + 2] = cur[i + 2]; px[o + 3] = 255; }
      else if (ctype === 0) { px[o] = px[o + 1] = px[o + 2] = cur[i]; px[o + 3] = 255; }
      else if (ctype === 4) { px[o] = px[o + 1] = px[o + 2] = cur[i]; px[o + 3] = cur[i + 1]; }
      else if (ctype === 3) { const k = cur[i]; px[o] = palette[k * 3]; px[o + 1] = palette[k * 3 + 1]; px[o + 2] = palette[k * 3 + 2]; px[o + 3] = trns && k < trns.length ? trns[k] : 255; }
    }
    [prev, cur] = [cur, prev];
  }
  return { width, height, px };
}

function encodePng(file, width, height, px) {
  const raw = Buffer.alloc((width * 4 + 1) * height);
  for (let y = 0; y < height; y++) px.copy(raw, y * (width * 4 + 1) + 1, y * width * 4, (y + 1) * width * 4);
  const chunk = (type, data) => {
    const b = Buffer.alloc(12 + data.length);
    b.writeUInt32BE(data.length, 0); b.write(type, 4, "ascii"); data.copy(b, 8);
    b.writeUInt32BE(crc32(b.subarray(4, 8 + data.length)), 8 + data.length);
    return b;
  };
  const ihdr = Buffer.alloc(13); ihdr.writeUInt32BE(width, 0); ihdr.writeUInt32BE(height, 4); ihdr[8] = 8; ihdr[9] = 6;
  writeFileSync(file, Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), chunk("IHDR", ihdr), chunk("IDAT", zlib.deflateSync(raw, { level: 6 })), chunk("IEND", Buffer.alloc(0))]));
}

function pixelDiff(aFile, bFile, outFile) {
  const a = decodePng(aFile), b = decodePng(bFile);
  if (a.width !== b.width || a.height !== b.height) return { size: `${a.width}x${a.height} → ${b.width}x${b.height}`, count: Math.max(a.width * a.height, b.width * b.height) };
  let count = 0, x0 = Infinity, y0 = Infinity, x1 = -1, y1 = -1;
  const out = Buffer.alloc(a.px.length);
  for (let i = 0, p = 0; i < a.px.length; i += 4, p++) {
    const same = a.px[i] === b.px[i] && a.px[i + 1] === b.px[i + 1] && a.px[i + 2] === b.px[i + 2] && a.px[i + 3] === b.px[i + 3];
    if (same) { const g = (a.px[i] * 0.3 + a.px[i + 1] * 0.59 + a.px[i + 2] * 0.11) * 0.35; out[i] = out[i + 1] = out[i + 2] = g; out[i + 3] = 255; continue; }
    count++;
    const x = p % a.width, y = (p / a.width) | 0;
    if (x < x0) x0 = x; if (y < y0) y0 = y; if (x > x1) x1 = x; if (y > y1) y1 = y;
    out[i] = 255; out[i + 1] = 0; out[i + 2] = 64; out[i + 3] = 255;
  }
  if (count) encodePng(outFile, a.width, a.height, out);
  return { count, total: a.width * a.height, box: count ? [x0, y0, x1, y1] : null };
}

// ---- styles ---------------------------------------------------------------
/** Rebuild the full style map of every element from the parent deltas. */
function expand(file) {
  // The dev server's port is not part of the look: asset URLs (url("http://localhost:N/…")) are compared without it.
  const doc = JSON.parse(readFileSync(file, "utf8").replace(/url\(\\"http:\/\/(?:localhost|127\.0\.0\.1):\d+\//g, 'url(\\"http://localhost/'));
  const fulls = [];
  const map = new Map();
  for (const [i, el] of doc.elements.entries()) {
    const base = el.p >= 0 ? fulls[el.p] : {};
    const f = { ...base };
    for (const k in el.s) { if (el.s[k] === null) delete f[k]; else f[k] = el.s[k]; }
    fulls[i] = f;
    const ps = {};
    for (const [name, d] of Object.entries(el.ps ?? {})) { const m = { ...f }; for (const k in d) { if (d[k] === null) delete m[k]; else m[k] = d[k]; } ps[name] = m; }
    const attrs = { ...(el.a ?? {}) };
    // The theme engine's own markers on <html> (data-theme, data-mode, data-fx-*) say which
    // theme is shown; the look itself is compared through the computed styles and pixels.
    // A capture taken before the engine existed has none; a later one must show the expected
    // theme (EXPECT_THEME, default netrunner/dark with every effect on), or it is a difference.
    if (el.k === "html:0") for (const n of Object.keys(attrs)) {
      const m = /^data-(theme|mode|fx-[a-z]+)$/.exec(n);
      if (!m) continue;
      const want = m[1] === "theme" ? EXPECT.theme : m[1] === "mode" ? EXPECT.mode : EXPECT.fx;
      if (attrs[n] === want) delete attrs[n];
    }
    map.set(el.k, { style: f, rect: el.r, attrs, text: el.t ?? "", scroll: el.sc ?? null, pseudo: ps, order: i });
  }
  return { doc, map };
}

const q = (v) => (v === undefined ? "∅" : JSON.stringify(v));
function styleDiff(aFile, bFile) {
  const A = expand(aFile), B = expand(bFile);
  const lines = [];
  const agg = [];
  const added = [...B.map.keys()].filter((k) => !A.map.has(k));
  const removed = [...A.map.keys()].filter((k) => !B.map.has(k));
  for (const k of removed) lines.push(`- REMOVED ${k}`);
  for (const k of added) lines.push(`+ ADDED   ${k}`);
  let props = 0;
  const cmpMaps = (key, label, a, b) => {
    for (const p of new Set([...Object.keys(a), ...Object.keys(b)])) {
      if (a[p] === b[p]) continue;
      props++;
      lines.push(`~ ${key}${label} { ${p}: ${q(a[p])} → ${q(b[p])} }`);
      agg.push(`${label || ""}${p}: ${q(a[p])} → ${q(b[p])}`);
    }
  };
  for (const [k, a] of A.map) {
    const b = B.map.get(k);
    if (!b) continue;
    if (a.rect.join() !== b.rect.join()) { lines.push(`~ ${k} rect ${a.rect.join(",")} → ${b.rect.join(",")}`); agg.push("rect"); }
    if (a.text !== b.text) { lines.push(`~ ${k} text ${q(a.text)} → ${q(b.text)}`); agg.push("text"); }
    if (JSON.stringify(a.scroll) !== JSON.stringify(b.scroll)) { lines.push(`~ ${k} scroll ${q(a.scroll)} → ${q(b.scroll)}`); agg.push("scroll"); }
    for (const n of new Set([...Object.keys(a.attrs), ...Object.keys(b.attrs)])) {
      if (a.attrs[n] !== b.attrs[n]) { lines.push(`~ ${k} [${n}] ${q(a.attrs[n])} → ${q(b.attrs[n])}`); agg.push(`[${n}]`); }
    }
    cmpMaps(k, "", a.style, b.style);
    for (const n of new Set([...Object.keys(a.pseudo), ...Object.keys(b.pseudo)])) {
      if (!a.pseudo[n]) { lines.push(`+ ADDED   ${k}${n}`); agg.push(`${n} added`); continue; }
      if (!b.pseudo[n]) { lines.push(`- REMOVED ${k}${n}`); agg.push(`${n} removed`); continue; }
      cmpMaps(k, n, a.pseudo[n], b.pseudo[n]);
    }
  }
  return { lines, agg, added: added.length, removed: removed.length, props, elements: [A.map.size, B.map.size] };
}

// ---- run ------------------------------------------------------------------
const names = (dir) => new Set(readdirSync(dir).filter((f) => /\.(png|styles\.json)$/.test(f) && !f.includes(".FAILED.") && !f.endsWith(".diff.png")).map((f) => f.replace(/\.(png|styles\.json)$/, "")));
const baseNames = names(baseDir), newNames = names(newDir);
const all = [...new Set([...baseNames, ...newNames])].sort();
const rows = [];
const aggregate = new Map();
let differing = 0;
for (const n of all) {
  const row = { name: n, missing: null, style: null, px: null };
  if (!baseNames.has(n)) row.missing = "only in NEW";
  else if (!newNames.has(n)) row.missing = "only in BASE";
  else {
    const sa = resolve(baseDir, `${n}.styles.json`), sb = resolve(newDir, `${n}.styles.json`);
    if (existsSync(sa) && existsSync(sb)) row.style = styleDiff(sa, sb); else row.missing = "styles.json missing";
    const pa = resolve(baseDir, `${n}.png`), pb = resolve(newDir, `${n}.png`);
    if (existsSync(pa) && existsSync(pb)) row.px = pixelDiff(pa, pb, resolve(diffDir, `${n}.diff.png`)); else row.missing = "png missing";
  }
  const sdiff = row.style ? row.style.lines.length : 0;
  const pdiff = row.px ? row.px.count : 0;
  row.differs = !!row.missing || sdiff > 0 || pdiff > 0 || !!row.px?.size;
  if (row.differs) differing++;
  if (row.style?.lines.length) writeFileSync(resolve(diffDir, `${n}.styles-diff.txt`), row.style.lines.join("\n") + "\n");
  for (const a of row.style?.agg ?? []) aggregate.set(a, (aggregate.get(a) ?? 0) + 1);
  rows.push(row);
  console.error(`${row.differs ? "DIFF" : "same"}  ${n}${row.missing ? `  (${row.missing})` : ""}${sdiff ? `  styles: ${sdiff} lines` : ""}${pdiff ? `  pixels: ${pdiff}` : ""}`);
}

const md = [];
md.push(`# Visual comparison`, "", `- BASE: \`${resolve(baseDir)}\``, `- NEW: \`${resolve(newDir)}\``, `- diff images and full style diffs: \`${resolve(diffDir)}\``, "");
md.push(`**${differing === 0 ? "NO DIFFERENCES" : `${differing} of ${all.length} captures differ`}** (${all.length} captures compared)`, "");
md.push("| capture | elements base → new | added | removed | style diffs | differing pixels | diff box |", "|---|---|---|---|---|---|---|");
for (const r of rows) {
  if (r.missing) { md.push(`| ${r.name} | ${r.missing} | | | | | |`); continue; }
  const s = r.style, p = r.px;
  md.push(`| ${r.differs ? "**" + r.name + "**" : r.name} | ${s.elements.join(" → ")} | ${s.added} | ${s.removed} | ${s.lines.length - s.added - s.removed} | ${p.size ? `size ${p.size}` : `${p.count}${p.count ? ` (${((100 * p.count) / p.total).toFixed(3)}%)` : ""}`} | ${p.box ? p.box.join(",") : ""} |`);
}
if (aggregate.size) {
  md.push("", "## Most frequent changes (all captures)", "", "| change | occurrences |", "|---|---|");
  for (const [k, n] of [...aggregate].sort((a, b) => b[1] - a[1]).slice(0, 80)) md.push(`| \`${k.replace(/\|/g, "\\|")}\` | ${n} |`);
}
const details = rows.filter((r) => r.differs && !r.missing);
if (details.length) {
  md.push("", "## Details");
  for (const r of details) {
    md.push("", `### ${r.name}`, "");
    if (r.px.count) md.push(`${r.px.count} differing pixels — ![diff](${resolve(diffDir, `${r.name}.diff.png`)})`, "");
    if (r.style.lines.length) {
      md.push("```diff", ...r.style.lines.slice(0, maxLines), ...(r.style.lines.length > maxLines ? [`… ${r.style.lines.length - maxLines} more lines in ${resolve(diffDir, `${r.name}.styles-diff.txt`)}`] : []), "```");
    }
  }
}
const text = md.join("\n") + "\n";
if (report) { writeFileSync(report, text); console.error(`report: ${resolve(report)}`); } else process.stdout.write(text);
console.error(differing ? `${differing} of ${all.length} captures differ` : `no differences in ${all.length} captures`);
process.exit(differing ? 1 : 0);
