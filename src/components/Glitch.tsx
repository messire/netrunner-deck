import { For, onCleanup, onMount } from "solid-js";

/**
 * Glitched title text: a faint permanent RGB fringe, and every few seconds a burst of interference —
 * horizontal slices of the text torn sideways, red/cyan channels split apart, the base text jittering
 * and a scanline/noise overlay flickering. Bursts are driven from JS so every one is different.
 */
const SLICES = 7;
const COLORS = ["var(--yel)", "var(--yel)", "var(--red)", "#39FF5A", "var(--cy)", "#39FF5A"];

const rnd = (a: number, b: number) => a + Math.random() * (b - a);
const pick = <T,>(xs: T[]) => xs[Math.floor(Math.random() * xs.length)];

export default function Glitch(p: { text: string }) {
  let root!: HTMLSpanElement;
  let base!: HTMLSpanElement;
  let red!: HTMLSpanElement;
  let cyan!: HTMLSpanElement;
  const slices: HTMLSpanElement[] = [];
  let timer: number | undefined;

  const calm = () => {
    root.classList.remove("hot");
    base.style.transform = "";
    base.style.clipPath = "";
    for (const ch of [red, cyan]) ch.style.opacity = "0";
    for (const s of slices) s.style.opacity = "0";
  };

  const frame = (power: number) => {
    root.classList.add("hot");
    // the text itself shudders and sometimes loses a band
    base.style.transform = Math.random() < 0.6 ? `translateX(${rnd(-2, 2) * power}px) skewX(${rnd(-10, 10) * power}deg)` : "";
    if (Math.random() < 0.35) {
      const top = rnd(0, 70);
      base.style.clipPath = `polygon(0 0,100% 0,100% ${top}%,0 ${top}%,0 ${top + rnd(8, 25)}%,100% ${top + rnd(8, 25)}%,100% 100%,0 100%)`;
    } else base.style.clipPath = "";
    // channel split: red one way, cyan the other
    const d = rnd(1.5, 5) * power;
    red.style.opacity = cyan.style.opacity = String(rnd(0.6, 1));
    red.style.transform = `translate(${-d}px,${rnd(-1, 1)}px)`;
    cyan.style.transform = `translate(${d}px,${rnd(-1, 1)}px)`;
    // torn slices: thin horizontal bands shoved sideways
    for (const s of slices) {
      if (Math.random() < 0.3) { s.style.opacity = "0"; continue; }
      const top = rnd(-5, 90);
      const h = Math.random() < 0.7 ? rnd(4, 14) : rnd(15, 35);
      s.style.clipPath = `inset(${top}% -20px ${Math.max(0, 100 - top - h)}% -20px)`;
      s.style.transform = `translateX(${(Math.random() < 0.5 ? -1 : 1) * rnd(2, 16) * power}px)`;
      s.style.color = pick(COLORS);
      s.style.opacity = String(rnd(0.7, 1));
    }
  };

  const burst = () => {
    const power = Math.random() < 0.25 ? 1.6 : 1;
    let left = Math.round(rnd(3, 9) * power);
    const step = () => {
      if (left-- <= 0) {
        calm();
        // now and then an aftershock right after; otherwise a quiet spell
        timer = window.setTimeout(burst, Math.random() < 0.3 ? rnd(120, 400) : rnd(1500, 4500));
        return;
      }
      frame(power);
      timer = window.setTimeout(step, rnd(35, 85));
    };
    step();
  };

  onMount(() => {
    calm();
    if (window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
    timer = window.setTimeout(burst, rnd(800, 2500));
  });
  onCleanup(() => clearTimeout(timer));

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
