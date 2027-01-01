/**
 * The UI reads its look from the theme (docs/theming.md › No hardcoded look):
 * no colour or font family written into a stylesheet or a screen, no var() with
 * a fallback, no custom property that nothing defines, none of v0.21's short
 * palette names. Exceptions are listed in ALLOWED with the reason; each must
 * still match something, so a stale entry fails too.
 */
import { readdirSync, readFileSync } from "node:fs";
import { join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { TOKEN_NAMES } from "./contract";

/** Named CSS colours (CSS Color 4) — a value word that is one of these is a literal. */
const NAMED = new Set(("aliceblue antiquewhite aqua aquamarine azure beige bisque black blanchedalmond blue blueviolet brown burlywood cadetblue chartreuse chocolate coral cornflowerblue cornsilk crimson cyan darkblue darkcyan darkgoldenrod darkgray darkgreen darkgrey darkkhaki darkmagenta darkolivegreen darkorange darkorchid darkred darksalmon darkseagreen darkslateblue darkslategray darkslategrey darkturquoise darkviolet deeppink deepskyblue dimgray dimgrey dodgerblue firebrick floralwhite forestgreen fuchsia gainsboro ghostwhite gold goldenrod gray green greenyellow grey honeydew hotpink indianred indigo ivory khaki lavender lavenderblush lawngreen lemonchiffon lightblue lightcoral lightcyan lightgoldenrodyellow lightgray lightgreen lightgrey lightpink lightsalmon lightseagreen lightskyblue lightslategray lightslategrey lightsteelblue lightyellow lime limegreen linen magenta maroon mediumaquamarine mediumblue mediumorchid mediumpurple mediumseagreen mediumslateblue mediumspringgreen mediumturquoise mediumvioletred midnightblue mintcream mistyrose moccasin navajowhite navy oldlace olive olivedrab orange orangered orchid palegoldenrod palegreen paleturquoise palevioletred papayawhip peachpuff peru pink plum powderblue purple rebeccapurple red rosybrown royalblue saddlebrown salmon sandybrown seagreen seashell sienna silver skyblue slateblue slategray slategrey snow springgreen steelblue tan teal thistle tomato turquoise violet wheat white whitesmoke yellow yellowgreen").split(" "));
/** A hex colour standing as a value (start, space, `(`, `,`, `:` before it; end, space, `)`, `,`, `;`, quote, `!` after). */
const HEX = /(?:^|[\s(,:])#(?:[0-9a-fA-F]{3,4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})(?=$|[\s),;"'`!])/g;
/**
 * A hex colour in a stylesheet value: always. In a TS string: one with a letter
 * (`#f03`), or an all-digit one (`#000`) when the string is that colour alone or
 * reads as CSS (`px`, `:`, `,`, `solid`…), so "issue #1234" is left alone.
 */
const hexIn = (text: string, css: boolean) => [...text.matchAll(HEX)].some((m) => {
  const h = m[0].replace(/^[\s(,:]/, "");
  return css || /[a-f]/i.test(h) || text.trim() === h || /px|:|,|\b(?:solid|dashed|dotted|inset)\b/.test(text);
});
/** A colour function: always builds a colour from literal numbers (`color-mix()` is checked by its inputs). */
const COLOUR_FN = /\b(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch|color)\(/i;
/** A 24-bit SGR colour with literal numbers (`\x1b[38;2;255;246;168m`): Deck's own terminal tint, which comes from a `term-*` token. */
const SGR_RGB = /(?:\\x1b|\\u001b|\\033|\x1b)\[(?:[0-9;]*;)?[34]8;2;\d+;\d+;\d+/;
const FALLBACK = /var\(\s*--[\w-]+\s*,/;
const VAR_REF = /var\(\s*--([\w-]+)\s*\)/g;
/** v0.21's palette and font short names: no rule or screen may read or define them again. */
const OLD = ["red", "dred", "cy", "tcy", "yel", "grn", "org", "bg", "pan", "line", "mut", "txt", "fh", "ft", "fm"];
const OLD_REF = new RegExp(`--(?:${OLD.join("|")})(?![\\w-])`);
/** CSS properties that carry a colour: a named colour word in their value is a literal. */
const COLOUR_PROP = /^(?:--[\w-]+|color|background(?:-color|-image)?|border(?:-(?:top|right|bottom|left|block|inline)(?:-start|-end)?)?(?:-color)?|outline(?:-color)?|fill|stroke|stop-color|flood-color|lighting-color|caret-color|accent-color|column-rule(?:-color)?|text-decoration(?:-color)?|text-emphasis(?:-color)?|(?:box|text)-shadow|filter|scrollbar-color|mask|-webkit-text-stroke(?:-color)?|-webkit-text-fill-color)$/i;
/** The same in a style object (camelCase keys). */
const COLOUR_KEY = /^(?:color|background(?:Color|Image)?|border\w*Color|border(?:Top|Right|Bottom|Left)?|outline(?:Color)?|fill|stroke|stopColor|floodColor|caretColor|accentColor|textDecorationColor|(?:box|text)Shadow|filter|scrollbarColor)$/;
/** JSX attributes that take a colour (SVG paint and Deck's own `color` prop of Tag / Badge). */
const COLOUR_ATTR = /^(?:color|fill|stroke|stop-color|flood-color|lighting-color|background|bgcolor)$/;
/** Words a font value may hold that are not a family. */
const FONT_WORDS = new Set(["serif", "sans-serif", "monospace", "cursive", "fantasy", "system-ui", "ui-serif", "ui-sans-serif", "ui-monospace", "ui-rounded",
  "emoji", "math", "fangsong", "inherit", "initial", "unset", "revert", "normal", "bold", "bolder", "lighter", "italic", "oblique", "small-caps",
  "condensed", "expanded", "semi-condensed", "semi-expanded", "caption", "icon", "menu", "message-box", "small-caption", "status-bar"]);

/**
 * Technical exceptions: [file, what may stay (matched on the line), why]. Each
 * must match at least once (the test says when one no longer does).
 */
const ALLOWED: [file: RegExp, line: RegExp, why: string][] = [
  [/^styles\/\w+\.css$/, /font:0\/0 a[;}]/,
    "the zero-size font hack on an empty decoration layer (account card / map frame): it never draws text"],
  [/^components\/TerminalView\.tsx$/, /lineHeight: 1\.25/,
    "the row height of xterm's character grid (terminal geometry, an xterm option)"],
];
const allowed = (file: string, line: string) => ALLOWED.some(([f, l]) => f.test(file) && l.test(line));

/**
 * Type sizes, line heights and control metrics are theme roles (TH-08 #25: `size-*`, `leading-*`,
 * `control-*`, `mark-*`). These stay literal on purpose: [file, rule (matched on the line), the
 * declaration, why]. Each must match at least once.
 */
const TYPE_ALLOWED: [file: RegExp, line: RegExp, decl: RegExp, why: string][] = [
  [/^styles\/\w+\.css$/, /\.bio \.num\{|\.chat-chip\{|\.ss\.as>\*\{/, /^line-height:20px$/,
    "a one-line box 20px high (account number, model chip, archive row cells): the line height is the box, not the text's leading"],
  [/^styles\/\w+\.css$/, /\.ss\.as \.ac-name\.none\{/, /^font:var\(--size-code\)\/20px var\(--font-mono\)$/,
    "the same 20px archive row cell as the name beside it"],
  [/^styles\/\w+\.css$/, /\.car\{/, /^line-height:22px$/, "the expand chevron centred in its 22px button"],
  [/^styles\/\w+\.css$/, /\.tr-tg,/, /^line-height:18px$/, "the fold toggles centred in their 18px buttons"],
  [/^styles\/\w+\.css$/, /\.warn-tri\{/, /\/11px var\(--font-mono\)$/, "the \"!\" set on the warning triangle's 11px base line"],
  [/^styles\/\w+\.css$/, /\.hrp-tx \.nm\{|\.hrp-path\{/, /^line-height:1\.15$/, "name over path packed into the 50px repository header"],
  [/^styles\/\w+\.css$/, /\.offline\{/, /^line-height:1\.2$/, "the offline banner's two-line wrap inside its frame"],
];
const typeAllowed = (file: string, line: string, decl: string) => TYPE_ALLOWED.some(([f, l, d]) => f.test(file) && l.test(line) && d.test(decl));
/** Type properties by the names a style object gives them. */
const TYPE_KEYS: Readonly<Record<string, string>> = { fontSize: "font-size", "font-size": "font-size", lineHeight: "line-height", "line-height": "line-height", font: "font" };
/** A literal type size or leading in a declaration: what a theme role should give. */
export function typeLiteral(prop: string, value: string): boolean {
  const v = value.replace(/var\([^)]*\)/g, "V").trim();
  if (/^font-size$/i.test(prop)) return /\d/.test(v);
  if (/^line-height$/i.test(prop)) return !/^(?:1|normal|0|inherit|V)$/.test(v);
  if (/^font$/i.test(prop)) {
    if (/^(?:inherit|0\/0 a)$/.test(v)) return false;
    return v.split(/\s+/).some((w) => /^[\d.]+(?:px|em|rem|pt|%)(?:\/|$)/.test(w) || (w.includes("/") && !/\/(?:1|normal|V)$/.test(w)));
  }
  return false;
}

const strip = (css: string) => css.replace(/\/\*[\s\S]*?\*\//g, (c) => c.replace(/[^\n]/g, " "));

interface Finding { file: string; line: number; what: string; text: string }

/** Declarations' values of a stylesheet with their line numbers (selectors, at-rules and keyframe stops left out). */
function values(css: string): { line: number; prop: string; value: string }[] {
  const out: { line: number; prop: string; value: string }[] = [];
  const src = strip(css);
  const re = /(--[\w-]+|[a-z-]+)\s*:\s*([^;{}]+)(?=[;}])/g;
  for (const m of src.matchAll(re)) {
    const before = src.slice(0, m.index);
    // inside a rule body: the last brace before it is an opening one
    if (before.lastIndexOf("{") <= before.lastIndexOf("}")) continue;
    out.push({ line: before.split("\n").length, prop: m[1], value: m[2] });
  }
  return out;
}

/** Font family names in a `font` / `font-family` value: what is left once var(), sizes, weights and keywords are gone. */
function fontFamilies(prop: string, value: string): string[] {
  if (!/^(?:font|font-family)$/i.test(prop)) return [];
  const v = value.replace(/var\([^)]*\)/g, " ").replace(/!important/g, " ");
  const quoted = [...v.matchAll(/"([^"]*)"|'([^']*)'/g)].map((m) => m[1] ?? m[2]);
  const words = v.replace(/"[^"]*"|'[^']*'/g, " ").split(/[\s,]+/).filter(Boolean)
    .filter((w) => !FONT_WORDS.has(w.toLowerCase()) && !/^[\d.]+(?:px|em|rem|%|pt)?(?:\/[\d.]+(?:px|em|rem|%)?)?$/.test(w) && !/^\/(?:[\d.]+(?:px|em|rem|%)?)?$/.test(w) && !/^\d{3}$/.test(w));
  return [...quoted, ...words];
}

/** The colour findings of one CSS value (comments and urls already gone). */
function colourIn(prop: string, value: string): string[] {
  const v = value.replace(/url\([^)]*\)|"[^"]*"|'[^']*'/g, "");
  const found: string[] = [];
  if (hexIn(v, true) || COLOUR_FN.test(v)) found.push("colour literal");
  if (COLOUR_PROP.test(prop) || /color-mix\(/.test(v))
    for (const w of v.toLowerCase().match(/(?<![\w-])[a-z]+(?![\w-(])/g) ?? []) if (NAMED.has(w)) { found.push("named colour"); break; }
  return found;
}

export function checkCss(file: string, css: string, known: Set<string>): Finding[] {
  const found: Finding[] = [];
  const lines = css.split("\n");
  for (const { line, prop, value } of values(css)) {
    const text = `${prop}:${value}`;
    const add = (what: string) => { if (!allowed(file, lines[line - 1] ?? "")) found.push({ file, line, what, text }); };
    colourIn(prop, value).forEach(add);
    if (fontFamilies(prop, value).length) add("font literal");
    if (FALLBACK.test(value)) add("var() fallback");
    if (OLD_REF.test(prop) || OLD_REF.test(value)) add("old short name");
    for (const m of value.matchAll(VAR_REF)) if (!known.has(m[1])) add(`unknown --${m[1]}`);
    if (typeLiteral(prop, value) && !typeAllowed(file, lines[line - 1] ?? "", text.trim())) add("type literal");
  }
  return found;
}

/**
 * String and template literals of a TS/TSX source with their line numbers and
 * the code just before them (to see `fill=`, `color:` or `setProperty("--x", `).
 * A small lexer: comments, regex literals and `${}` code are skipped; strings
 * inside `${}` are literals of their own; a template's `${}` reads as `${}`.
 */
export function literals(src: string): { line: number; text: string; before: string }[] {
  const out: { line: number; text: string; before: string }[] = [];
  let i = 0;
  const lineAt = (at: number) => src.slice(0, at).split("\n").length;
  const codeBefore = (at: number) => src.slice(Math.max(0, at - 80), at);
  const lastSignificant = (at: number) => { let j = at - 1; while (j >= 0 && /\s/.test(src[j])) j--; return j < 0 ? "" : src[j]; };
  const wordBefore = (at: number) => /(\w+)\s*$/.exec(src.slice(Math.max(0, at - 12), at))?.[1] ?? "";
  // returns the index after a template literal starting at `start` (the backtick)
  const template = (start: number): number => {
    let j = start + 1, text = "";
    while (j < src.length && src[j] !== "`") {
      if (src[j] === "\\") { text += src.slice(j, j + 2); j += 2; continue; }
      if (src[j] === "$" && src[j + 1] === "{") { j = code(j + 2, "}"); text += "${}"; continue; }
      text += src[j++];
    }
    out.push({ line: lineAt(start), text, before: codeBefore(start) });
    return j + 1;
  };
  // scans code until the closing `close` at depth 0 (or the end); returns the index after it
  const code = (start: number, close: string | null): number => {
    let j = start, depth = 0;
    while (j < src.length) {
      const c = src[j];
      if (c === "/" && src[j + 1] === "/") { j = src.indexOf("\n", j); if (j < 0) return src.length; continue; }
      if (c === "/" && src[j + 1] === "*") { j = src.indexOf("*/", j + 2); if (j < 0) return src.length; j += 2; continue; }
      if (c === '"' || c === "'") {
        let k = j + 1;
        while (k < src.length && src[k] !== c && src[k] !== "\n") k += src[k] === "\\" ? 2 : 1;
        out.push({ line: lineAt(j), text: src.slice(j + 1, k), before: codeBefore(j) });
        j = k + 1; continue;
      }
      if (c === "`") { j = template(j); continue; }
      if (c === "/") {
        const prev = lastSignificant(j);
        if (prev === "" || "(,=:[!&|?{};+-*%<>~^".includes(prev) || /^(?:return|typeof|case|in|of|void|yield|await)$/.test(wordBefore(j))) {
          let k = j + 1, cls = false;
          while (k < src.length && src[k] !== "\n") {
            if (src[k] === "\\") { k += 2; continue; }
            if (src[k] === "[") cls = true; else if (src[k] === "]") cls = false; else if (src[k] === "/" && !cls) break;
            k++;
          }
          if (src[k] === "/") { j = k + 1; continue; }
        }
      }
      if (close && c === "{") depth++;
      if (close && c === "}") { if (depth === 0) return j + 1; depth--; }
      j++;
    }
    return j;
  };
  code(0, null);
  return out.sort((a, b) => a.line - b.line);
}

export function checkTs(file: string, src: string, known: Set<string>): Finding[] {
  const found: Finding[] = [];
  const lines = src.split("\n");
  for (const { line, text, before } of literals(src)) {
    const add = (what: string) => { if (!allowed(file, lines[line - 1] ?? "")) found.push({ file, line, what, text }); };
    const named = (v: string) => (v.toLowerCase().match(/(?<![\w-])[a-z]+(?![\w-(])/g) ?? []).some((w) => NAMED.has(w));
    // anywhere in a string: a hex colour or a colour function
    if (hexIn(text, false) || COLOUR_FN.test(text) || SGR_RGB.test(text)) add("colour literal");
    // CSS declarations inside the string (style="…", cssText, el.style.x = "…")
    const decls = [...text.matchAll(/(?:^|[;{\s"])(--[\w-]+|[a-z-]+)\s*:\s*([^;{}"]*)/g)];
    for (const [, prop, value] of decls) {
      if (!hexIn(value, false) && !COLOUR_FN.test(value) && (COLOUR_PROP.test(prop) || /color-mix\(/.test(value)) && named(value)) add("named colour");
      if (fontFamilies(prop, value).length) add("font literal");
      if (typeLiteral(prop, value)) add("type literal");
    }
    if (/color-mix\(/.test(text) && !decls.length && named(text.slice(text.indexOf("color-mix(")))) add("named colour");
    // where the string stands: a JSX colour attribute, a style object's colour key, a custom property's value
    const attr = /([\w-]+)\s*=\s*\{?\s*$/.exec(before)?.[1];
    const key = /(?:^|[{,\s])["']?([\w-]+)["']?\s*:\s*$/.exec(before)?.[1];
    const prop = /setProperty\(\s*["'`][^"'`]*["'`]\s*,\s*$/.test(before);
    const whole = text.trim().toLowerCase();
    if (((attr && COLOUR_ATTR.test(attr)) || (key && (COLOUR_KEY.test(key) || COLOUR_PROP.test(key))) || prop) && named(whole)) add("named colour");
    if (key === "fontFamily" && fontFamilies("font-family", text).length) add("font literal");
    const typed = key && TYPE_KEYS[key];
    if (typed && typeLiteral(typed, text)) add("type literal");
    if (FALLBACK.test(text)) add("var() fallback");
    if (OLD_REF.test(text)) add("old short name");
    for (const m of text.matchAll(VAR_REF)) if (!known.has(m[1])) add(`unknown --${m[1]}`);
  }
  // A number outside quotes: `lineHeight: 1.4` in a style object (not in a comment or a type).
  for (const m of src.matchAll(/^(?!\s*(?:\/\/|\*)).*?["']?\b(fontSize|font-size|lineHeight|line-height)["']?\s*:\s*(\d*\.?\d+)(?=\s*[,}])/gm)) {
    const line = src.slice(0, m.index + m[0].length).split("\n").length;
    if (typeLiteral(TYPE_KEYS[m[1]], m[2]) && !allowed(file, lines[line - 1])) found.push({ file, line, what: "type literal", text: `${m[1]}:${m[2]}` });
  }
  return found;
}

/** Px heights, paddings and gaps a screen's stylesheet gives a shared control itself (its place and width are the screen's). */
export function controlMetrics(css: string): string[] {
  return [...strip(css).matchAll(/([^{}]+)\{([^{}]*)\}/g)].flatMap(([, sel, body]) => {
    const own = sel.split(",").filter((s) => /\.ui-(?:btn|mark|tag|key)(?![\w-])[^\s>+~]*$/.test(s.trim()));
    return own.length ? [...body.matchAll(/(?:^|;)\s*(height|min-height|padding|gap)\s*:\s*([^;]*)/g)].filter(([, , v]) => /[1-9]\d*(?:\.\d+)?px/.test(v)).map(([, p, v]) => `${own.join(",").trim()} ${p}:${v}`) : [];
  });
}

/** Custom properties a stylesheet or a screen defines for its own use (component variables). */
function localNames(css: string[], ts: string[]): Set<string> {
  const names = new Set<string>();
  for (const c of css) for (const v of values(c)) if (v.prop.startsWith("--")) names.add(v.prop.slice(2));
  for (const t of ts) for (const m of t.matchAll(/["'`]--([\w-]+)["'`]/g)) names.add(m[1]);
  return names;
}

/** Every file under src/ (read from disk: vitest hands CSS imports over empty). */
const SRC = fileURLToPath(new URL("../", import.meta.url));
const walk = (dir: string): string[] => readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? walk(join(dir, e.name)) : [join(dir, e.name)]));
const read = (re: RegExp) => Object.fromEntries(walk(SRC).filter((f) => re.test(f)).map((f) => [relative(SRC, f).split(sep).join("/"), readFileSync(f, "utf8")]));
const css = read(/\.css$/);
/**
 * Left out: the theme families and the fixture (they hold the values), tests,
 * type declarations, the lexicon (words only) and the browser stand-in's fake
 * server data (`tauri.ts`: user data, not UI).
 */
const SKIP = /^theme\/(?:themes|fixtures)\/|\.test\.|\.d\.ts$|^tauri\.ts$|^lexicon\//;
const ts = Object.fromEntries(Object.entries(read(/\.tsx?$/)).filter(([f]) => !SKIP.test(f)));
const known = new Set<string>([...TOKEN_NAMES, ...localNames(Object.values(css), Object.values(ts))]);
const show = (f: Finding[]) => f.map((x) => `${x.file}:${x.line} ${x.what}: ${x.text.slice(0, 120)}`);

describe("the UI reads its look from the theme", () => {
  it("stylesheets: no colour or font literal, no var() fallback, no unknown or old custom property", () => {
    expect(Object.keys(css).length).toBeGreaterThan(1);
    expect(show(Object.entries(css).flatMap(([f, c]) => checkCss(f, c, known)))).toEqual([]);
  });

  it("screens, TS tables and the theme engine: no colour or font literal, no var() fallback, no unknown or old custom property", () => {
    expect(Object.keys(ts).length).toBeGreaterThan(50);
    expect(Object.keys(ts)).toEqual(expect.arrayContaining(["theme/engine.ts", "theme/contract.ts", "theme/validate.ts"]));
    expect(show(Object.entries(ts).flatMap(([f, s]) => checkTs(f, s, known)))).toEqual([]);
  });

  it("no !important beyond the three that predate theming (selected-row ink, reduced-motion quota bar)", () => {
    // Effect gates and theme rules win by selector, never by !important (docs/theming.md).
    const lines = Object.entries(css).flatMap(([f, c]) => c.split("\n").filter((l) => l.includes("!important")).map((l) => `${f}: ${l.trim()}`));
    expect(lines).toEqual([
      expect.stringMatching(/^styles\/\w+\.css: \.row\.sel \.nm,.*\{color:var\(--text-on-selected\)!important\}$/),
      expect.stringMatching(/^styles\/\w+\.css: \.row\.sel \.git\{color:var\(--text-on-selected\)!important;/),
      expect.stringMatching(/^ui\/ui\.css: \.ui-q-glow,\.ui-q-bar i\.on,\.ui-q-scan\{animation:none!important\}$/),
    ]);
  });

  it("no rule or screen defines one of the old short names again", () => {
    expect([...known].filter((n) => OLD.includes(n))).toEqual([]);
  });

  it("control metrics of Button and Tag / Badge come from the theme (no px height, padding, gap or width in their rules)", () => {
    const rules = [...strip(css["ui/ui.css"]).matchAll(/(\.ui-(?:btn|mark)[^{]*)\{([^}]*)\}/g)];
    expect(rules.length).toBeGreaterThan(4);
    const bad = rules.flatMap(([, sel, body]) => [...body.matchAll(/(?:^|;)\s*(height|min-height|width|padding|gap)\s*:\s*([^;]*)/g)]
      .filter(([, , v]) => /\d+(?:\.\d+)?px/.test(v)).map(([, p, v]) => `${sel.trim()} ${p}:${v}`));
    expect(bad).toEqual([]);
  });

  it("no screen gives a shared control its own height, padding or gap", () => {
    expect(Object.entries(css).filter(([f]) => f !== "ui/ui.css").flatMap(([f, c]) => controlMetrics(c).map((x) => `${f}: ${x}`))).toEqual([]);
  });

  const cache = new Map<string, ReturnType<typeof values>>();
  const cssValues = (f: string) => { if (!cache.has(f)) cache.set(f, values(css[f])); return cache.get(f)!; };
  const lineCache = new Map<string, string[]>();
  const cssLines = (f: string) => { if (!lineCache.has(f)) lineCache.set(f, css[f].split("\n")); return lineCache.get(f)!; };
  it("every type exception still matches something", () => {
    for (const [file, line, decl, why] of TYPE_ALLOWED) {
      // Each file split once: splitting it again per value took seconds on CI.
      const hits = Object.keys(css).filter((f) => file.test(f)).flatMap((f) => cssValues(f).filter((v) => line.test(cssLines(f)[v.line - 1] ?? "") && decl.test(`${v.prop}:${v.value}`.trim())).map(() => f));
      expect(hits.length, why).toBeGreaterThan(0);
    }
  });

  it("every exception still matches something (no stale allowlist entry)", () => {
    const all = { ...css, ...ts };
    for (const [file, line, why] of ALLOWED) {
      const hits = Object.entries(all).filter(([f]) => file.test(f)).flatMap(([, s]) => s.split("\n").filter((l) => line.test(l)));
      expect(hits.length, why).toBeGreaterThan(0);
    }
  });
});

describe("the checks themselves", () => {
  const k = new Set(["text-default", "local-x", "font-mono"]);
  const kinds = (f: Finding[]) => f.map((x) => x.what);

  it("catch a planted literal, named colour, font, fallback, unknown and old variable in CSS", () => {
    expect(kinds(checkCss("t.css", ".a{color:#123456}", k))).toEqual(["colour literal"]);
    expect(kinds(checkCss("t.css", ".a{background:linear-gradient(rgba(0,0,0,.5),transparent)}", k))).toEqual(["colour literal"]);
    expect(kinds(checkCss("t.css", ".a{border:1px solid red}", k))).toEqual(["named colour"]);
    expect(kinds(checkCss("t.css", ".a{background:color-mix(in srgb,var(--text-default) 50%,white)}", k))).toEqual(["named colour"]);
    expect(kinds(checkCss("t.css", ".a{color:oklch(70% .1 200)}", k))).toEqual(["colour literal"]);
    expect(kinds(checkCss("t.css", ".a{color:var(--text-default,#fff)}", k))).toEqual(["colour literal", "var() fallback"]);
    expect(kinds(checkCss("t.css", ".a{color:var(--text-defualt)}", k))).toEqual(["unknown --text-defualt"]);
    expect(kinds(checkCss("t.css", ".a{color:var(--cy)}", new Set([...k, "cy"])))).toEqual(["old short name"]);
    expect(kinds(checkCss("t.css", ":root{--yel:var(--text-default)}", k))).toEqual(["old short name"]);
    expect(kinds(checkCss("t.css", ".a{font:600 11px Consolas,monospace}", k))).toEqual(["font literal", "type literal"]);
    expect(kinds(checkCss("t.css", '.a{font-family:"Oxanium",sans-serif}', k))).toEqual(["font literal"]);
  });

  it("catch a planted type size, leading and size inside a font shorthand (CSS and TS)", () => {
    expect(kinds(checkCss("t.css", ".a{font-size:13px}", k))).toEqual(["type literal"]);
    expect(kinds(checkCss("t.css", ".a{font-size:1.1em}", k))).toEqual(["type literal"]);
    expect(kinds(checkCss("t.css", ".a{line-height:1.45}", k))).toEqual(["type literal"]);
    expect(kinds(checkCss("t.css", ".a{font:12px var(--font-mono)}", k))).toEqual(["type literal"]);
    expect(kinds(checkCss("t.css", ".a{font:var(--weight-x) 12px/1.4 var(--font-mono)}", new Set([...k, "weight-x"])))).toEqual(["type literal"]);
    expect(kinds(checkCss("t.css", ".a{font:var(--size-x)/1.4 var(--font-mono)}", new Set([...k, "size-x"])))).toEqual(["type literal"]);
    expect(kinds(checkTs("t.tsx", '<div style="font:11px var(--font-mono)" />', k))).toEqual(["type literal"]);
    expect(kinds(checkTs("t.tsx", '<div style="font-size:11px" />', k))).toEqual(["type literal"]);
  });

  it("catch a planted type size or leading in a style object", () => {
    const one = (src: string) => kinds(checkTs("t.tsx", src, k));
    expect(one('<i style={{ "font-size": "11px" }} />')).toEqual(["type literal"]);
    expect(one('const s = { fontSize: "11px" };')).toEqual(["type literal"]);
    expect(one('const s = { font: "600 11px var(--font-mono)" };')).toEqual(["type literal"]);
    expect(one("<i style={{ lineHeight: 1.4 }} />")).toEqual(["type literal"]);
    expect(one('<i style={{ "line-height": "1.4" }} />')).toEqual(["type literal"]);
    expect(one('const s = { "font-size": "var(--font-mono)", lineHeight: 1, "line-height": "normal", width: "11px" };')).toEqual([]);
  });

  it("catch a planted control metric outside ui.css, not its place", () => {
    expect(controlMetrics(".x .ui-btn{height:24px;margin:4px}")).toEqual([".x .ui-btn height:24px"]);
    expect(controlMetrics(".x .ui-tag.on:hover,.y{padding:0 6px}")).toEqual([".x .ui-tag.on:hover padding:0 6px"]);
    expect(controlMetrics(".x .ui-btn{margin-left:10px;width:80px;padding:0}.x:has(.ui-btn) .row{height:30px}.ui-btn-row{gap:6px}")).toEqual([]);
  });

  it("let type roles, resets and inheritance through", () => {
    const kk = new Set([...k, "size-x", "leading-x", "weight-x"]);
    expect(checkCss("t.css", ".a{font-size:var(--size-x);line-height:var(--leading-x);font:var(--weight-x) var(--size-x)/var(--leading-x) var(--font-mono)}", kk)).toEqual([]);
    expect(checkCss("t.css", ".a{font:inherit;line-height:1;line-height:normal;font:var(--size-x)/1 var(--font-mono)}", kk)).toEqual([]);
    expect(checkTs("t.tsx", '<div style="font:var(--size-x) var(--font-mono)" />', kk)).toEqual([]);
  });

  it("let tokens, local variables, keywords and pictures through in CSS", () => {
    expect(checkCss("t.css", ".a{color:var(--text-default);--local-x:2px;background:transparent url(\"a#fff.png\");white-space:nowrap;cursor:pointer;font:var(--text-default) var(--text-default)}", k)).toEqual([]);
    expect(checkCss("t.css", "/* #ff0000 red */ .a{border-color:currentColor}@keyframes x{50%{opacity:.5}}", k)).toEqual([]);
    expect(checkCss("t.css", ".a{font:var(--weight-x) var(--size-x)/var(--leading-x) var(--font-mono);font-family:inherit;grid-template-areas:\"red\"}", new Set([...k, "weight-x", "size-x", "leading-x"]))).toEqual([]);
  });

  it("catch every planted colour in TS/TSX, wherever it stands", () => {
    const one = (src: string) => kinds(checkTs("t.tsx", src, k));
    expect(one('const c = "#FF0033";')).toEqual(["colour literal"]);
    expect(one('<i style="color:#fff" />')).toEqual(["colour literal"]);
    expect(one('el.animate([{ textShadow: "0 0 8px rgba(1,2,3,.5)" }])')).toEqual(["colour literal"]);
    expect(one('<i style="color:red" />')).toEqual(["named colour"]);
    expect(one('<i style="color:red;padding:2px" />')).toEqual(["named colour"]);
    expect(one('<i style={{color:"white"}} />')).toEqual(["named colour"]);
    expect(one('<i style={{ backgroundColor: "black" }} />')).toEqual(["named colour"]);
    expect(one('<path fill="black" />')).toEqual(["named colour"]);
    expect(one('<Badge color="red">x</Badge>')).toEqual(["named colour"]);
    expect(one('const b = "1px solid #f03";')).toEqual(["colour literal"]);
    expect(one('const s = "0 0 8px #f03";')).toEqual(["colour literal"]);
    expect(one('el.style.setProperty("--gc","red");')).toEqual(["named colour"]);
    expect(one("const c = `hsl(${h} 50% 50%)`;")).toEqual(["colour literal"]);
    expect(one('const c = "oklch(70% 0.1 200)";')).toEqual(["colour literal"]);
    expect(one('const c = "color-mix(in srgb,#f00 40%,transparent)";')).toEqual(["colour literal"]);
    expect(one('const c = "color-mix(in srgb,var(--text-default) 40%,white)";')).toEqual(["named colour"]);
    expect(one("const c = `${a} #f03`;")).toEqual(["colour literal"]);
    expect(one("const c = `0 0 ${n}px ${\"#f03\"}`;")).toEqual(["colour literal"]);
    expect(one('const tint = "\\x1b[38;2;255;246;168m";')).toEqual(["colour literal"]);
    expect(one('const tint = `\\x1b[1;48;2;0;0;0m${s}`;')).toEqual(["colour literal"]);
    expect(one("const tint = `\\x1b[38;2;${rgb.join(\";\")}m`;")).toEqual([]);
  });

  it("catch a planted font, fallback, unknown and old variable in TS", () => {
    const one = (src: string) => kinds(checkTs("t.tsx", src, k));
    expect(one('<div style="font:11px Consolas,monospace" />')).toEqual(["font literal", "type literal"]);
    expect(one('const o = { fontFamily: "Arial, sans-serif" };')).toEqual(["font literal"]);
    expect(one('const c = "var(--text-default, red)";')).toEqual(["var() fallback"]);
    expect(one('const c = "var(--nope)";')).toEqual(["unknown --nope"]);
    expect(kinds(checkTs("t.tsx", 'const c = "var(--red)";', new Set([...k, "red"])))).toEqual(["old short name"]);
  });

  it("let tokens, issue numbers, class names and plain words through in TS", () => {
    const src = [
      'const a = "var(--text-default)"; const b = "PR #12 by red team"; const c = "color:transparent";',
      '<span class="car red" title="white noise" />',
      'const d = { color: "var(--text-default)", fontFamily: "var(--font-mono)" };',
      'el.style.setProperty("--gc", "var(--text-default)");',
      "const re = /#[0-9a-f]{6}|'/; const e = `issue #1234 ${x}`;",
      '// a comment with "#ff0000" and red',
      '<div style="font:var(--font-mono) var(--font-mono);letter-spacing:1px" />',
    ].join("\n");
    expect(checkTs("t.tsx", src, k)).toEqual([]);
  });
});
