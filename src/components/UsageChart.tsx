import { For, Index, Show, createEffect, createMemo, createSignal, on, onCleanup, onMount } from "solid-js";
import { onThemeApplied } from "../theme/engine";
import { wording } from "../lexicon/copy";
import { METRICS, atLeast, axisLabel, axisOf, blocksLit, columnLabel, exact, figure, restText, tickLabel, valueOf, type Column, type Metric } from "../telemetry";

/** Room for the axis, a callout in one line above the plot and the days below. */
const PAD = { left: 56, right: 16, top: 24, bottom: 29 };
/** A block and the gap under it, px. */
const PITCH = 9, GAP = 2;
/** How far the callout stands from its column: as far as there is room, `near` at least. */
const REACH = { far: 54, near: 24 };

/**
 * The spend over time, one column a day or a week. A column is made of whole
 * blocks up to the top of the axis, the lit ones for its value, the mark at the
 * exact height. One tab stop; the arrows walk the columns, Esc closes the callout.
 */
export function UsageChart(p: { columns: readonly Column[]; metric: Metric; week: boolean; /** Whose calls no column has. */ missing: string | null }) {
  let box!: HTMLDivElement;
  const [size, setSize] = createSignal({ w: 0, h: 0 });
  /** By the theme: brushed blocks, or cut ones with their slant (0: straight). */
  const [look, setLook] = createSignal({ brush: false, slant: 0 });
  onMount(() => {
    const read = () => {
      const s = getComputedStyle(box);
      setLook({ brush: s.getPropertyValue("--mask-segment").trim() !== "none", slant: 3 * parseFloat(s.getPropertyValue("--slant-segment")) || 0 });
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
  const shape = (n: number) => (look().brush ? {} : { "clip-path": blockPath(n) });
  const lit = (c: Column) => blocksLit(c.value, axis().top, blocks());

  const figureOf = (c: Column) => atLeast(exact(p.metric, c.value), c.gap);
  const facts = (c: Column): string => {
    if (c.noData) return wording.telemetry.noData;
    return p.metric === "calls" ? wording.telemetry.calls(c.value, figureOf(c)) : figureOf(c);
  };
  /** The other figures of the same time. */
  const beside = (c: Column): [name: string, text: string][] => {
    const names = { ...wording.telemetry.metrics, usd: wording.telemetry.heads.estimate };
    return c.noData ? [] : METRICS.filter((m) => m !== p.metric).map((m) => [names[m], atLeast(figure(m, valueOf(c.sum, m)), c.gaps[m])]);
  };
  /** The part no call accounts for. */
  const rest = (c: Column) => { const t = restText(c.sum, p.metric); return t && `${t} ${wording.telemetry.unlisted}`; };
  const say = (c: Column) => [columnLabel(c), facts(c), ...beside(c).map((x) => x.join(" ")), rest(c), p.missing].filter(Boolean).join(" · ");

  const els: HTMLElement[] = [];
  const onKey = (e: KeyboardEvent, i: number) => {
    if (e.altKey || e.ctrlKey || e.metaKey) return;
    if (e.key === "Escape") { if (active() !== null) { e.preventDefault(); e.stopPropagation(); setActive(null); } return; }
    const to = { ArrowLeft: i - 1, ArrowRight: i + 1, Home: 0, End: p.columns.length - 1 }[e.key];
    if (to === undefined) return;
    e.preventDefault();
    els[Math.min(p.columns.length - 1, Math.max(0, to))]?.focus();
  };

  /** The callout's box as it is drawn in full: its figures decide how wide it is. */
  let call: HTMLDivElement | undefined;
  const [full, setFull] = createSignal({ w: 0, h: 0 }, { equals: (a, b) => a.w === b.w && a.h === b.h });
  createEffect(() => {
    const i = active();
    void [p.columns, p.metric, p.missing, size(), look()];
    if (i === null || !call) return;
    call.classList.remove("is-line");
    setFull({ w: call.offsetWidth, h: call.offsetHeight });
    call.classList.toggle("is-line", !callout()?.at);
  });
  /**
   * Where the callout stands and the line to its mark: right of the column, left of it near the edge, and never past the
   * plot, where the axis and the days are. No room for it there: one line above the plot (`at` null).
   */
  const callout = createMemo(() => {
    const i = active(), c = i === null ? undefined : p.columns[i];
    if (i === null || !c || !size().w) return null;
    const mark = PAD.top + high() - y(c.value ?? 0);
    const { w, h } = full(), end = left(i) + wide();
    const rooms = { right: size().w - PAD.right - end - w, left: left(i) - PAD.left - w };
    const right = rooms.right >= REACH.far || rooms.right >= rooms.left, reach = Math.min(REACH.far, right ? rooms.right : rooms.left);
    if (reach < REACH.near || h > high()) return { c, at: null };
    const x = right ? end + reach : left(i) - reach - w;
    const top = Math.max(PAD.top, Math.min(PAD.top + high() - h, mark - 18));
    const from = right ? end : left(i), to = right ? x : x + w, d = right ? 1 : -1, bend = top + 16;
    return { c, at: { x, top, line: `${from},${mark} ${from + d * 8},${mark} ${from + d * (reach - 6)},${bend} ${to},${bend}` } };
  });

  return (
    <div class="uc" classList={{ stroke: look().brush }} ref={box} role="group" aria-label={wording.telemetry.chart} onPointerLeave={() => setActive(null)}>
      <For each={axis().ticks}>{(t) => (
        <div class="uc-line" style={{ top: `${PAD.top + high() - y(t)}px` }}><Show when={p.columns.length}><span>{axisLabel(p.metric, t, axis().top)}</span></Show></div>
      )}</For>
      <Index each={p.columns}>{(col, i) => (
        <div class="uc-col" classList={{ on: active() === i, none: col().noData }} ref={(el) => { els[i] = el; }} role="img" aria-label={say(col())} tabindex={stop() === i ? 0 : -1}
          style={{ left: `${PAD.left + step() * i}px`, width: `${step()}px`, top: `${PAD.top}px`, height: `${high()}px`, "--uc-in": `${(step() - wide()) / 2}px` }}
          onPointerEnter={() => setActive(i)} onFocus={() => { setStop(i); setActive(i); }} onBlur={() => setActive(null)} onKeyDown={(e) => onKey(e, i)}>
          <span class="uc-empty" style={shape(blocks())} />
          <Show when={!col().noData && col().value}>
            <span class="uc-fill" style={{ height: `${lit(col()) * PITCH}px`, ...shape(lit(col())) }} />
            <span class="uc-mark" style={{ bottom: `${y(col().value ?? 0)}px` }} />
          </Show>
          <Show when={i % every() === 0}><span class="uc-day"><span>{tickLabel(col(), p.week)}</span></span></Show>
        </div>
      )}</Index>
      <Show when={callout()}>{(o) => (
        <>
          <Show when={o().at}>{(at) => <svg class="uc-lead" aria-hidden="true"><polyline points={at().line} /></svg>}</Show>
          <div class="uc-call ui-pop" classList={{ "is-line": !o().at }} ref={(el) => { call = el; }} aria-hidden="true" style={{ left: `${o().at?.x ?? PAD.left}px`, top: `${o().at?.top ?? 0}px`, "max-width": o().at ? undefined : `${plot().w}px` }}>
            <span>{columnLabel(o().c)}</span><b>{facts(o().c)}</b>
            <Show when={!o().c.noData}><span class="uc-more"><For each={beside(o().c)}>{([name, text]) => <span><small>{name}</small>{text}</span>}</For></span></Show>
            <Show when={rest(o().c)}>{(r) => <small>{r()}</small>}</Show><Show when={p.missing}><small>{p.missing}</small></Show>
          </div>
        </>
      )}</Show>
    </div>
  );
}
