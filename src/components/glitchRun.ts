/**
 * The title glitch (Glitch.tsx) as plain logic over its elements, so it can run, stop
 * and be tested without a page: a burst every few seconds of torn slices, split
 * channels and a shuddering base text. It runs only while the theme's `glitch` effect
 * is on (src/theme/fx.ts › whileOn); stopping cancels its timers and wipes every inline
 * style a frame wrote.
 */
import type { FxTimers } from "../theme/fx";

/** The style and class surface the glitch writes (an HTMLElement, or a fake in tests). */
export interface GlitchEl {
  style: { transform: string; clipPath: string; opacity: string; color: string };
  classList: { add(c: string): void; remove(c: string): void };
}
export interface GlitchParts { root: GlitchEl; base: GlitchEl; red: GlitchEl; cyan: GlitchEl; slices: GlitchEl[] }

const COLORS = ["var(--fx-slice-title)", "var(--fx-slice-title)", "var(--fx-slice-a)", "var(--fx-slice-b)", "var(--fx-slice-c)", "var(--fx-slice-b)"];
const rnd = (a: number, b: number) => a + Math.random() * (b - a);
const pick = <T,>(xs: T[]) => xs[Math.floor(Math.random() * xs.length)];

/** Between bursts: the copies are hidden (their last offsets stay, unseen). */
export function calmGlitch(g: GlitchParts) {
  g.root.classList.remove("hot");
  g.base.style.transform = "";
  g.base.style.clipPath = "";
  for (const ch of [g.red, g.cyan]) ch.style.opacity = "0";
  for (const s of g.slices) s.style.opacity = "0";
}

/** Effect off: nothing of any frame is left, only the plain text. */
export function clearGlitch(g: GlitchParts) {
  calmGlitch(g);
  for (const el of [g.red, g.cyan, ...g.slices]) { el.style.transform = ""; el.style.clipPath = ""; el.style.color = ""; }
}

function frame(g: GlitchParts, power: number) {
  g.root.classList.add("hot");
  // the text itself shudders and sometimes loses a band
  g.base.style.transform = Math.random() < 0.6 ? `translateX(${rnd(-2, 2) * power}px) skewX(${rnd(-10, 10) * power}deg)` : "";
  if (Math.random() < 0.35) {
    const top = rnd(0, 70);
    g.base.style.clipPath = `polygon(0 0,100% 0,100% ${top}%,0 ${top}%,0 ${top + rnd(8, 25)}%,100% ${top + rnd(8, 25)}%,100% 100%,0 100%)`;
  } else g.base.style.clipPath = "";
  // channel split: red one way, cyan the other
  const d = rnd(1.5, 5) * power;
  g.red.style.opacity = g.cyan.style.opacity = String(rnd(0.6, 1));
  g.red.style.transform = `translate(${-d}px,${rnd(-1, 1)}px)`;
  g.cyan.style.transform = `translate(${d}px,${rnd(-1, 1)}px)`;
  // torn slices: thin horizontal bands shoved sideways
  for (const s of g.slices) {
    if (Math.random() < 0.3) { s.style.opacity = "0"; continue; }
    const top = rnd(-5, 90);
    const h = Math.random() < 0.7 ? rnd(4, 14) : rnd(15, 35);
    s.style.clipPath = `inset(${top}% -20px ${Math.max(0, 100 - top - h)}% -20px)`;
    s.style.transform = `translateX(${(Math.random() < 0.5 ? -1 : 1) * rnd(2, 16) * power}px)`;
    s.style.color = pick(COLORS);
    s.style.opacity = String(rnd(0.7, 1));
  }
}

/**
 * Starts the bursts on `t` (the effect's timer scope) and returns the stop function:
 * the caller cancels `t`, then stop clears what the frames wrote.
 */
export function runGlitch(g: GlitchParts, t: FxTimers): () => void {
  const burst = () => {
    const power = Math.random() < 0.25 ? 1.6 : 1;
    let left = Math.round(rnd(3, 9) * power);
    const step = () => {
      if (left-- <= 0) {
        calmGlitch(g);
        // now and then an aftershock right after; otherwise a quiet spell
        t.later(burst, Math.random() < 0.3 ? rnd(120, 400) : rnd(1500, 4500));
        return;
      }
      frame(g, power);
      t.later(step, rnd(35, 85));
    };
    step();
  };
  calmGlitch(g);
  t.later(burst, rnd(800, 2500));
  return () => clearGlitch(g);
}
