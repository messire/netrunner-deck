import { For } from "solid-js";
import { effectOn } from "../theme/engine";
import { whileOn } from "../theme/fx";
import { runGlitch, type GlitchParts } from "./glitchRun";

/**
 * Glitched title text: a faint permanent RGB fringe, and every few seconds a burst of interference —
 * horizontal slices of the text torn sideways, red/cyan channels split apart, the base text jittering
 * and a scanline/noise overlay flickering. Bursts are driven from JS so every one is different
 * (./glitchRun.ts), and only while the theme's `glitch` effect is on: when it goes off (another theme,
 * reduced motion) the bursts stop at once and every inline style they wrote is cleared.
 */
const SLICES = 7;

export default function Glitch(p: { text: string }) {
  let root!: HTMLSpanElement;
  let base!: HTMLSpanElement;
  let red!: HTMLSpanElement;
  let cyan!: HTMLSpanElement;
  const slices: HTMLSpanElement[] = [];
  const parts = (): GlitchParts => ({ root, base, red, cyan, slices });

  whileOn(() => effectOn("glitch"), (t) => runGlitch(parts(), t));

  return (
    <span class="glitch" ref={root}>
      <span class="g-base" ref={base}>{p.text}</span>
      <span class="g-ch g-red" ref={red} aria-hidden="true">{p.text}</span>
      <span class="g-ch g-cyan" ref={cyan} aria-hidden="true">{p.text}</span>
      <For each={Array.from({ length: SLICES })}>
        {() => <span class="g-sl" ref={(el) => slices.push(el)} aria-hidden="true">{p.text}</span>}
      </For>
      <span class="g-scan" aria-hidden="true" />
    </span>
  );
}
