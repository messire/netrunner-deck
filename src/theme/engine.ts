/**
 * The theme engine: turns the stored appearance into what the document shows,
 * and keeps it in step while Deck runs. Nothing is re-created on a change:
 * one <style> element is rewritten and a few attributes on <html> flip, so
 * screens, terminals and sessions stay as they are.
 *
 * - CSS reads tokens as custom properties (`var(--surface-app)`).
 * - JS reads the same values via `tokenValue()` / `theme()`; never a literal.
 * - Effects: `<html data-fx-<effect>="on|off">` for CSS, `effectOn(e)` for JS
 *   (a theme without the effect, or reduced motion for an effect that moves,
 *   turns it off; JS effects stop their timers when it does: src/theme/fx.ts).
 * - `onThemeApplied(fn)`: surfaces outside the document (the native window,
 *   xterm) follow every applied variant.
 */
import { createEffect, createMemo, createRoot, createSignal, untrack, type Accessor } from "solid-js";
import { appearance, type Appearance } from "../appearance";
import { EFFECTS, MOVING, TOKEN_NAMES, type Effect, type MotionPolicy, type ThemeVariant, type TokenName } from "./contract";
import { registry, type Resolved, type ThemeRegistry } from "./registry";
import { VAR_REF } from "./validate";
import { cssFor } from "./css";

export { cssFor };

/** A token's final value, following `var()` through tokens and the palette (for JS surfaces). */
export function resolveToken(v: ThemeVariant, name: TokenName, depth = 0): string {
  const raw = v.tokens[name];
  if (depth > 16) return raw;
  return raw.replace(VAR_REF, (whole, ref: string) => {
    if (ref.startsWith("p-")) return v.palette[ref.slice(2)] ?? whole;
    return (TOKEN_NAMES as readonly string[]).includes(ref) ? resolveToken(v, ref as TokenName, depth + 1) : whole;
  });
}

/** Effects that move. Reduced motion stops these; `glow` is light that stands still and stays. */
export { MOVING };

export function effectivePolicy(theme: MotionPolicy, reduced: boolean): MotionPolicy {
  return Object.fromEntries(EFFECTS.map((e) => [e, theme[e] && !(reduced && MOVING.has(e))])) as MotionPolicy;
}

/** The pieces of the environment the engine touches, so tests can give their own. */
export interface EngineEnv {
  document?: Pick<Document, "getElementById" | "createElement" | "head" | "documentElement">;
  matchMedia?: (q: string) => Pick<MediaQueryList, "matches"> & Partial<Pick<MediaQueryList, "addEventListener" | "addListener">>;
  appearance: Accessor<Appearance>;
  registry: ThemeRegistry;
}

export function createThemeEngine(env: EngineEnv) {
  return createRoot((dispose) => {
    const media = (query: string, fallback: boolean): Accessor<boolean> => {
      const mq = env.matchMedia?.(query);
      const [v, set] = createSignal(mq ? mq.matches : fallback);
      const on = (e: { matches: boolean }) => set(e.matches);
      if (mq?.addEventListener) mq.addEventListener("change", on);
      else mq?.addListener?.(on as never);
      return v;
    };
    // Without a way to ask the OS, `system` means Deck's own default: dark.
    const systemDark = media("(prefers-color-scheme: dark)", true);
    const reducedMotion = media("(prefers-reduced-motion: reduce)", false);
    const resolved = createMemo<Resolved>(() => env.registry.resolve(env.appearance(), systemDark()), undefined as unknown as Resolved, {
      equals: (a, b) => !!a && a.variant === b.variant && a.familyFallback === b.familyFallback && a.modeFallback === b.modeFallback,
    });
    const motion = createMemo<MotionPolicy>(() => effectivePolicy(resolved().variant.motion, reducedMotion()), undefined as unknown as MotionPolicy, {
      equals: (a, b) => !!a && EFFECTS.every((e) => a[e] === b[e]),
    });
    const applied = new Set<(r: Resolved) => void>();
    // Subscribers run untracked (what they read must not make the engine re-apply the theme)
    // and one by one (one that throws does not keep the others from following the theme).
    const notify = (fn: (r: Resolved) => void, r: Resolved) => {
      try { untrack(() => fn(r)); } catch (err) { console.error("theme: an onThemeApplied subscriber failed", err); }
    };
    const doc = env.document;
    if (doc) {
      createEffect(() => {
        const r = resolved();
        let el = doc.getElementById("deck-theme") as HTMLStyleElement | null;
        if (!el) { el = doc.createElement("style"); el.id = "deck-theme"; doc.head.prepend(el); }
        const css = cssFor(r.variant);
        if (el.textContent !== css) el.textContent = css;
        doc.documentElement.dataset.theme = r.family.id;
        doc.documentElement.dataset.mode = r.mode;
        applied.forEach((fn) => notify(fn, r));
      });
      createEffect(() => {
        const m = motion();
        for (const e of EFFECTS) doc.documentElement.setAttribute(`data-fx-${e}`, m[e] ? "on" : "off");
      });
    }
    const onThemeApplied = (fn: (r: Resolved) => void) => { applied.add(fn); notify(fn, untrack(resolved)); return () => applied.delete(fn); };
    return { systemDark, reducedMotion, resolved, motion, onThemeApplied, dispose, listeners: () => applied.size };
  });
}

const engine = createThemeEngine({
  document: typeof document !== "undefined" ? document : undefined,
  matchMedia: typeof window !== "undefined" && window.matchMedia ? (q) => window.matchMedia(q) : undefined,
  appearance,
  registry,
});
if (import.meta.hot) import.meta.hot.dispose(() => engine.dispose());

/** What is shown now: family, effective mode, variant, why it differs from the preference. */
export const theme = engine.resolved;
/** Whether an optional effect may run now (theme has it and, if it moves, motion is not reduced). Reactive. */
export const effectOn = (e: Effect) => engine.motion()[e];
/** The shown family's QUICKHACKS icons (reactive). */
export const quickhacksArt = () => registry.quickhacksOf(theme().family);
/** The shown family's interface icons (reactive). */
export const iconArt = () => registry.iconsOf(theme().family);
/** The shown family's framed run tree, if it draws one: the custom properties it stands on (reactive). */
export const treePlates = createRoot(() => createMemo(() => {
  const t = theme().family.tree;
  return t && Object.fromEntries(Object.entries(t).map(([k, v]) => [`--tree-${k}`, v]));
}));
export const reducedMotion = engine.reducedMotion;
export const systemDark = engine.systemDark;
export const onThemeApplied = engine.onThemeApplied;
/** How many `onThemeApplied` subscribers are live (for the behaviour checks: a switch must not add any). */
export const themeSubscribers = () => engine.listeners();
/** A token's final value in the shown variant (reactive). */
export const tokenValue = (name: TokenName) => resolveToken(theme().variant, name);
