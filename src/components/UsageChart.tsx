import { For, Index, Show, createEffect, createMemo, createSignal, on, onCleanup, onMount } from "solid-js";
import { onThemeApplied } from "../theme/engine";
import { wording } from "../lexicon/copy";
import { atLeast, axisLabel, axisOf, blocksLit, columnLabel, count, exact, restText, tickLabel, type Column, type Metric } from "../telemetry";

/** Room for the axis, the callout above the highest column and the days below. */
const PAD = { left: 62, right: 28, top: 36, bottom: 40 };
/** A block and the gap under it, px. */
const PITCH = 9, GAP = 2;
const CALLOUT = { width: 240, height: 70, reach: 90 };

type Look = "slant" | "stroke" | "plain";

/**
 * The spend over time, one column a day or a week. A column is made of whole
 * blocks up to the top of the axis, the lit ones for its value, the mark at the
 * exact height. One tab stop; the arrows walk the columns, Esc closes the callout.
 */
export function UsageChart(p: { columns: readonly Column[]; metric: Metric; week: boolean; /** Whose calls no column has. */ missing: string | null }) {
  let box!: HTMLDivElement;
  const [size, setSize] = createSignal({ w: 0, h: 0 });
  /** By the theme: slanted blocks, brushed ones, or a plain column. */
  const [look, setLook] = createSignal<{ kind: Look; slant: number }>({ kind: "plain", slant: 0 });
  onMount(() => {
    const read = () => {
      const s = getComputedStyle(box), slant = parseFloat(s.getPropertyValue("--slant-segment")) || 0;
      setLook({ kind: slant > 0 ? "slant" : s.getPropertyValue("--mask-segment").trim() !== "none" ? "stroke" : "plain", slant: slant * 3 });
      setSize({ w: box.clientWidth, h: box.clientHeight });
    };
    read();
    const ro = new ResizeObserver(read);
    ro.observe(box);
    const off = onThemeApplied(read);
    onCleanup(() => { ro.disconnect(); off(); });
  });

  const [active, setActive] = createSignal<number | null>(null);
  const [stop, setStop] = createSignal(0);
  // Every reply makes new columns; only another period makes other ones.
  const period = createMemo(() => p.columns.map((c) => c.from).join());
  createEffect(on(period, () => { setActive(null); setStop((s) => Math.min(s, Math.max(0, p.columns.length - 1))); }, { defer: true }));

  const axis = createMemo(() => axisOf(p.metric, Math.max(0, ...p.columns.map((c) => c.value ?? 0))));
  const plot = () => ({ w: Math.max(0, size().w - PAD.left - PAD.right), h: Math.max(0, size().h - PAD.top - PAD.bottom) });
  const blocks = () => Math.max(1, Math.floor(plot().h / PITCH));
  /** The plot in whole blocks: its lines and the marks stand on the same scale. */
  const high = () => blocks() * PITCH;
  const y = (v: number) => (v / axis().top) * high();
  const step = () => plot().w / Math.max(1, p.columns.length);
  const wide = () => Math.max(2, Math.min(100, step() * (p.columns.length > 14 ? 0.72 : 0.54)));
  const left = (i: number) => PAD.left + step() * i + (step() - wide()) / 2;
  /** Every n-th day is named, so that names never meet. */
  const every = () => Math.max(1, Math.ceil((p.week ? 58 : 62) / Math.max(1, step())));
  /** `n` blocks from the bottom as one outline. */
  const blockPath = (n: number) => {
    const w = wide(), s = Math.min(look().slant, w / 3), out: string[] = [];
    for (let k = 0; k < n; k++) { const b = n * PITCH - k * PITCH, t = b - PITCH + GAP; out.push(`M${s} ${t}H${w}L${w - s} ${b}H0Z`); }
    return `path("${out.join("") || "M0 0Z"}")`;
  };
  const shape = (n: number) => (look().kind === "slant" ? { "clip-path": blockPath(n) } : {});
  const lit = (c: Column) => blocksLit(c.value, axis().top, blocks());
  const fillHeight = (c: Column) => (look().kind === "plain" ? Math.max(c.value ? 2 : 0, y(c.value ?? 0)) : lit(c) * PITCH);

  const figureOf = (c: Column) => atLeast(exact(p.metric, c.value), c.gap);
  const facts = (c: Column): string => {
    if (c.noData) return wording.telemetry.noData;
    const calls = wording.telemetry.calls(c.sum.calls, atLeast(count(c.sum.calls), c.callsGap));
    return p.metric === "calls" ? wording.telemetry.calls(c.value, figureOf(c)) : `${figureOf(c)} · ${calls}`;
  };
  /** The part no call accounts for. */
  const rest = (c: Column) => { const t = restText(c.sum, p.metric); return t && `${t} ${wording.telemetry.unlisted}`; };
  const say = (c: Column) => [columnLabel(c), facts(c), rest(c), p.missing].filter(Boolean).join(" · ");

  const els: HTMLElement[] = [];
  const onKey = (e: KeyboardEvent, i: number) => {
    if (e.altKey || e.ctrlKey || e.metaKey) return;
    if (e.key === "Escape") { if (active() !== null) { e.preventDefault(); e.stopPropagation(); setActive(null); } return; }
    const to = { ArrowLeft: i - 1, ArrowRight: i + 1, Home: 0, End: p.columns.length - 1 }[e.key];
    if (to === undefined) return;
    e.preventDefault();
    els[Math.min(p.columns.length - 1, Math.max(0, to))]?.focus();
  };

  /** Where the callout stands and the line to its mark: right of the column, left of it near the edge. */
  const callout = createMemo(() => {
    const i = active(), c = i === null ? undefined : p.columns[i];
    if (i === null || !c || !size().w) return null;
    const mark = PAD.top + high() - y(c.noData ? 0 : c.value ?? 0);
    const right = left(i) + wide() + CALLOUT.reach + CALLOUT.width <= size().w;
    const x = right ? left(i) + wide() + CALLOUT.reach : Math.max(0, left(i) - CALLOUT.reach - CALLOUT.width);
    const top = Math.max(0, Math.min(size().h - CALLOUT.height, mark - 38));
    const from = right ? left(i) + wide() : left(i), to = right ? x : x + CALLOUT.width, d = right ? 1 : -1, bend = top + 18;
    return { c, x, top, line: `${from},${mark} ${from + d * 30},${mark} ${from + d * 50},${bend} ${to},${bend}` };
  });

  return (
    <div class={`uc ${look().kind}`} ref={box} role="group" aria-label={wording.telemetry.chart} onPointerLeave={() => setActive(null)}>
      <For each={axis().ticks}>{(t) => (
        <div class="uc-line" style={{ top: `${PAD.top + high() - y(t)}px` }}><Show when={p.columns.length}><span>{axisLabel(p.metric, t, axis().top)}</span></Show></div>
      )}</For>
      <Index each={p.columns}>{(col, i) => (
        <div class="uc-col" classList={{ on: active() === i, none: col().noData }} ref={(el) => { els[i] = el; }} role="img" aria-label={say(col())} tabindex={stop() === i ? 0 : -1}
          style={{ left: `${PAD.left + step() * i}px`, width: `${step()}px`, top: `${PAD.top}px`, height: `${high()}px`, "--uc-in": `${(step() - wide()) / 2}px` }}
          onPointerEnter={() => setActive(i)} onFocus={() => { setStop(i); setActive(i); }} onBlur={() => setActive(null)} onKeyDown={(e) => onKey(e, i)}>
          <span class="uc-empty" style={shape(blocks())} />
          <Show when={!col().noData && col().value}>
            <span class="uc-fill" style={{ height: `${fillHeight(col())}px`, ...shape(lit(col())) }} />
            <span class="uc-mark" style={{ bottom: `${y(col().value ?? 0)}px` }} />
          </Show>
          <Show when={i % every() === 0}><span class="uc-day">{tickLabel(col(), p.week)}</span></Show>
        </div>
      )}</Index>
      <Show when={callout()}>{(o) => (
        <>
          <svg class="uc-lead" aria-hidden="true"><polyline points={o().line} /></svg>
          <div class="uc-call ui-pop" aria-hidden="true" style={{ left: `${o().x}px`, top: `${o().top}px`, width: `${CALLOUT.width}px`, "min-height": `${CALLOUT.height}px` }}>
            <span>{columnLabel(o().c)}</span><b>{facts(o().c)}</b><Show when={rest(o().c)}>{(r) => <small>{r()}</small>}</Show><Show when={p.missing}><small>{p.missing}</small></Show>
          </div>
        </>
      )}</Show>
    </div>
  );
}
