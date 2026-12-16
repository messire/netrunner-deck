/** Checks that a registered variant is whole before Deck offers it. */
import { EFFECTS, ID_PATTERN, TOKEN_KINDS, TOKEN_NAMES, type ThemeVariant, type TokenKind } from "./contract";

/** `var(--name)` with nothing else inside: the only reference a theme value may use. */
export const VAR_REF = /var\(\s*--([a-zA-Z0-9-]+)\s*\)/g;
const ANY_VAR = /var\(/g;

/** A value that cannot break out of its declaration: no ; { } outside quotes, balanced () and quotes. */
export function safeCssValue(v: string): boolean {
  let depth = 0, quote: string | null = null;
  for (const ch of v) {
    if (quote) { if (ch === quote) quote = null; continue; }
    if (ch === '"' || ch === "'") quote = ch;
    else if (ch === "(") depth++;
    else if (ch === ")") { if (--depth < 0) return false; }
    else if (ch === ";" || ch === "{" || ch === "}" || ch === "\\") return false;
  }
  return depth === 0 && !quote;
}

const COLOR = /^(#[0-9a-fA-F]{3,8}|rgba?\(.+\)|hsla?\(.+\)|color-mix\(.+\)|transparent|currentColor|[a-z]+)$/;
const TERMINAL_HEX = /^#([0-9a-fA-F]{3}|[0-9a-fA-F]{6})$/;
const LENGTH = /^(-?[\d.]+(px|em|rem|%)?|calc\(.+\)|0)$/;
const NUMBER = /^-?[\d.]+$/;
const IMAGE = /^(url|linear-gradient|radial-gradient|repeating-linear-gradient)\(|\b(url|gradient)\(/;
/** Kind check on a value after palette references are replaced; `var()` of other tokens is checked through them. */
function kindOk(kind: TokenKind, v: string): boolean {
  if (/var\(/.test(v)) return true;
  switch (kind) {
    case "color": return COLOR.test(v);
    case "paint": return COLOR.test(v) || IMAGE.test(v);
    case "length": return LENGTH.test(v);
    case "number": return NUMBER.test(v);
    case "image": return v === "none" || IMAGE.test(v);
    case "shadow": return v === "none" || /\d/.test(v);
    default: return true;
  }
}

export function validateVariant(v: ThemeVariant | undefined): string[] {
  if (!v) return ["variant missing"];
  const problems: string[] = [];
  const tokens = (v.tokens ?? {}) as Record<string, unknown>;
  const palette = (v.palette ?? {}) as Record<string, unknown>;
  const known = new Set<string>(TOKEN_NAMES);
  for (const name of TOKEN_NAMES) {
    const value = tokens[name];
    if (typeof value !== "string" || !value.trim()) problems.push(`token --${name} missing`);
  }
  for (const name of Object.keys(tokens)) if (!known.has(name)) problems.push(`token --${name} is not in the contract`);
  for (const [name, value] of Object.entries(palette)) {
    if (!ID_PATTERN.test(name)) problems.push(`palette key ${name} is not an id`);
    if (typeof value !== "string" || !value.trim()) problems.push(`palette --p-${name} empty`);
    else if (/var\(/.test(value)) problems.push(`palette --p-${name} must be a raw value`);
    else if (!safeCssValue(value)) problems.push(`palette --p-${name} is not a safe CSS value`);
  }
  const refs = new Map<string, string[]>();
  for (const name of TOKEN_NAMES) {
    const value = tokens[name];
    if (typeof value !== "string" || !value.trim()) continue;
    if (!safeCssValue(value)) { problems.push(`token --${name} is not a safe CSS value`); continue; }
    const all = (value.match(ANY_VAR) ?? []).length, plain = [...value.matchAll(VAR_REF)];
    if (all !== plain.length) problems.push(`token --${name} uses var() with a fallback`);
    const out: string[] = [];
    for (const m of plain) {
      const ref = m[1];
      if (ref.startsWith("p-")) { if (!(ref.slice(2) in palette)) problems.push(`token --${name} reads missing --${ref}`); }
      else if (known.has(ref)) out.push(ref);
      else problems.push(`token --${name} reads --${ref}, which is not a token`);
    }
    refs.set(name, out);
    const withPalette = value.replace(VAR_REF, (w, ref: string) => (ref.startsWith("p-") && typeof palette[ref.slice(2)] === "string" ? (palette[ref.slice(2)] as string) : w)).trim();
    if (!kindOk(TOKEN_KINDS[name], withPalette)) problems.push(`token --${name} is not a ${TOKEN_KINDS[name]}: ${withPalette}`);
  }
  // Terminal colours go to xterm and into SGR sequences (terminal.ts), which take an opaque
  // `#rgb` / `#rrggbb` only: anything else would make the terminal look throw, so it is refused here.
  const resolve = (value: string, depth: number): string => depth > 16 ? value : value.replace(VAR_REF, (w, ref: string) => {
    if (ref.startsWith("p-")) return typeof palette[ref.slice(2)] === "string" ? (palette[ref.slice(2)] as string) : w;
    const t = tokens[ref];
    return known.has(ref) && typeof t === "string" ? resolve(t, depth + 1) : w;
  });
  for (const name of TOKEN_NAMES) {
    const value = tokens[name];
    if (!name.startsWith("term-") || TOKEN_KINDS[name] !== "color" || typeof value !== "string" || !value.trim()) continue;
    const final = resolve(value, 0).trim();
    if (!TERMINAL_HEX.test(final)) problems.push(`token --${name} is a terminal colour and must be opaque #rgb or #rrggbb: ${final}`);
  }
  const state = new Map<string, 1 | 2>();
  const visit = (n: string, path: string[]): void => {
    if (state.get(n) === 2) return;
    if (state.get(n) === 1) { problems.push(`cycle: ${[...path, n].map((x) => `--${x}`).join(" → ")}`); return; }
    state.set(n, 1);
    for (const r of refs.get(n) ?? []) visit(r, [...path, n]);
    state.set(n, 2);
  };
  for (const n of refs.keys()) visit(n, []);
  const motion = (v.motion ?? {}) as Record<string, unknown>;
  for (const e of EFFECTS) if (typeof motion[e] !== "boolean") problems.push(`motion.${e} missing`);
  return problems;
}
