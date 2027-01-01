import { For, Index, Show, createEffect, createMemo, createSignal, on, onCleanup, onMount } from "solid-js";
import { fillDelay, glitchFrame, GLITCH_RED, GLITCH_YELLOW, litSegments, litShare, readTokens, segmentWidth } from "./quota";
import { createQuotaGeometry } from "./quotaGeometry";
import { effectOn, onThemeApplied, reducedMotion } from "../theme/engine";
import { Icon } from "./Icon";
import { whileOn, windowClock } from "../theme/fx";

/** Usage colour: cyan to 39 %, green to 69 %, yellow to 89 %, red from 90 %. */
export const quotaTier = (pct: number) => (pct >= 90 ? "q3" : pct >= 70 ? "q2" : pct >= 40 ? "q1" : "q0");

/** Per bar (its `id`): the last figure shown. A card is rebuilt when new figures arrive, so this
 *  lets the bar move from the old figure to the new one instead of jumping. */
const quotaState = new Map<string, { pct: number | null }>();
const rand = (lo: number, hi: number) => lo + Math.random() * (hi - lo);
/** The fill moves within this long; then the bar forgets where it came from. */
const FILL_MS = 400;
/** The whole fill move, one segment after another. */
const SWEEP_MS = 150;

export interface QuotaBarProps {
  /** Keeps the last figure across rebuilds: one id per account and window. */
  id: string;
  label: string;
  /** 0..100; null when there is no figure (not the same as 0 %). */
  pct: number | null;
  /** What stands for a figure there is not ("--"). */
  none?: string;
  /** The time to reset, in its own column right of the figure; "" keeps the column empty. */
  reset?: string;
  resetTitle?: string;
  /** The folded block's small bar: label and figure above, square segments below, effects scaled down. */
  compact?: boolean;
  /** A signed-out identity: the figure is set smaller. */
  muted?: boolean;
}

/** One usage bar: label, segmented bar, figure (and reset time). The number of segments follows
 *  the bar's own width; the fill lights whole segments only, also while it moves.
 *  A bar whose figure stands is a still picture: no animation, no timer (#246). */
export function QuotaBar(p: QuotaBarProps) {
  // Glitch offsets in px scale with the bar; the CSS scales glow and scan.
  const amp = p.compact ? 0.5 : 1;
  const st = quotaState.get(p.id) ?? { pct: 0 };
  quotaState.set(p.id, st);
  const tier = () => quotaTier(p.pct ?? 0);

  // ---- geometry: the bar's own width, measured; tokens from the theme (read off the bar) ----
  let bar!: HTMLSpanElement;
  const geo = createQuotaGeometry(() => readTokens(getComputedStyle(bar)), windowClock);
  const { width, count, resizing, gap } = geo;
  const slots = createMemo(() => Array.from({ length: count() }, (_, k) => k));
  const lit = (pct: number | null) => litSegments(pct, count());
  onMount(() => {
    geo.measure(bar.getBoundingClientRect().width);
    const ro = new ResizeObserver((es) => { for (const e of es) geo.measure(e.contentRect.width); });
    ro.observe(bar);
    // Another theme may give other segment sizes at the same width: read them again (the
    // observer would not fire). The engine has rewritten its <style> when this is called.
    const off = onThemeApplied(() => geo.measure(bar.getBoundingClientRect().width));
    onCleanup(() => { ro.disconnect(); off(); geo.dispose(); });
  });

  // ---- fill: start from what was shown last and move to the new figure on the next frame ----
  const [shown, setShown] = createSignal(st.pct);
  const [from, setFrom] = createSignal(st.pct);
  let settle = 0;
  createEffect(on(() => p.pct, (v) => {
    const raf = requestAnimationFrame(() => {
      if (v !== st.pct && effectOn("glitch") && glitchy()) setHit(true);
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
  // 150 ms (each segment switches at once at its turn: no fade, no partial segment). A resize,
  // a new geometry or reduced motion switches them all at once.
  const moved = () => { const a = lit(from()) ?? 0, b = now() ?? 0; return resizing() || reducedMotion() ? 0 : Math.abs(b - a); };
  const delay = (k: number) => (moved() ? `${fillDelay(k, lit(from()) ?? 0, now() ?? 0, SWEEP_MS)}ms` : "0ms");
  // Glitch (yellow and red only, while the theme's glitch effect is on): one burst when a new figure
  // arrives, never at rest. Frame by frame, 35–60 ms, hard cuts, no easing (glitchFrame in
  // ./quota.ts). Every layer is a row of real segments laid out like the bar (no tiled pattern, no
  // clip): a layer shows a run of whole segments [--a, --z) and moves by whole segments, so no frame
  // shows a part of one. The layers are there for the burst only; when it ends, or the effect goes
  // off (theme, reduced motion, a calmer tier), they and the timers are gone.
  const [hit, setHit] = createSignal(false);
  const layers: HTMLSpanElement[] = [];
  const LAYERS = ["ui-q-red", "ui-q-cyan", ...Array(6).fill("ui-q-tear"), ...Array(5).fill("ui-q-blk")];
  const glitchy = () => tier() === "q2" || tier() === "q3";
  const bursting = createMemo(() => hit() && effectOn("glitch") && glitchy());
  const frame = () => {
    const pitch = segmentWidth(width(), count(), gap()) + gap();
    glitchFrame(now() ?? 0, tier() === "q2" ? GLITCH_YELLOW : GLITCH_RED, amp).forEach((l, j) => {
      const el = layers[j];
      if (!el) return;
      if (!l) { el.style.opacity = "0"; return; }
      if (l.gc) el.style.setProperty("--gc", l.gc);
      el.style.setProperty("--a", String(l.a));
      el.style.setProperty("--z", String(l.z));
      el.style.transform = `translateX(${(l.shift * pitch).toFixed(3)}px)`;
      el.style.opacity = l.opacity.toFixed(2);
    });
  };
  whileOn(bursting, (t) => {
    // Yellow: 100–150 ms; red: 150–200 ms.
    const end = performance.now() + (tier() === "q2" ? rand(100, 150) : rand(150, 200));
    const step = () => {
      const left = end - performance.now();
      if (left <= 0) { setHit(false); return; }
      frame();
      t.later(step, Math.min(rand(35, 60), Math.max(16, left)));
    };
    step();
    return () => setHit(false);
  });

  const barClass = () => ["ui-q-bar ui-scale", tier(), p.pct == null && "is-none", resizing() && "is-resizing"].filter(Boolean).join(" ");
  return (
    <div class={["ui-quota", p.compact && "is-compact", p.muted && "is-muted"].filter(Boolean).join(" ")}>
      <div class="ui-q-row">
        <span class="ui-q-lb">{p.label}</span>
        <span ref={bar} class={barClass()} style={{ "--lw": `${(share() * 100).toFixed(3)}%`, "--dn": Math.max(1, moved()) }}>
          <span class="ui-q-glow" />
          <Index each={slots()}>{(k) => <i class={k() < (now() ?? 0) ? "on" : ""} style={{ "transition-delay": delay(k()) }} />}</Index>
          <span class="ui-q-scan" />
          <Show when={bursting()}>
            <span class="ui-q-gx">
              <For each={LAYERS}>{(cls, j) => (
                <span class={`ui-q-ov ${cls}`} ref={(el) => { layers[j()] = el; }}>
                  <Index each={slots()}>{(k) => <i style={{ "--k": k() }} />}</Index>
                </span>
              )}</For>
            </span>
          </Show>
        </span>
        <span class={p.pct != null ? `ui-q-pc ${tier()}` : "ui-q-pc is-none"}>{p.pct != null ? `${p.pct}%` : p.none ?? "--"}</span>
        <Show when={p.reset !== undefined}><span class="ui-q-rs" title={p.resetTitle}><Show when={p.reset}><Icon name="action.refresh" /> {p.reset}</Show></span></Show>
      </div>
    </div>
  );
}
