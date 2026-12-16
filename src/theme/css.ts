/** The CSS text of a variant: palette then tokens, on :root. Pure; also used at build time (vite.config.ts). */
import { TOKEN_NAMES, type ThemeVariant } from "./contract";

export function cssFor(v: ThemeVariant): string {
  const lines: string[] = [];
  for (const [k, val] of Object.entries(v.palette)) lines.push(`--p-${k}:${val};`);
  for (const k of TOKEN_NAMES) lines.push(`--${k}:${v.tokens[k]};`);
  return `:root{${lines.join("")}}`;
}

/**
 * A variant as it may be written before the app bundle runs (the inline <style> of
 * index.html, theme-boot.js): every value with a picture (`url()`) becomes `none`.
 * At build time those URLs are paths of the build machine, not of the bundle; Vite
 * resolves the files inside the bundle, and the engine applies them before the first render.
 */
export function firstPaintVariant(v: ThemeVariant): ThemeVariant {
  const strip = <T extends Record<string, string>>(o: T): T => Object.fromEntries(Object.entries(o).map(([k, x]) => [k, /url\(/.test(x) ? "none" : x])) as T;
  return { ...v, palette: strip(v.palette), tokens: strip(v.tokens) };
}
