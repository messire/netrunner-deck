import { For, Index, Show, createEffect, createMemo, createSignal, on, onCleanup, onMount } from "solid-js";
import { litSegments, litShare, readTokens, segmentCount, segmentWidth, type QuotaTokens } from "./quota";

/** Usage colour: cyan to 39 %, green to 69 %, yellow to 89 %, red from 90 %. */
export const quotaTier = (pct: number) => (pct >= 90 ? "q3" : pct >= 70 ? "q2" : pct >= 40 ? "q1" : "q0");

/** Per bar (its `id`): its random breathing rhythm and the last figure shown. A card is rebuilt
 *  when new figures arrive, so this keeps the rhythm going and lets the bar move from the old
 *  figure to the new one instead of jumping. */
const quotaState = new Map<string, { born: number; breath: number; pct: number | null }>();
/** How hard a glitch frame hits: ranges for channel offset (px) and opacity, number of torn
 *  runs, tear offset (in whole segments), number of blocks. */
interface GlitchLevel { ch: [number, number]; chOp: [number, number]; tears: [number, number]; tear: [number, number]; blocks: [number, number] }
const GLITCH_YELLOW: GlitchLevel = { ch: [1, 3], chOp: [0.4, 0.7], tears: [1, 3], tear: [1, 1], blocks: [0, 2] };
const GLITCH_RED: GlitchLevel = { ch: [2, 5], chOp: [0.6, 0.95], tears: [3, 6], tear: [1, 2], blocks: [2, 5] };
const pickOf = <T,>(xs: T[]) => xs[Math.floor(Math.random() * xs.length)];
const reducedMotion = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
const rand = (lo: number, hi: number) => lo + Math.random() * (hi - lo);
/** The fill moves within this long; then the bar forgets where it came from. */
const FILL_MS = 400;
/** A width change counts as one resize until the bar has been still this long. */
const RESIZE_QUIET_MS = 150;

export interface QuotaBarProps {
  /** Keeps rhythm and last figure across rebuilds: one id per account and window. */
  id: string;
  label: string;
  /** 0..100; null when there is no figure (not the same as 0 %). */
  pct: number | null;
  /** The time to reset, in its own column right of the figure; "" keeps the column empty. */
  reset?: string;
  resetTitle?: string;
  /** The folded block's small bar: label and figure above, square segments below, effects scaled down. */
  compact?: boolean;
  /** A signed-out identity: the figure is set smaller. */
  muted?: boolean;
}

/** One usage bar: label, segmented bar, figure (and reset time). The number of segments follows
 *  the bar's own width; the fill lights whole segments only, also while it moves. */
export function QuotaBar(p: QuotaBarProps) {
  // Glitch offsets in px scale with the bar; the CSS scales glow and scan.
  const amp = p.compact ? 0.5 : 1;
  const st = quotaState.get(p.id) ?? { born: performance.now() - rand(0, 7000), breath: rand(0, 1), pct: 0 };
  quotaState.set(p.id, st);
  const tier = () => quotaTier(p.pct ?? 0);

  // ---- geometry: the bar's own width, measured; tokens from the CSS ----
  let bar!: HTMLSpanElement;
  let tokens: QuotaTokens | undefined;
  const [width, setWidth] = createSignal(0);
  const [resizing, setResizing] = createSignal(false);
  const count = createMemo(() => { const w = width(); return tokens ? segmentCount(w, tokens) : 0; });
  const slots = createMemo(() => Array.from({ length: count() }, (_, k) => k));
  const gap = () => tokens?.gap ?? 0;
  const lit = (pct: number | null) => litSegments(pct, count());
  let quiet = 0;
  const measure = (w: number) => {
    // Hidden or not laid out: keep what is there rather than drop every segment.
    if (!(w > 0) || Math.abs(w - width()) < 0.01) return;
    tokens = readTokens(getComputedStyle(bar));
    if (width() > 0) {
      // A width change is not a new figure: no fill sweep, no glow slide.
      setResizing(true);
      clearTimeout(quiet);
      quiet = window.setTimeout(() => setResizing(false), RESIZE_QUIET_MS);
    }
    setWidth(w);
  };
  onMount(() => {
    measure(bar.getBoundingClientRect().width);
    const ro = new ResizeObserver((es) => { for (const e of es) measure(e.contentRect.width); });
    ro.observe(bar);
    onCleanup(() => { ro.disconnect(); clearTimeout(quiet); });
  });

  // ---- fill: start from what was shown last and move to the new figure on the next frame ----
  const [shown, setShown] = createSignal(st.pct);
  const [from, setFrom] = createSignal(st.pct);
  let settle = 0;
  createEffect(on(() => p.pct, (v) => {
    const raf = requestAnimationFrame(() => {
      setFrom(shown()); setShown(v); st.pct = v;
      clearTimeout(settle);
      settle = window.setTimeout(() => setFrom(v), FILL_MS);
    });
    onCleanup(() => cancelAnimationFrame(raf));
  }));
  onCleanup(() => clearTimeout(settle));
  const now = createMemo(() => lit(shown()));
  const share = () => litShare(now(), width(), count(), gap());
  // Fill left to right, empty right to left, one whole segment at a time, the whole move in
  // 150 ms (each segment switches at once at its turn: no fade, no partial segment).
  const moved = () => { const a = lit(from()) ?? 0, b = now() ?? 0; return resizing() ? 0 : Math.abs(b - a); };
  const delay = (k: number) => {
    const a = lit(from()) ?? 0, b = now() ?? 0;
    // only the segments that switch wait for their turn; the rest stay as they are
    if (!moved() || k < Math.min(a, b) || k >= Math.max(a, b)) return "0ms";
    const step = 150 / Math.abs(b - a);
    return `${b > a ? (k - a) * step : (a - 1 - k) * step}ms`;
  };
  // Breathing: each bar its own period inside its zone's range, phase kept across rebuilds.
  const breath = createMemo(() => {
    const [lo, hi] = tier() === "q0" ? [5, 7] : [3, 5];
    const dur = lo + st.breath * (hi - lo);
    const phase = ((performance.now() - st.born) / 1000) % dur;
    return { "--bd": `${dur.toFixed(2)}s`, "--bdl": `${(-phase).toFixed(2)}s` };
  });

  // Glitch: a damaged digital signal, frame by frame (35–60 ms, hard cuts, no easing):
  // red/cyan channel copies slip sideways on their own, runs of lit segments are torn out
  // of place, and short contrasting blocks flash. Every layer is a row of real segments
  // laid out like the bar (no tiled pattern, no clip): a layer shows a run of whole
  // segments [--a, --z) and moves by whole segments, so no frame shows a part of one.
  // Every frame is new; when the burst ends the bar is back at once.
  let gx!: HTMLSpanElement;
  /** 0, 1: red and cyan channels; 2–7: tears; 8–12: blocks. */
  const layers: HTMLSpanElement[] = [];
  const LAYERS = ["ui-q-red", "ui-q-cyan", ...Array(6).fill("ui-q-tear"), ...Array(5).fill("ui-q-blk")];
  const glitchy = () => tier() === "q2" || tier() === "q3";
  const calm = () => { gx.style.display = "none"; };
  const frame = (g: GlitchLevel) => {
    gx.style.display = "";
    const n = now() ?? 0;
    const pitch = segmentWidth(width(), count(), gap()) + gap();
    const int = (lo: number, hi: number) => Math.floor(rand(lo, hi + 1 - 1e-9));
    const side = () => (Math.random() < 0.5 ? -1 : 1);
    const show = (el: HTMLSpanElement | undefined, a: number, z: number, shift: number, opacity: number) => {
      if (!el) return;
      el.style.setProperty("--a", String(a));
      el.style.setProperty("--z", String(z));
      el.style.transform = `translateX(${(shift * pitch).toFixed(3)}px)`;
      el.style.opacity = opacity.toFixed(2);
    };
    const hide = (el: HTMLSpanElement | undefined) => { if (el) el.style.opacity = "0"; };
    // channels: the lit run, shifted by whole segments
    for (const [j, sign] of [[0, -1], [1, 1]] as const) {
      if (n < 1 || Math.random() < 0.15) { hide(layers[j]); continue; }
      show(layers[j], 0, n, sign * Math.max(1, Math.round((amp * rand(g.ch[0], g.ch[1])) / 2)), rand(g.chOp[0], g.chOp[1]));
    }
    // tears: runs of lit segments moved sideways by whole segments
    const active = Math.round(rand(g.tears[0], g.tears[1]));
    for (let j = 0; j < 6; j++) {
      const el = layers[2 + j];
      if (j >= active || n < 1) { hide(el); continue; }
      const a = int(0, Math.floor(n / 2)), z = int(Math.max(a + 1, Math.ceil(n / 2)), n);
      el?.style.setProperty("--gc", Math.random() < 0.75 ? "var(--q)" : pickOf(["#FF0033", "#00F0FF", "#fff"]));
      show(el, a, z, side() * int(g.tear[0], g.tear[1]), rand(0.75, 1));
    }
    // block artifacts: one to three whole segments of the lit run, in place
    const nb = Math.round(rand(g.blocks[0], g.blocks[1]));
    for (let j = 0; j < 5; j++) {
      const el = layers[8 + j];
      if (j >= nb || n < 1) { hide(el); continue; }
      const a = int(0, n - 1);
      el?.style.setProperty("--gc", pickOf(["#fff", "var(--q)", "#00F0FF", "#FF0033", "#0b0609"]));
      show(el, a, Math.min(n, a + int(1, 3)), 0, rand(0.6, 1));
    }
  };
  let timer = 0;
  const burst = (ms: number, level: GlitchLevel) => {
    const end = performance.now() + ms;
    const step = () => {
      if (performance.now() >= end) { calm(); schedule(); return; }
      frame(level);
      timer = window.setTimeout(step, Math.min(rand(35, 60), Math.max(16, end - performance.now())));
    };
    step();
  };
  // Yellow: a pause of 2–5 s, then 100–150 ms; red: 1–4 s, then 150–200 ms; all at random.
  const schedule = () => {
    const t = tier();
    if ((t !== "q2" && t !== "q3") || reducedMotion()) { timer = window.setTimeout(schedule, 5000); return; }
    const [lo, hi, dlo, dhi, level] = t === "q2" ? [2000, 5000, 100, 150, GLITCH_YELLOW] as const : [1000, 4000, 150, 200, GLITCH_RED] as const;
    timer = window.setTimeout(() => burst(rand(dlo, dhi), level), rand(lo, hi));
  };
  schedule();
  onCleanup(() => clearTimeout(timer));

  const barClass = () => ["ui-q-bar", tier(), p.pct == null && "is-none", resizing() && "is-resizing"].filter(Boolean).join(" ");
  return (
    <div class={["ui-quota", p.compact && "is-compact", p.muted && "is-muted"].filter(Boolean).join(" ")}>
      <div class="ui-q-row">
        <span class="ui-q-lb">{p.label}</span>
        <span ref={bar} class={barClass()} style={{ ...breath(), "--lw": `${(share() * 100).toFixed(3)}%`, "--dn": Math.max(1, moved()) }}>
          <span class="ui-q-glow" />
          <Index each={slots()}>{(k) => <i class={k() < (now() ?? 0) ? "on" : ""} style={{ "transition-delay": delay(k()) }} />}</Index>
          <span class="ui-q-scan" />
          <span class="ui-q-gx" ref={gx} style={{ display: "none" }}>
            <Show when={glitchy()}>
              <For each={LAYERS}>{(cls, j) => (
                <span class={`ui-q-ov ${cls}`} ref={(el) => { layers[j()] = el; }}>
                  <Index each={slots()}>{(k) => <i style={{ "--k": k() }} />}</Index>
                </span>
              )}</For>
            </Show>
          </span>
        </span>
        <span class={`ui-q-pc ${tier()}`}>{p.pct != null ? `${p.pct}%` : "--"}</span>
        <Show when={p.reset !== undefined}><span class="ui-q-rs" title={p.resetTitle}>{p.reset ? `↻ ${p.reset}` : ""}</span></Show>
      </div>
    </div>
  );
}
