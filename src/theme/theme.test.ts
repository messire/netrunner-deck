import { describe, expect, it } from "vitest";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { EFFECTS, TOKEN_KINDS, TOKEN_NAMES, TREE_PLATE_VARS, type ThemeFamily, type ThemeVariant, type TokenKind, type TokenName } from "./contract";
import { ThemeRegistry } from "./registry";
import { validateVariant } from "./validate";
import { createSignal } from "solid-js";
import { cssFor, createThemeEngine, effectivePolicy, resolveToken } from "./engine";
import type { Appearance } from "../appearance";
import { netrunner } from "./themes/netrunner";
import { plain } from "./fixtures/plain";
import { zen } from "./themes/zen";
import { classic } from "./themes/classic";
import { DEFAULT_APPEARANCE, parseAppearance, serializeAppearance } from "../appearance";

const clone = (v: ThemeVariant): ThemeVariant => JSON.parse(JSON.stringify(v));

/* ---- colour helpers (tests only) ---- */
type RGBA = [number, number, number, number];
/** `#rgb[a]`, `#rrggbb[aa]`, `rgb()`/`rgba()` in comma or space form; null for anything else. */
function parseColour(s: string): RGBA | null {
  const t = s.trim();
  const h = /^#([0-9a-f]{3,8})$/i.exec(t)?.[1];
  if (h && [3, 4, 6, 8].includes(h.length)) {
    const d = h.length <= 4 ? [...h].map((c) => c + c) : h.match(/../g)!;
    const [r, g, b, a = "ff"] = d;
    return [parseInt(r, 16), parseInt(g, 16), parseInt(b, 16), parseInt(a, 16) / 255];
  }
  const m = /^rgba?\(([^)]*)\)$/i.exec(t);
  if (!m) return null;
  const parts = m[1].split(/[\s,/]+/).filter(Boolean).map(Number);
  if (parts.length < 3 || parts.some(Number.isNaN)) return null;
  return [parts[0], parts[1], parts[2], parts[3] ?? 1];
}
/** Every colour written in a value (hex and rgb[a]). */
const coloursIn = (v: string): RGBA[] => (v.match(/#[0-9a-fA-F]{3,8}\b|rgba?\([^)]*\)/g) ?? []).map(parseColour).filter((c): c is RGBA => !!c);
const near = (a: RGBA, b: RGBA) => a.slice(0, 3).every((x, i) => Math.abs(x - b[i]) <= 2) && Math.abs(a[3] - b[3]) <= 0.02;
const PAINTS = new Set<TokenKind>(["color", "paint", "shadow", "image"]);
const GENERIC = new Set(["serif", "sans-serif", "monospace", "cursive", "fantasy", "system-ui", "ui-serif", "ui-sans-serif", "ui-monospace", "ui-rounded", "emoji", "math"]);
const families = (v: string) => v.split(",").map((f) => f.trim().replace(/^["']|["']$/g, "").toLowerCase()).filter((f) => f && !GENERIC.has(f));
/** `top` laid over the opaque `under`. */
const over = (top: RGBA, under: RGBA): RGBA => [0, 1, 2].map((i) => top[i] * top[3] + under[i] * (1 - top[3])).concat(1) as RGBA;
/** color-mix(in srgb, a p, b) of two opaque colours. */
const mix = (a: RGBA, b: RGBA, p: number): RGBA => [0, 1, 2].map((i) => a[i] * p + b[i] * (1 - p)).concat(1) as RGBA;
const luminance = (c: RGBA) => {
  const [r, g, b] = c.slice(0, 3).map((x) => { const s = x / 255; return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4; });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const contrast = (a: RGBA, b: RGBA) => { const [x, y] = [luminance(a), luminance(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
const reg = () => new ThemeRegistry([netrunner, plain]);

describe("theme contract", () => {
  it("Netrunner Dark and both fixture modes are complete", () => {
    expect(validateVariant(netrunner.variants.dark)).toEqual([]);
    expect(validateVariant(plain.variants.dark)).toEqual([]);
    expect(validateVariant(plain.variants.light)).toEqual([]);
    expect(validateVariant(zen.variants.dark)).toEqual([]);
    expect(validateVariant(zen.variants.light)).toEqual([]);
    expect(validateVariant(classic.variants.dark)).toEqual([]);
    expect(validateVariant(classic.variants.light)).toEqual([]);
  });

  it("a missing token, a stray token, a missing palette entry and a cycle are reported", () => {
    const v = clone(plain.variants.dark!);
    delete (v.tokens as Record<string, string>)["font-mono"];
    (v.tokens as Record<string, string>)["made-up"] = "red";
    v.tokens["accent-primary"] = "var(--p-nope)";
    v.tokens.danger = "var(--accent-brand)";
    v.tokens["accent-brand"] = "var(--danger)";
    const p = validateVariant(v);
    expect(p).toContain("token --font-mono missing");
    expect(p).toContain("token --made-up is not in the contract");
    expect(p).toContain("token --accent-primary reads missing --p-nope");
    expect(p.some((x) => x.startsWith("cycle:"))).toBe(true);
  });

  it("terminal colours must resolve to opaque #rgb / #rrggbb, and the registry refuses a variant that has another", () => {
    for (const bad of ["rgba(0, 0, 0, 0.5)", "#00000080", "red", "transparent", "var(--accent-primary)"]) {
      const v = clone(plain.variants.dark!);
      v.tokens["term-red"] = bad;
      v.tokens["accent-primary"] = "rgb(1, 2, 3)";
      expect(validateVariant(v).some((x) => x.startsWith("token --term-red is a terminal colour"))).toBe(true);
    }
    for (const good of ["#abc", "#A0B1C2", "var(--p-t-red)"]) {
      const v = clone(plain.variants.dark!);
      v.tokens["term-red"] = good;
      expect(validateVariant(v)).toEqual([]);
    }
    const v = clone(plain.variants.dark!);
    v.palette["t-agent"] = "hsl(120 50% 50%)";
    expect(validateVariant(v)).toContain("token --term-dialogue-agent is a terminal colour and must be opaque #rgb or #rrggbb: hsl(120 50% 50%)");
    const fam: ThemeFamily = { ...plain, variants: { dark: v, light: plain.variants.light } };
    const r = new ThemeRegistry([netrunner, fam]);
    expect(r.modes("plain-fixture")).toEqual(["light"]);
    expect(r.resolve({ theme: "plain-fixture", mode: "dark" }, true).variant).not.toBe(v);
  });

  it("a missing effect switch and a palette value that is not raw are reported", () => {
    const v = clone(plain.variants.dark!);
    delete (v.motion as Partial<Record<string, boolean>>).glitch;
    v.palette.x = "var(--p-grey-950)";
    expect(validateVariant(v)).toEqual(expect.arrayContaining(["motion.glitch missing", "palette --p-x must be a raw value"]));
  });

  /**
   * Colours and fonts of `v` that are also Netrunner Dark's. Colours are compared
   * as RGBA within ±2 per channel (and ±.02 alpha), whatever their notation, in
   * every token that paints (colour, paint, shadow, image); fonts by family name
   * (generic families aside). Lengths, numbers and keywords may coincide (a 1px
   * hairline is nobody's).
   */
  const leaks = (v: ThemeVariant) => {
    const nr = netrunner.variants.dark!;
    const nrColours = [...Object.values(nr.palette), ...TOKEN_NAMES.map((n) => resolveToken(nr, n))].flatMap(coloursIn);
    const nrFonts = new Set(TOKEN_NAMES.filter((n) => TOKEN_KINDS[n] === "font").flatMap((n) => families(resolveToken(nr, n))));
    return TOKEN_NAMES.filter((n) => {
      const value = resolveToken(v, n);
      if (TOKEN_KINDS[n] === "font") return families(value).some((f) => nrFonts.has(f));
      if (!PAINTS.has(TOKEN_KINDS[n])) return false;
      return coloursIn(value).some((c) => nrColours.some((d) => near(c, d)));
    });
  };

  it("the fixture does not lean on Netrunner's colours or fonts", () => {
    expect(leaks(plain.variants.dark!)).toEqual([]);
    expect(leaks(plain.variants.light!)).toEqual([]);
  });

  it("the leak check catches a copied Netrunner colour in any notation, near misses and fonts", () => {
    const v = clone(plain.variants.dark!);
    v.tokens["accent-primary"] = "#67E0E3";
    v.tokens.danger = "rgb(255 43 74)";
    v.tokens["line-frame"] = "rgba(254,44,75,.46)";
    v.tokens["shadow-menu"] = "0 8px 24px rgba(0,0,0,.6)";
    v.tokens["font-mono"] = '"JetBrains Mono Variable",monospace';
    // term-font reads font-mono, so the copied font shows up there too; the key button reads them.
    expect(leaks(v)).toEqual(["line-frame", "accent-primary", "danger", "font-mono", "shadow-menu", "term-font", "dialog-tone", "dialog-edge", "key-line", "key-fill-hover", "key-fill-pressed", "key-cap-fill"]);
  });

  /**
   * Roles Netrunner paints alike (same resolved value) but that mean different
   * things. The fixture gives each its own colour, so a screen that reads the
   * wrong one of a set shows the wrong colour there.
   */
  const SAME_IN_NETRUNNER: TokenName[][] = [
    ["danger", "accent-brand", "run-fill-selected"],
    ["accent-primary", "row-edge", "focus-field", "status-daemon-running"],
    ["selected-marker", "focus-ring", "accent-highlight", "attention"],
    ["warning", "status-run-blocked", "focus-field-attention"],
    ["success", "status-run-working", "status-run-working-soft"],
    ["accent-brand", "status-daemon-failed"],
    ["text-heading", "text-highlight", "entity-repo"],
    ["text-heading", "text-figure"],
    ["text-accent", "entity-session"],
    ["surface-panel", "text-on-selected"],
    ["invalid", "danger", "text-danger"],
    ["status-sync-there", "status-sync-summary"],
  ];
  /** The four signal roles a reviewer looks at first: apart in the fixture (Netrunner pairs them up). */
  const SIGNALS: TokenName[] = ["accent-primary", "danger", "run-fill-selected", "accent-brand"];
  /** Roles that differ in Netrunner too, and must stay apart in any theme. */
  const DIFFERENT: TokenName[][] = [
    ["accent-primary", "danger"],
    ["row-fill-selected", "run-fill-selected", "line-selected"],
    ["accent-primary", "selected-marker"],
    ["warning", "focus-ring"],
    ["danger", "status-run-working"],
    ["text-default", "text-muted"],
  ];
  /** Sets of `v` whose members do not all have their own value. */
  const together = (v: ThemeVariant, sets: TokenName[][]) =>
    sets.filter((set) => new Set(set.map((n) => resolveToken(v, n).toLowerCase())).size !== set.length).map((set) => set.join(" "));

  it("roles Netrunner paints alike are apart in the fixture, in both modes", () => {
    const nr = netrunner.variants.dark!;
    for (const set of SAME_IN_NETRUNNER) expect(new Set(set.map((n) => resolveToken(nr, n))).size, set.join(" ")).toBe(1);
    for (const set of DIFFERENT) expect(new Set(set.map((n) => resolveToken(nr, n))).size, set.join(" ")).toBe(set.length);
    for (const mode of ["dark", "light"] as const) expect(together(plain.variants[mode]!, [...SAME_IN_NETRUNNER, ...DIFFERENT, SIGNALS])).toEqual([]);
  });

  it("the role check catches a fixture that paints accent and danger alike", () => {
    const v = clone(plain.variants.dark!);
    v.tokens.danger = v.tokens["accent-primary"];
    expect(together(v, [...DIFFERENT, SIGNALS])).toEqual(["accent-primary danger", "accent-primary danger run-fill-selected accent-brand"]);
  });

  it("refuses var() fallbacks, values that break out of the declaration, and wrong kinds", () => {
    const v = clone(plain.variants.dark!);
    v.tokens["accent-primary"] = "var(--p-accent, #67E0E3)";
    v.tokens.danger = "red;}body{display:none";
    v.tokens["surface-app"] = "12px";
    v.palette["Bad Key"] = "#000";
    const p = validateVariant(v);
    expect(p).toEqual(expect.arrayContaining([
      "token --accent-primary uses var() with a fallback",
      "token --danger is not a safe CSS value",
      "token --surface-app is not a color: 12px",
      "palette key Bad Key is not an id",
    ]));
  });
});

/**
 * Contrast (WCAG 2): every fill that carries text has its own ink; text roles
 * stand on the app and panel grounds; field and control contours stand on their
 * fill. Translucent colours are laid over `surface-app`; a gradient counts by
 * its weakest stop. Every variant passes, Netrunner Dark
 * too since #233.
 */
describe("contrast", () => {
  /** Fill → the ink that is written on it. */
  const FILL_INK: [TokenName, TokenName][] = [
    ["run-fill-selected", "text-on-selected"],
    ["run-fill-selected", "text-on-selected-muted"],
    ["row-fill-selected", "row-ink-selected"],
    ["choice-fill", "choice-ink"],
    ["accent-brand", "text-on-brand"],
    ["accent-highlight", "text-on-highlight"],
    ["danger", "text-on-danger"],
    ["attention", "text-on-attention"],
    ["accent-primary", "text-on-solid"],
    ["success", "text-on-solid"],
    ["danger", "text-on-solid"],
  ];
  const TEXT: TokenName[] = ["text-default", "text-muted", "text-dim", "text-label", "text-accent", "text-heading", "text-figure", "text-highlight",
    "text-danger", "text-warning", "text-success", "text-link"];
  /** Every domain colour and tone the stylesheets or the sync table write words in (a mark reads its own). */
  const WRITTEN = /(?<![\w-])(?:color:|["`])\s*var\(--((?:entity|status)-[\w-]+|warning|success|danger|info|attention)\)/g;
  const sheets = readdirSync("src", { recursive: true, encoding: "utf8" }).filter((f) => f.endsWith(".css") || f === "harness-sync.ts");
  const INKS = [...new Set(sheets.flatMap((f) => [...readFileSync(join("src", f), "utf8").matchAll(WRITTEN)].map((m) => m[1] as TokenName)))];
  const GROUNDS: TokenName[] = ["surface-app", "surface-panel", "surface-terminal"];
  /** Contours at least 3:1 against their fill (WCAG 1.4.11). */
  const CONTOURS: [TokenName, TokenName][] = [["line-field", "surface-field"], ["line-quiet", "surface-control"]];

  const pairs = (v: ThemeVariant) => {
    const ground = parseColour(resolveToken(v, "surface-app"))!;
    const solid = (n: TokenName) => coloursIn(resolveToken(v, n)).map((c) => over(c, ground));
    const ratioOf = (fill: TokenName, ink: TokenName) => Math.min(...solid(fill).flatMap((f) => solid(ink).map((i) => contrast(over(i, f), f))));
    const out: { pair: string; ratio: number; min: number }[] = [];
    for (const [f, i] of FILL_INK) out.push({ pair: `${f} → ${i}`, ratio: ratioOf(f, i), min: 4.5 });
    for (const g of GROUNDS) for (const t of TEXT) out.push({ pair: `${g} → ${t}`, ratio: ratioOf(g, t), min: 4.5 });
    for (const g of GROUNDS) for (const t of INKS) out.push({ pair: `${g} → ${t}`, ratio: ratioOf(g, t), min: 4.5 });
    for (const [l, f] of CONTOURS) out.push({ pair: `${f} → ${l}`, ratio: ratioOf(f, l), min: 3 });
    // The quiet button's text: text-muted mixed 80/20 toward interactive-hover-mix (ui.css), on surface-control.
    const quiet = mix(solid("text-muted")[0], solid("interactive-hover-mix")[0], 0.8);
    out.push({ pair: "surface-control → quiet button text", ratio: contrast(quiet, solid("surface-control")[0]), min: 4.5 });
    return out;
  };
  const low = (v: ThemeVariant) => pairs(v).filter((p) => p.ratio < p.min).map((p) => `${p.pair} ${p.ratio.toFixed(2)}`);

  it("the fixture's inks, text and contours pass in both modes", () => {
    expect(low(plain.variants.dark!)).toEqual([]);
    expect(low(plain.variants.light!)).toEqual([]);
  });

  it("Zen's inks, text and contours pass in both modes", () => {
    expect(low(zen.variants.dark!)).toEqual([]);
    expect(low(zen.variants.light!)).toEqual([]);
  });

  it("the marks of a run that failed or is not known stand out on their plate in all five variants (#111)", () => {
    const five = [netrunner.variants.dark!, zen.variants.dark!, zen.variants.light!, classic.variants.dark!, classic.variants.light!];
    for (const v of five) {
      const ground = parseColour(resolveToken(v, "surface-app"))!;
      const plate = over(coloursIn(resolveToken(v, "surface-plate-quiet"))[0], ground);
      for (const ink of ["danger", "text-muted"] as TokenName[]) expect(contrast(over(coloursIn(resolveToken(v, ink))[0], plate), plate), ink).toBeGreaterThanOrEqual(3);
    }
  });

  /** ZEN-FIX-02 #32: labels on Zen's coloured marks and tinted controls, as ui.css and styles.css lay them. */
  it("Zen's labels on tinted controls, marks and idle labels pass in both modes", () => {
    const zenLow = (v: ThemeVariant) => {
      const ground = parseColour(resolveToken(v, "surface-app"))!;
      const solid = (n: TokenName) => over(coloursIn(resolveToken(v, n))[0], ground);
      const out: string[] = [];
      const check = (name: string, ink: ReturnType<typeof solid>, fill: ReturnType<typeof solid>) => {
        const r = contrast(ink, fill);
        if (r < 4.5) out.push(`${name} ${r.toFixed(2)}`);
      };
      // Button: fill = hue mixed 14 % (hover), 22 % (pressed), 32 % (active) into surface-control.
      for (const [hue, ink] of [["accent-primary", "text-accent-on-tint"], ["danger", "text-danger-on-tint"], ["success", "text-success-on-tint"]] as [TokenName, TokenName][])
        for (const p of [0.14, 0.22, 0.32]) check(`${hue} ${p * 100}% → ${ink}`, solid(ink), mix(solid(hue), solid("surface-control"), p));
      // Tag: fill = its text colour mixed 20 % (hover) / 30 % (active) into tag-fill; at rest the text on tag-fill.
      for (const [text, ink] of [["text-accent", "text-accent-on-tint"], ["text-warning", "text-warning-on-tint"], ["text-success", "text-success-on-tint"]] as [TokenName, TokenName][]) {
        check(`tag-fill → ${text}`, solid(text), solid("tag-fill"));
        for (const p of [0.2, 0.3]) check(`${text} ${p * 100}% on tag-fill → ${ink}`, solid(ink), mix(solid(text), solid("tag-fill"), p));
      }
      for (const g of ["surface-app", "surface-panel"] as TokenName[])
        for (const t of ["status-run-idle-label", "text-inactive-card", "text-placeholder"] as TokenName[])
          check(`${g} → ${t}`, solid(t), solid(g));
      return out;
    };
    expect(zenLow(zen.variants.dark!)).toEqual([]);
    expect(zenLow(zen.variants.light!)).toEqual([]);
    // Classic (#40): the same labels, plus the selected session, the active tab and the KeyButton.
    for (const v of [classic.variants.dark!, classic.variants.light!]) {
      expect(low(v)).toEqual([]);
      expect(zenLow(v)).toEqual([]);
    }
  });

  it("Classic: selected rows, tabs, keys and status inks are readable in both modes (#40)", () => {
    for (const mode of ["dark", "light"] as const) {
      const v = classic.variants[mode]!;
      const ground = parseColour(resolveToken(v, "surface-app"))!;
      const solid = (n: TokenName) => over(coloursIn(resolveToken(v, n))[0], ground);
      const out: string[] = [];
      const check = (ink: TokenName, fill: TokenName, min = 4.5) => {
        const r = contrast(solid(ink), solid(fill));
        if (r < min) out.push(`${mode} ${fill} → ${ink} ${r.toFixed(2)}`);
      };
      check("text-on-selected", "run-fill-selected");
      check("text-on-selected-muted", "run-fill-selected");
      check("row-ink-selected", "row-fill-selected");
      check("tab-current-ink", "tab-current-fill");
      check("text-default", "tab-fill");
      check("text-default", "tab-fill-hover");
      check("key-label", "key-fill");
      check("key-cap-ink", "key-cap-fill");
      check("panel-title-ink", "panel-head-fill");
      check("text-default", "chat-agent-fill");
      for (const t of ["text-default", "chat-report-edge", "chat-report-task"] as const) check(t, "chat-report-fill");
      check("text-default", "chat-user-fill");
      check("line-field", "surface-field", 3);
      // Non-text marks against the panels they sit on (WCAG 1.4.11).
      for (const st of ["status-run-working", "status-run-blocked-emphasis", "status-run-recent", "status-run-shell", "status-run-idle-soft", "danger", "success", "warning", "focus-ring"] as TokenName[])
        for (const g of ["surface-app", "surface-panel"] as TokenName[]) check(st, g, 3);
      expect(out).toEqual([]);
    }
  });

  it("Zen, Path of the Ronin: the title on its stroke, the selected run, SEND and its key cap are readable in both modes (#54, #55)", () => {
    for (const mode of ["dark", "light"] as const) {
      const v = zen.variants[mode]!;
      const ground = parseColour(resolveToken(v, "surface-app"))!;
      const solid = (n: TokenName) => over(coloursIn(resolveToken(v, n))[0], ground);
      const out: string[] = [];
      const check = (ink: TokenName, fill: TokenName) => {
        const r = contrast(solid(ink), solid(fill));
        if (r < 4.5) out.push(`${mode}: ${fill} → ${ink} ${r.toFixed(2)}`);
      };
      check("panel-title-ink", "panel-title-fill");
      check("text-on-selected", "run-fill-selected");
      check("key-label", "key-fill");
      check("key-label", "key-fill-hover");
      check("key-label", "key-fill-pressed");
      check("key-cap-ink", "key-cap-fill");
      expect(out).toEqual([]);
      // At rest, under the pointer and pressed are told apart by eye (#38).
      const steps = (["key-fill", "key-fill-hover", "key-fill-pressed"] as TokenName[]).map(solid);
      for (const i of [1, 2]) expect(contrast(steps[i - 1], steps[i]), `${mode} step ${i}`).toBeGreaterThan(1.25);
    }
  });

  it("Path of the Ronin is Zen's alone: the other families keep no stroke, seal, ring or field frame (#54-#56)", () => {
    const off: [TokenName, string][] = [["panel-title-mask", "none"], ["panel-title-tail-mask", "none"], ["panel-seal-runs", "none"], ["panel-seal-identities", "none"], ["panel-seal-map", "none"],
      ["panel-seal-size", "0px"], ["quota-enso", "none"], ["quota-enso-size", "0px"], ["composer-field", "none"]];
    for (const v of [netrunner.variants.dark!, classic.variants.dark!, classic.variants.light!])
      for (const [n, want] of off) expect(v.tokens[n], n).toBe(want);
    for (const v of [zen.variants.dark!, zen.variants.light!]) {
      expect(v.tokens["key-mask"]).toMatch(/mask-brush-head.*mask-brush-tail.*mask-brush-body/);
      // A title's stroke lifts in a part of its own, after the words.
      expect(v.tokens["panel-title-mask"]).toMatch(/mask-brush-head.*mask-brush-body/);
      expect(v.tokens["panel-title-tail-mask"]).toMatch(/mask-brush-tail/);
      expect(v.tokens["quota-enso"]).toMatch(/mask-enso/);
      expect(v.tokens["panel-title-font"]).toMatch(/Kurale/);
    }
  });

  it("Classic has no effect, glow, backdrop, chamfer or slant (#40)", () => {
    for (const v of [classic.variants.dark!, classic.variants.light!]) {
      expect(Object.values(v.motion).every((on) => !on)).toBe(true);
      for (const n of TOKEN_NAMES) {
        if (/^(cut|slant)-/.test(n)) expect(resolveToken(v, n), n).toMatch(/^0(px|%)$/);
        if (/^(glow-|fx-(channel|slice-[abc]|flash|scan-|badge))/.test(n)) expect(resolveToken(v, n), n).toBe("transparent");
        if (/^(backdrop-(side|main|aside|pattern)|fx-scanlines)(-hot)?$/.test(n)) expect(resolveToken(v, n), n).toBe("none");
      }
    }
  });

  it("Netrunner Dark's inks, text and contours pass (#233)", () => {
    expect(low(netrunner.variants.dark!)).toEqual([]);
  });

  /** The lightest (dark themes) or darkest (light) ground of each picture, averaged over 24px: [side, main, aside]. */
  const PICTURES: [string, ThemeVariant, [string, string, string]][] = [
    ["netrunner dark", netrunner.variants.dark!, ["rgb(84,35,50)", "rgb(51,51,63)", "rgb(84,35,50)"]],
    ["zen dark", zen.variants.dark!, ["rgb(141,110,83)", "rgb(213,186,157)", "rgb(172,139,108)"]],
    ["zen light", zen.variants.light!, ["rgb(163,137,110)", "rgb(91,75,60)", "rgb(103,80,58)"]],
  ];
  it("text stays readable over the worst spot of every picture, under its wash and the region's fill (#233)", () => {
    const bad: string[] = [];
    for (const [name, v, [side, main, aside]] of PICTURES) {
      const one = (n: TokenName) => coloursIn(resolveToken(v, n))[0];
      const laid = (picture: string, ...layers: TokenName[]) => layers.reduce((under, n) => over(one(n), under), parseColour(picture)!);
      const grounds = {
        "a region of the sidebar": laid(side, "overlay-wash-side", "panel-fill"),
        "a list of the dock": laid(aside, "overlay-wash-side", "panel-fill"),
        "a full screen": laid(main, "overlay-wash-page"),
        "a region of a full screen": laid(main, "overlay-wash-page", "panel-fill"),
      };
      for (const [where, ground] of Object.entries(grounds))
        for (const t of ["text-default", "text-muted", "text-dim", "text-label", "text-accent", "text-heading"] as TokenName[]) {
          const r = contrast(over(one(t), ground), ground);
          if (r < 4.5) bad.push(`${name}, ${where}: ${t} ${r.toFixed(2)}`);
        }
    }
    expect(bad).toEqual([]);
  });

  it("the contrast check catches a shared ink on a dark and a light fill", () => {
    const v = clone(plain.variants.light!);
    v.tokens["text-on-selected"] = v.palette.text;
    expect(low(v).map((x) => x.split(" ").slice(0, 3).join(" "))).toEqual(expect.arrayContaining(["run-fill-selected → text-on-selected"]));
  });
});

describe("the run tree as framed plates (#259)", () => {
  it("is Netrunner's alone, with every value and no other", () => {
    expect([netrunner, classic, zen, plain as ThemeFamily].filter((f) => f.tree).map((f) => f.id)).toEqual(["netrunner"]);
    expect(Object.keys(netrunner.tree!).sort()).toEqual([...TREE_PLATE_VARS].sort());
  });
  it("its stylesheet touches no other family and uses every value", () => {
    const css = readFileSync(new URL("../styles/tree-plates.css", import.meta.url), "utf8").replace(/\/\*[^]*?\*\//g, "");
    const rules = [...css.matchAll(/([^{}]+)\{[^{}]*\}/g)].map((m) => m[1].trim()).filter((s) => !/^(from|to|@keyframes)/.test(s));
    expect(rules.filter((s) => !/\.is-plates\b|\.tree-lg/.test(s))).toEqual([]);
    expect(TREE_PLATE_VARS.filter((n) => !css.includes(`var(--tree-${n})`))).toEqual([]);
  });
});

describe("registry", () => {
  it("offers complete families; fixtures only when asked", () => {
    expect(reg().offered().map((f) => f.id)).toEqual(["netrunner"]);
    expect(reg().offered(true).map((f) => f.id)).toEqual(["netrunner", "plain-fixture"]);
    expect(reg().modes("netrunner")).toEqual(["dark"]);
    expect(reg().modes("plain-fixture")).toEqual(["dark", "light"]);
  });

  it("resolves a full pair", () => {
    const r = reg().resolve({ theme: "plain-fixture", mode: "light" }, true);
    expect([r.family.id, r.mode, r.familyFallback, r.modeFallback]).toEqual(["plain-fixture", "light", null, null]);
    expect(reg().resolve({ theme: "plain-fixture", mode: "system" }, false).mode).toBe("light");
    expect(reg().resolve({ theme: "plain-fixture", mode: "system" }, true).mode).toBe("dark");
  });

  it("a missing mode falls back to what the family has, the preference stays", () => {
    const pref = { theme: "netrunner", mode: "light" as const };
    const r = reg().resolve(pref, false);
    expect([r.family.id, r.mode, r.familyFallback, r.modeFallback]).toEqual(["netrunner", "dark", null, "mode-unavailable"]);
    expect(pref.mode).toBe("light");
  });

  it("an unknown id falls back to Netrunner and is told apart from an incomplete family", () => {
    expect(reg().resolve({ theme: "zen", mode: "dark" }, true).familyFallback).toBe("unknown-family");
    // Both reasons are kept: an unknown family asked in light shows Netrunner dark.
    const both = reg().resolve({ theme: "zen", mode: "light" }, true);
    expect([both.familyFallback, both.modeFallback]).toEqual(["unknown-family", "mode-unavailable"]);
    const broken: ThemeFamily = { id: "broken", name: "Broken", variants: { dark: { ...clone(plain.variants.dark!), tokens: {} as never } } };
    const r = new ThemeRegistry([netrunner, broken]);
    expect(r.modes("broken")).toEqual([]);
    expect(r.problems.get("broken/dark")?.length).toBeGreaterThan(0);
    expect(r.offered(true).map((f) => f.id)).toEqual(["netrunner"]);
    const x = r.resolve({ theme: "broken", mode: "dark" }, true);
    expect([x.family.id, x.familyFallback]).toEqual(["netrunner", "family-incomplete"]);
  });

  it("a family registered twice is refused", () => {
    expect(() => new ThemeRegistry([netrunner, netrunner])).toThrow();
  });
});

describe("engine helpers", () => {
  it("emits every token and the palette, and resolves values for JS", () => {
    const css = cssFor(netrunner.variants.dark!);
    for (const n of TOKEN_NAMES) expect(css).toContain(`--${n}:`);
    expect(css).toContain("--p-red-500:#FF2B4A;");
    expect(resolveToken(netrunner.variants.dark!, "surface-app")).toBe("#0B0609");
    expect(resolveToken(netrunner.variants.dark!, "line-frame")).toBe("rgba(255,43,74,.45)");
  });

  it("reduced motion turns every moving effect off (glow stands still and stays); a theme without an effect never runs it", () => {
    const all = Object.fromEntries(EFFECTS.map((e) => [e, true])) as Record<(typeof EFFECTS)[number], boolean>;
    expect(effectivePolicy(all, true)).toEqual({ glitch: false, breathe: false, glow: true, scan: false, pulse: false, reveal: false, cycle: false, ink: false, drift: false, scroll: false });
    expect(effectivePolicy({ ...all, glow: false }, true).glow).toBe(false);
    expect(effectivePolicy({ ...all, glitch: false }, false).glitch).toBe(false);
    expect(effectivePolicy(all, false).glitch).toBe(true);
  });
});

describe("appearance preferences", () => {
  it("defaults to Netrunner Dark with Netrunner words", () => {
    expect(parseAppearance(null)).toEqual(DEFAULT_APPEARANCE);
    expect(DEFAULT_APPEARANCE).toEqual({ theme: "netrunner", mode: "dark", lexicon: null });
  });

  it("keeps good fields, replaces bad ones, survives junk", () => {
    expect(parseAppearance('{"theme":"plain-fixture","mode":"neon","lexicon":"standard"}')).toEqual({ theme: "plain-fixture", mode: "dark", lexicon: "standard" });
    expect(parseAppearance("{not json")).toEqual(DEFAULT_APPEARANCE);
    expect(parseAppearance("[1,2]")).toEqual(DEFAULT_APPEARANCE);
    expect(parseAppearance('{"theme":"../../x"}').theme).toBe("netrunner");
  });

  it("round-trips with a version and keeps an unknown family id for later", () => {
    const s = serializeAppearance({ theme: "orbital", mode: "system", lexicon: "standard" });
    expect(JSON.parse(s).v).toBe(1);
    expect(parseAppearance(s)).toEqual({ theme: "orbital", mode: "system", lexicon: "standard" });
  });
});

describe("engine (runtime)", () => {
  function fakeEnv() {
    const els = new Map<string, { id: string; textContent: string }>();
    const attrs: Record<string, string> = {};
    const dataset: Record<string, string> = {};
    const doc = {
      getElementById: (id: string) => els.get(id) ?? null,
      createElement: () => ({ id: "", textContent: "" }),
      head: { prepend: (el: { id: string; textContent: string }) => els.set(el.id, el) },
      documentElement: { dataset, setAttribute: (k: string, v: string) => { attrs[k] = v; } },
    };
    const mqs = new Map<string, { matches: boolean; fns: ((e: { matches: boolean }) => void)[] }>();
    const matchMedia = (q: string) => {
      const m = mqs.get(q) ?? { matches: q.includes("dark"), fns: [] };
      mqs.set(q, m);
      return { get matches() { return m.matches; }, addEventListener: (_: string, fn: (e: { matches: boolean }) => void) => m.fns.push(fn) };
    };
    const flip = (q: string, matches: boolean) => { const m = mqs.get(q)!; m.matches = matches; m.fns.forEach((f) => f({ matches })); };
    return { doc, els, attrs, dataset, matchMedia, mqs, flip };
  }

  it("applies, switches A→B→A in place, follows the OS and reduced motion, and leaks nothing", () => {
    const f = fakeEnv();
    const [pref, setPref] = createSignal<Appearance>({ theme: "netrunner", mode: "dark", lexicon: "netrunner" });
    const e = createThemeEngine({ document: f.doc as never, matchMedia: f.matchMedia as never, appearance: pref, registry: reg() });
    const style = f.els.get("deck-theme")!;
    expect(style.textContent).toBe(cssFor(netrunner.variants.dark!));
    expect([f.dataset.theme, f.dataset.mode, f.attrs["data-fx-glitch"]]).toEqual(["netrunner", "dark", "on"]);

    const seen: string[] = [];
    const off = e.onThemeApplied((r) => seen.push(`${r.family.id}/${r.mode}`));
    setPref({ theme: "plain-fixture", mode: "light", lexicon: "netrunner" });
    expect(f.els.get("deck-theme")).toBe(style);
    expect(style.textContent).toBe(cssFor(plain.variants.light!));
    expect([f.dataset.theme, f.dataset.mode, f.attrs["data-fx-glitch"]]).toEqual(["plain-fixture", "light", "off"]);

    setPref({ theme: "plain-fixture", mode: "system", lexicon: "netrunner" });
    expect(f.dataset.mode).toBe("dark");
    f.flip("(prefers-color-scheme: dark)", false);
    expect(f.dataset.mode).toBe("light");

    setPref({ theme: "netrunner", mode: "dark", lexicon: "standard" });
    expect(style.textContent).toBe(cssFor(netrunner.variants.dark!));
    expect(f.attrs["data-fx-breathe"]).toBe("on");
    f.flip("(prefers-reduced-motion: reduce)", true);
    expect(f.attrs["data-fx-breathe"]).toBe("off");

    // A lexicon change alone does not re-apply the theme.
    const before = seen.length;
    setPref({ theme: "netrunner", mode: "dark", lexicon: "netrunner" });
    expect(seen.length).toBe(before);
    expect(seen).toEqual(["netrunner/dark", "plain-fixture/light", "plain-fixture/dark", "plain-fixture/light", "netrunner/dark"]);

    // One style element, one listener per query, subscriptions removed on request.
    expect(f.els.size).toBe(1);
    for (const m of f.mqs.values()) expect(m.fns.length).toBe(1);
    off();
    expect(e.listeners()).toBe(0);
    e.dispose();
  });

  it("a subscriber's own signal reads do not make the engine re-apply, and one that throws does not stop the next", () => {
    const f = fakeEnv();
    const [pref, setPref] = createSignal<Appearance>({ theme: "netrunner", mode: "dark", lexicon: "netrunner" });
    const e = createThemeEngine({ document: f.doc as never, matchMedia: f.matchMedia as never, appearance: pref, registry: reg() });
    const [width, setWidth] = createSignal(100);
    const calls = { reader: 0, thrower: 0, after: 0 };
    const errors: unknown[] = [];
    const origError = console.error;
    console.error = (...a: unknown[]) => { errors.push(a); };
    try {
      e.onThemeApplied(() => { calls.reader++; width(); });
      e.onThemeApplied(() => { calls.thrower++; throw new Error("boom"); });
      e.onThemeApplied(() => { calls.after++; });
      expect(calls).toEqual({ reader: 1, thrower: 1, after: 1 });
      // A resize (the subscriber's signal) does not re-run the engine: no subscriber runs again.
      setWidth(200);
      setWidth(300);
      expect(calls).toEqual({ reader: 1, thrower: 1, after: 1 });
      // A theme change reaches every subscriber, the one after the thrower included.
      setPref({ theme: "plain-fixture", mode: "light", lexicon: "netrunner" });
      expect(calls).toEqual({ reader: 2, thrower: 2, after: 2 });
      expect(f.els.get("deck-theme")!.textContent).toBe(cssFor(plain.variants.light!));
      expect(errors.length).toBe(2);
    } finally {
      console.error = origError;
      e.dispose();
    }
  });
});
