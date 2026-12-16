/**
 * First paint in the stored appearance (TH-04 #20). `index.html` carries the
 * default variant's tokens inline (vite.config.ts); a stored choice of another
 * variant would show Netrunner Dark for the moment between the first paint and
 * the theme engine's start. This builds a tiny classic script, served as its own
 * file (`/theme-boot.js`, loaded synchronously from <head>: no inline script, so
 * the CSP's `script-src 'self'` holds), that reads `deck.appearance`, resolves it
 * as the registry does and writes that variant's CSS and `<html>` attributes
 * before the body is parsed. The engine takes over when it starts.
 *
 * Only variants other than the default's dark one are carried (the default is
 * already inline), so a release that offers Netrunner Dark alone ships a script
 * of a few hundred bytes that changes nothing. Pictures (`url()`) are written as
 * `none`, as in the inline copy (firstPaintVariant): no build path ends up in the file.
 */
import { DEFAULT_THEME, EFFECTS, MOVING, type ColorMode, type ThemeFamily } from "./contract";
import { APPEARANCE_KEY } from "../appearance";
import { cssFor, firstPaintVariant } from "./css";
import { validateVariant } from "./validate";

type Entry = { css: string | null; fx: string[] };

/** The script's text for these families (the ones the build registers). */
export function bootScript(families: ThemeFamily[], defaultTheme = DEFAULT_THEME): string {
  const table: Record<string, Partial<Record<ColorMode, Entry>>> = {};
  for (const f of families) {
    const modes: Partial<Record<ColorMode, Entry>> = {};
    for (const m of ["dark", "light"] as const) {
      const v = f.variants[m];
      if (!v || validateVariant(v).length) continue;
      const inline = f.id === defaultTheme && m === "dark";
      modes[m] = { css: inline ? null : cssFor(firstPaintVariant(v)), fx: EFFECTS.filter((e) => v.motion[e]) };
    }
    if (Object.keys(modes).length) table[f.id] = modes;
  }
  // `</` cannot end anything in a separate file, but keep the JSON inert anyway.
  const json = JSON.stringify(table).replace(/</g, "\\u003c");
  return `/* Deck: the stored appearance before first paint (src/theme/boot.ts) */
(function () {
  try {
    var T = ${json}, D = ${JSON.stringify(defaultTheme)}, FX = ${JSON.stringify(EFFECTS)}, MV = ${JSON.stringify([...MOVING])}, a = {};
    try { a = JSON.parse(localStorage.getItem(${JSON.stringify(APPEARANCE_KEY)})) || {}; } catch (e) { a = {}; }
    var mq = function (q, d) { try { return window.matchMedia ? window.matchMedia(q).matches : d; } catch (e) { return d; } };
    var id = typeof a.theme === "string" && Object.prototype.hasOwnProperty.call(T, a.theme) ? a.theme : D;
    var f = T[id];
    if (!f) return;
    var want = a.mode === "light" || a.mode === "dark" ? a.mode : a.mode === "system" ? (mq("(prefers-color-scheme: dark)", true) ? "dark" : "light") : "dark";
    var mode = f[want] ? want : f.dark ? "dark" : "light";
    var v = f[mode], root = document.documentElement;
    if (v.css !== null) { var s = document.getElementById("deck-theme"); if (s) s.textContent = v.css; }
    root.setAttribute("data-theme", id);
    root.setAttribute("data-mode", mode);
    var reduced = mq("(prefers-reduced-motion: reduce)", false);
    for (var i = 0; i < FX.length; i++) root.setAttribute("data-fx-" + FX[i], v.fx.indexOf(FX[i]) >= 0 && !(reduced && MV.indexOf(FX[i]) >= 0) ? "on" : "off");
  } catch (e) { /* the engine applies the theme when it starts */ }
})();
`;
}
