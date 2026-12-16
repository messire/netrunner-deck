/**
 * The native shell follows the theme (TH-04 #20): the Tauri window's and
 * webview's background take the shown variant's `surface-app`, so a resize or a
 * slow paint never shows another theme's colour behind the page.
 *
 * Before any script runs the window has `src-tauri/tauri.conf.json`'s
 * `backgroundColor`: that is Netrunner Dark's `surface-app` (terminal.test.ts
 * fails if the two drift apart), the default and today the only variant a
 * release offers. The call is made only when the colour differs from what the
 * window already shows, so a Netrunner Dark start never calls the native API.
 */
import type { ThemeVariant } from "./contract";
import { resolveToken } from "./engine";
import { rgbOf } from "./terminal";

/** The window colour of a variant, or null when its `surface-app` is not an opaque hex colour (then the window keeps what it has). */
export function windowColour(v: ThemeVariant): [number, number, number] | null {
  try { return rgbOf(resolveToken(v, "surface-app")); } catch { return null; }
}

/**
 * Subscribes `set` to applied variants. `initial` is what the window shows
 * before (tauri.conf.json). Returns the unsubscribe.
 */
export function followThemeNative(
  onApplied: (fn: (r: { variant: ThemeVariant; family: { id: string } }) => void) => () => unknown,
  set: (rgb: [number, number, number]) => Promise<void>,
  initial: [number, number, number] | null,
): () => void {
  let shown = initial?.join(",") ?? "";
  const off = onApplied((r) => {
    const rgb = windowColour(r.variant);
    if (!rgb || rgb.join(",") === shown) return;
    shown = rgb.join(",");
    set(rgb).catch((e) => console.warn(`window background (${r.family.id}):`, e));
  });
  return () => { off(); };
}
