import { For, Show, createEffect, createMemo, createSignal, on, onCleanup, onMount } from "solid-js";
import { onThemeApplied } from "../theme/engine";
import { wording } from "../lexicon/copy";
import { bandsOf, chartsOf, clock, colAbout, columnsPath, coverOf, eventText, figure, gapRuns, linePath, marksOf, newest, pointAt, pointsOf, timeTicks, whyNone, type Chart, type MarkKind, type Series } from "../health";
import type { View } from "../health-rpc";
import { Scale } from "../ui";

/** Height of one chart; the names at its left and the figures at its right are the grid's (health.css). */
const H = 40;
const R = 5;
const SHAPES: Record<MarkKind, string> = {
  trouble: `M0 ${-R}L${R} ${R - 1}H${-R}Z`, agents: `M${-R} 0a${R} ${R} 0 1 0 ${2 * R} 0a${R} ${R} 0 1 0 ${-2 * R} 0Z`, back: `M0 ${-R}L${R} 0L0 ${R}L${-R} 0Z`, start: `M-2 ${-R}H2V${R}H-2Z`,
};
/** What happened, by its shape; colour only helps. */
export const MarkShape = (p: { kind: MarkKind }) => <svg class={`hl-shape ${p.kind}`} width="12" height="12" viewBox="-6 -6 12 12" aria-hidden="true"><path d={SHAPES[p.kind]} /></svg>;

/**
 * Small charts one under the other on the same time axis. The node stands as
 * columns, this computer as a line over them; a time without data is hatched, a
 * known 0 is a line at the bottom. One tab stop: the cursor goes through all of
 * them (arrows, Page keys, Home, End; Esc takes it away), and the figures at the
 * right, a column for the node and one for this computer, are those at the cursor, or the latest.
 */
export function HealthCharts(p: { view: View; /** No fresh answer from Deck: the latest figures are old ones. */ late: boolean }) {
  let box!: HTMLDivElement;
  const [w, setW] = createSignal(0);
  const [slant, setSlant] = createSignal(0);
  onMount(() => {
    const read = () => { setW(box.clientWidth); setSlant(parseFloat(getComputedStyle(box).getPropertyValue("--slant-segment")) || 0); };
    read();
    const ro = new ResizeObserver(read);
    ro.observe(box);
    const off = onThemeApplied(read);
    onCleanup(() => { ro.disconnect(); off(); });
  });
  const t = () => wording.health;
  const charts = createMemo(() => chartsOf(p.view));
  const n = () => pointsOf(p.view);
  const whole = () => p.view.to - p.view.from;
  /** The cursor's time: it stays there while the charts move on. */
  const [cursor, setCursor] = createSignal<number | null>(null);
  const [byKey, setByKey] = createSignal(false);
  createEffect(on(() => [p.view.step, whole()].join(), () => setCursor(null), { defer: true }));
  const point = () => { const c = cursor(); return c === null || !n() ? null : Math.min(n() - 1, Math.max(0, Math.floor((c - p.view.from) / p.view.step))); };
  const go = (i: number | null) => setCursor(i === null ? null : p.view.from + (Math.min(n() - 1, Math.max(0, i)) + 0.5) * p.view.step);
  const x = (i: number) => ((i + 0.5) / Math.max(1, n())) * w();
  const onKey = (e: KeyboardEvent) => {
    if (e.altKey || e.ctrlKey || e.metaKey) return;
    const i = point() ?? n() - 1;
    if (e.key === "Escape") { if (cursor() !== null) { e.preventDefault(); e.stopPropagation(); setCursor(null); } return; }
    const to = { ArrowLeft: i - 1, ArrowRight: i + 1, ArrowDown: i - 1, ArrowUp: i + 1, PageDown: i - 10, PageUp: i + 10, Home: 0, End: n() - 1 }[e.key];
    if (to === undefined) return;
    e.preventDefault();
    setByKey(true);
    go(to);
  };

  const marks = createMemo(() => marksOf(p.view, w()));
  const atCursor = () => {
    const i = point();
    if (i === null) return [];
    const from = p.view.from + i * p.view.step, near = Math.max(p.view.step, (8 / Math.max(1, w())) * whole());
    return p.view.events.filter((e) => e.began < from + near && (e.ended ?? p.view.to) > from - near);
  };
  const value = (s: Series | null) => { const i = point(); return s ? (i === null ? newest(s) : s.v[i]) : null; };
  /** The time a figure stands for: a point is a stretch of it, so it may differ from the last reading above. */
  const during = (s: Series) => { let i = point() ?? s.v.length - 1; while (i > 0 && s.v[i] === null) i--; const from = p.view.from + i * p.view.step; return `${clock(from, whole())} – ${clock(from + p.view.step, whole())}`; };
  const why = (s: Series) => { const i = point(), c = coverOf(p.view, s.side); return i !== null && s.v.some((x) => x !== null) ? t().no.gap : whyNone(c, s.col === "mem_used_pm" ? "mem_avail_mib" : s.col === "swap_bs" ? "swap_in_bs" : s.col); };
  const say = () => {
    const i = point();
    if (i === null) return t().latest;
    const each = charts().flatMap((c) => [c.there, c.here].filter((s): s is Series => !!s).map((s) => `${t().charts[c.id]} ${t().side[s.side]} ${s.v[i] === null ? t().no.gap : figure(s.col, s.v[i])}`));
    return [clock(cursor()!, whole()), ...atCursor().map((e) => eventText(e)), ...each].join(", ");
  };

  /** Of a part of a whole also how much of it: the node and this computer stand side by side in every row. */
  const Figure = (q: { s: Series; here?: boolean; part: boolean }) => {
    // The latest figure of a side whose own data have not come (only the short report) is an old one too.
    const old = () => { const c = coverOf(p.view, q.s.side); return value(q.s) === null || (point() === null && (p.late || !c || c.stale || c.age_ms === null)); };
    return (
      <span class="hl-fig" classList={{ here: q.here }} title={value(q.s) === null ? why(q.s) : [during(q.s), colAbout(q.s.col)].filter(Boolean).join(": ")}>
        <span><b classList={{ none: old() }}>{figure(q.s.col, value(q.s))}</b></span>
        <Show when={q.part}><Scale size="compact" pct={old() ? null : value(q.s)! / 10} /></Show>
      </span>
    );
  };
  const Plot = (q: { c: Chart }) => {
    const col = () => q.c.there;
    const lead = () => q.c.there ?? q.c.here;
    return (
      <svg class="hl-plot" width={w()} height={H} aria-hidden="true">
        <For each={gapRuns(lead()?.v ?? Array(n()).fill(null))}>{([a, b]) => <rect class="hl-gap" x={(a / Math.max(1, n())) * w()} y="0" width={((b - a + 1) / Math.max(1, n())) * w()} height={H} />}</For>
        <Show when={col()?.peak}>{(v) => <path class="hl-peak" d={columnsPath(v(), q.c.top, w(), H, slant())} />}</Show>
        <Show when={col()}>{(s) => <path class="hl-cols" d={columnsPath(s().v, q.c.top, w(), H, slant())} />}</Show>
        <Show when={q.c.limit !== null && q.c.limit <= q.c.top}><line class="hl-limit" x1="0" x2={w()} y1={H - (q.c.limit! / q.c.top) * H} y2={H - (q.c.limit! / q.c.top) * H} /></Show>
        <Show when={q.c.here}>{(s) => <path class="hl-line" d={linePath(s().v, q.c.top, w(), H)} />}</Show>
      </svg>
    );
  };

  return (
    <div class="hl-charts">
      <svg class="hl-defs" aria-hidden="true"><defs><pattern id="hl-hatch" width="8" height="8" patternUnits="userSpaceOnUse" patternTransform="rotate(45)"><rect class="hl-hatch" width="1.5" height="8" /></pattern></defs></svg>
      <div class="hl-row hl-lane">
        <span class="micro">{t().events}</span>
        <div class="hl-marks">
          <For each={marks()}>{(m) => (
            <span class="hl-mark" style={{ left: `${m.x}px` }} title={m.list.slice(0, 8).map((e) => `${clock(e.began, whole())} ${eventText(e)}`).concat(m.list.length > 8 ? [`+ ${m.list.length - 8}`] : []).join("\n")}>
              <MarkShape kind={m.kind} /><Show when={m.list.length > 1}><small>{m.list.length}</small></Show>
            </span>
          )}</For>
        </div>
        <div class="hl-figs hl-figs-hd">
          <span class="micro hl-when">{point() === null ? t().latest : clock(cursor()!, whole())}</span>
          <small><i class="hl-key col" aria-hidden="true" />{t().side.node}</small><small class="here"><i class="hl-key line" aria-hidden="true" />{t().side.desk}</small>
        </div>
      </div>
      <For each={charts().map((c) => c.id)}>{(id, i) => {
        const c = () => charts()[i()];
        return (
          <div class="hl-row">
            <span class="hl-name" title={t().chartHint[id]}><b>{t().charts[id]}</b><small>{figure(c().col, c().top)}</small></span>
            <Plot c={c()} />
            <div class="hl-figs"><Show when={c().there}>{(s) => <Figure s={s()} part={s().col.endsWith("_pm")} />}</Show><Show when={c().here}>{(s) => <Figure s={s()} here part={s().col.endsWith("_pm")} />}</Show><Show when={c().id === "trip"}><small class="here">{t().rtt}</small></Show></div>
          </div>
        );
      }}</For>
      <div class="hl-row hl-axis">
        <span />
        <div class="hl-ticks"><For each={timeTicks(p.view.from, p.view.to, w())}>{(k) => <span class="micro" style={{ left: `${((k.at - p.view.from) / whole()) * w()}px` }}>{k.label}</span>}</For></div>
        <span />
      </div>
      <div class="hl-over" ref={box} role="slider" tabindex="0" aria-label={t().cursor} aria-valuemin={0} aria-valuemax={Math.max(0, n() - 1)} aria-valuenow={point() ?? Math.max(0, n() - 1)} aria-valuetext={say()}
        onPointerMove={(e) => { setByKey(false); go(pointAt(e.offsetX, w(), n())); }} onPointerLeave={() => { if (!byKey()) setCursor(null); }} onBlur={() => { if (byKey()) setCursor(null); }} onKeyDown={onKey}>
        <svg width={w()} height="100%" aria-hidden="true">
          <For each={bandsOf(p.view, w())}>{([a, b]) => <rect class="hl-band" x={a} y="0" width={b} height="100%" />}</For>
          <For each={marks()}>{(m) => <line class={`hl-at ${m.kind}`} x1={m.x} x2={m.x} y1="0" y2="100%" />}</For>
          <For each={timeTicks(p.view.from, p.view.to, w())}>{(k) => <line class="hl-tick" x1={((k.at - p.view.from) / whole()) * w()} x2={((k.at - p.view.from) / whole()) * w()} y1="0" y2="100%" />}</For>
          <Show when={point() !== null}><line class="hl-cursor" x1={x(point()!)} x2={x(point()!)} y1="0" y2="100%" /></Show>
        </svg>
      </div>
    </div>
  );
}
