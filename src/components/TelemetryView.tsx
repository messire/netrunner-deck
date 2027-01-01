import { For, Show, createEffect, createMemo, createSignal, on, onCleanup, type JSX } from "solid-js";
import { inTauri, invoke } from "../tauri";
import { api } from "../api";
import { Rows } from "../rows";
import { labelOf, type ServerView } from "../servers";
import { wording } from "../lexicon/copy";
import { lexicon } from "../lexicon";
import { type IconKey } from "../theme/icons";
import { Button, createTip, focusSoon, FoldIcon, Icon, IconButton, listenOutsidePress, Notice, Region, RegionTitle, Row as Choice, ShareBar, Tag } from "../ui";
import {
  LEVELS, MAX_DAYS, METRICS, SLICES, UNKNOWN, addCell, atLeast, averageMs, botOf, buildView, count, coverOf, dateLabel, dayOf, daysIn, duration, edgesOf, emptySum, figure, lastDays, lineLabels, nodeNames, notesOf, notesText, overheadOf, periodLabel, rowLabels, shareText, shares,
  shifted, tokens, tokensPerCall, unitFor, usd, validPeriod, valueOf, whereOf, type Label, type Level, type Line, type Metric, type Period, type Row, type Slice, type Sum,
} from "../telemetry";
import { botFacts, botLineText, botLines, botSum, type BotLine, type BotSum } from "../telemetryBot";
import { MAX_LINES, createUsage, type Asked, type Transport } from "../telemetryLoad";
import type { UsageWhere } from "../usage-rpc";
import { RANGE_IDS, type Range } from "../health";
import HealthView from "./HealthView";
import TelemetryWaste from "./TelemetryWaste";
import { UsageChart } from "./UsageChart";
import "../telemetry.css";

/** A row of the table: a group, a line of its detail, or what stands below the lines. */
type Item =
  | { id: string; depth: number; kind: "row"; row: Row; label: Label }
  | { id: string; depth: number; kind: "line"; line: Line; label: Label; where: UsageWhere; share: number | null }
  | { id: string; depth: number; kind: "foot"; path: string; busy: boolean; error: string | null; more: boolean; none: boolean }
  | { id: string; depth: number; kind: "about"; row: Row }
  /** What a bot's runs were for: the summary, a line for each cause and outcome, the calls of no run. */
  | { id: string; depth: number; kind: "bot"; path: string; sum: BotSum; cover: ReturnType<typeof coverOf> }
  | { id: string; depth: number; kind: "part"; text: string }
  | { id: string; depth: number; kind: "cause"; name: string; note: string; sum: Sum; share: number | null };

/** Through the Rust side (src-tauri/src/usage.rs). */
const overTauri: Transport = {
  call: (server, method, params, ticket) => invoke("usage_call", { server, method, params, ticket }),
  cancel: (ticket) => void invoke("usage_cancel", { ticket }).catch(() => {}),
};
/** An older deck-server does not know the method. */
const tooOld = (e: string) => /unknown variant|unknown (?:\w+ )?method|not a deck machine method/i.test(e);

/** The last choice, for the next time this is opened (per viewer: nothing breaks without it). */
function kept<T extends string>(key: string, known: (v: string) => v is T): T | null {
  try { const v = localStorage.getItem(key); return v !== null && known(v) ? v : null; } catch { return null; }
}
const keep = (key: string, v: string) => { try { localStorage.setItem(key, v); } catch { /* per-viewer convenience */ } };
/** What the groups are, as a picture beside the word. */
const MARK: Record<Slice, IconKey> = { nodes: "nav.nodes", identities: "nav.identities", providers: "nav.providers", models: "nav.models", consumers: "nav.consumers", sources: "nav.sources" };
/** Days up to today that both views have. */
const SAME: Partial<Record<Range, number>> = { "24h": 1, "7d": 7 };

/** TELEMETRY: what the model calls of the nodes cost, or System Health (#169). Only the open one asks. */
export default function TelemetryView(p: { servers: ServerView[]; /** An agent's chat by its node and pane, when Deck has it. */ chatName: (server: string, pane: string) => string | null }) {
  const [what, setWhatRaw] = createSignal<"usage" | "health">(kept("deck.telemetry.view", (v): v is "health" => v === "health") ?? "usage");
  const setWhat = (v: "usage" | "health") => { setWhatRaw(v); keep("deck.telemetry.view", v); };
  const [node, setNodeRaw] = createSignal<string | null>(kept("deck.health.node", (v): v is string => !!v));
  const setNode = (id: string) => { setNodeRaw(id); keep("deck.health.node", id); };
  const [period, setPeriodRaw] = createSignal<Period>(lastDays(7));
  const [range, setRangeRaw] = createSignal<Range>(kept("deck.health.range", (v): v is Range => RANGE_IDS.includes(v as Range)) ?? "1h");
  const putRange = (r: Range) => { setRangeRaw(r); keep("deck.health.range", r); };
  // A period picked in one view is the other's too, where it has the same.
  const setRange = (r: Range) => { putRange(r); if (SAME[r]) setPeriodRaw(lastDays(SAME[r])); };
  const setPeriod = (at: Period) => { setPeriodRaw(at); const r = RANGE_IDS.find((id) => SAME[id] === daysIn(at)); if (r && at.to === dayOf(new Date())) putRange(r); };
  const Tabs = () => (
    <div class="hs-mode ui-seg" role="group" aria-label={wording.health.viewsLabel}>
      <For each={["usage", "health"] as const}>{(v) => <button type="button" class={what() === v ? "on" : ""} data-view={v} aria-current={what() === v ? "true" : undefined} onClick={() => setWhat(v)}>{wording.health.views[v]}</button>}</For>
    </div>
  );
  let tabs: HTMLDivElement | undefined;
  // The switch is pressed in one view and stands in the other: the keyboard stays on it.
  createEffect(on(what, (v) => { focusSoon(() => tabs?.querySelector<HTMLElement>(`[data-view=${v}]`) ?? null); }, { defer: true }));
  return (
    <div class="tm-screen" ref={tabs}>
      <Show when={what() === "health"} fallback={<UsageReport servers={p.servers} tabs={<Tabs />} period={period} setPeriod={setPeriod} />}>
        <HealthView servers={p.servers} tabs={<Tabs />} node={node()} onNode={setNode} range={range()} onRange={setRange} chatName={p.chatName} />
      </Show>
    </div>
  );
}

function UsageReport(p: { servers: ServerView[]; tabs: JSX.Element; period: () => Period; setPeriod: (at: Period) => void }) {
  const period = () => p.period(), setPeriod = (at: Period) => p.setPeriod(at);
  const [metric, setMetric] = createSignal<Metric>("tokens");
  const [slice, setSlice] = createSignal<Slice>("nodes");
  const [rev, setRev] = createSignal(0);
  const usage = createUsage(overTauri, () => setRev((n) => n + 1));
  onCleanup(usage.stop);

  // A stock Herdr has no calls of Deck's: nothing is missing without it.
  const nodes = createMemo((): Asked[] => p.servers.filter((s) => s.kind === "deck-server").map((s) => ({ id: s.id, name: labelOf(s), down: s.status.state === "offline" ? s.status.error ?? "offline" : null })),
    [], { equals: (a: Asked[], b: Asked[]) => JSON.stringify(a) === JSON.stringify(b) });
  createEffect(on([period, nodes], ([at, who]) => usage.load(edgesOf(at), who)));
  const again = () => usage.load(edgesOf(period()), nodes(), true);
  createEffect(on([metric, slice], ([m]) => usage.closeDetail(m), { defer: true }));
  // What all bots did is asked for only while the groups are the consumers.
  createEffect(on(slice, (s) => usage.watchBots(s === "consumers")));

  const shown = createMemo(() => { rev(); return usage.shown(); }, undefined, { equals: false });
  const stale = () => { rev(); return usage.stale(); };
  const busy = () => { rev(); return usage.waiting(); };
  const view = createMemo(() => { const s = shown(); return s && nodes().length ? buildView(s.edges, s.replies, slice(), metric()) : null; });
  /** Nothing to draw yet, or nobody answered. */
  const loading = () => !!nodes().length && (!view() || (!view()!.answered && !view()!.missing.length));
  const failed = () => { const v = view(); return !!v && !v.answered && !!v.missing.length && !v.waiting.length; };
  const missing = () => { const v = view(); return v?.missing.length ? wording.telemetry.notIncluded(v.missing.map((m) => m.name).join(", ")) : null; };
  const notes = createMemo(() => notesOf(shown()?.replies ?? []));
  const cover = () => notesText(notes(), metric());
  /** Nothing was spent, or no node has anything of the period; unless something is still to be read. */
  const none = () => { const v = view(); return !!v?.answered && !busy() && !v.value && (!v.gap || (!v.missing.length && !notes().importing.length && v.columns.every((c) => c.noData))); };
  /** The bounds of what is on screen, as words. */
  const periodText = () => { const e = shown()?.edges; return e ? periodLabel({ from: dayOf(new Date(e[0])), to: dayOf(new Date(e[e.length - 1] - 1)) }) : periodLabel(period()); };
  const nodeLabel = createMemo(() => nodeNames(shown()?.replies ?? []));
  const week = () => { const e = shown()?.edges; return !!e && e.length > 2 && e[1] - e[0] > 2 * 86_400_000; };
  /** Of what is on screen, which may be the period before. */
  const days = () => { const e = shown()?.edges; return e ? daysIn({ from: dayOf(new Date(e[0])), to: dayOf(new Date(e[e.length - 1] - 1)) }) : daysIn(period()); };

  // ---- names --------------------------------------------------------------------------------------
  const reason = (e: string) => (tooOld(e) ? wording.telemetry.reasons.old : /offline|not reachable|not connected|no answer/i.test(e) ? wording.telemetry.reasons.offline : wording.telemetry.reasons.failed);
  /** The whole name and id of what has one, and the copy: by the pointer and by the keyboard. */
  const tip = createTip<string>();
  const [copied, setCopied] = createSignal<string | null>(null);
  let forget: number | undefined;
  onCleanup(() => clearTimeout(forget));
  const copy = (row: string, id: string) => void api.clipboardWriteText(id).then(() => { setCopied(row); clearTimeout(forget); forget = window.setTimeout(() => setCopied(null), 1500); }, () => {});

  // ---- the table ------------------------------------------------------------------------------------
  interface Col { head: string; value: (s: Sum, gap: boolean) => string; title?: (s: Sum) => string; main?: boolean }
  const unit = createMemo(() => unitFor(view()?.value ?? null));
  const token = (k: "in" | "out" | "cr" | "cw") => ({ value: (s: Sum) => tokens(s[k], unit()), title: (s: Sum) => count(s[k]) });
  const cols = (): Col[] => {
    const h = wording.telemetry.heads, m = metric();
    const main = (head: string): Col => ({ head, main: true, value: (s, gap) => atLeast(figure(m, valueOf(s, m), unit()), gap), title: (s) => (m === "tokens" ? count(valueOf(s, m)) : "") });
    if (m === "tokens") return [{ head: h.in, ...token("in") }, { head: h.out, ...token("out") }, { head: h.cr, ...token("cr") }, { head: h.cw, ...token("cw") }, main(h.total)];
    if (m === "usd") return [{ head: h.charged, value: (s) => usd(s.paid) }, main(h.estimate)];
    if (m === "calls") return [main(h.calls), { head: h.perCall, value: (s) => tokens(tokensPerCall(s)) }];
    return [main(h.time), { head: h.calls, value: (s) => count(s.calls) }, { head: h.average, value: (s) => duration(averageMs(s)) }];
  };

  /** A bot that was opened from the list of those worth a look and stands in no row: a node counts it among its `other`. */
  const folded = (): (Row & { folded?: true })[] => {
    const v = view(), all = new Map<string, Row & { folded?: true }>();
    if (!v || slice() !== "consumers") return [];
    for (const { node: at, reply } of usage.bots()) for (const b of reply?.bots ?? []) {
      const id = `key:construct/${b.bot}`;
      if (!usage.branch(id) || v.rows.some((r) => r.id === id)) continue;
      const row = all.get(id) ?? { id, key: `construct/${b.bot}`, name: null, names: [], kind: "group" as const, sum: emptySum(), value: null, gap: false, share: null, nodes: [], folded: true as const };
      row.nodes.push(at);
      if (b.name !== null) row.names.push([at, b.name]);
      row.value = valueOf(addCell(row.sum, reply!.header, b.total), metric());
      row.gap = v.gap || row.sum.gaps[metric()];
      row.share = shares([row.value], v.value, false)[0];
      all.set(id, row);
    }
    return [...all.values()];
  };
  const items = createMemo<Item[]>(() => {
    rev();
    const v = view(), out: Item[] = [];
    const under = (path: string, depth: number, whole: number | null) => {
      const b = usage.branch(path);
      if (!b) return;
      const labels = lineLabels(b.lines, shown()?.replies ?? []);
      const parts = shares(b.lines.map((l) => valueOf(l.sum, metric())), whole, false);
      b.lines.forEach((line, i) => {
        out.push({ id: line.id, depth, kind: "line", line, label: labels.get(line.id)!, where: b.where, share: parts[i] });
        under(line.id, depth + 1, valueOf(line.sum, metric()));
      });
      if (b.busy || b.error || b.more || !b.lines.length) out.push({ id: `${path}/foot`, depth, kind: "foot", path, busy: b.busy, error: b.error, more: b.more, none: !b.lines.length });
    };
    /** Above a bot's tasks: what its runs were for. */
    const bot = (row: Row) => {
      const b = usage.branch(row.id), from = shown()?.edges[0];
      if (!b || b.bot === null || from === undefined) return;
      const sum = botSum(b.said, from), path = `${row.id}/bot`;
      out.push({ id: path, depth: 1, kind: "bot", path: row.id, sum, cover: coverOf(from, shown()!.replies, row.nodes) });
      const lines = botLines(sum, metric()), of = [...lines.map((l) => l.sum), ...(sum.untied ? [sum.untied] : [])];
      const parts = shares(of.map((x) => valueOf(x, metric())), valueOf(sum.total, metric()), false);
      const put = (id: string, i: number, text: { name: string; note: string }) => out.push({ id: `${path}/${id}`, depth: 1, kind: "cause", ...text, sum: of[i], share: parts[i] });
      if (of.length) out.push({ id: `${path}/causes`, depth: 1, kind: "part", text: wording.telemetry.bot.parts.cause });
      lines.forEach((l: BotLine, i) => put(l.id, i, botLineText(l)));
      if (sum.untied) put("untied", lines.length, { name: wording.telemetry.bot.untied, note: "" });
      if (of.length) out.push({ id: `${path}/tasks`, depth: 1, kind: "part", text: wording.telemetry.bot.parts.task });
    };
    const rows: (Row & { folded?: true })[] = [...(v?.rows ?? []), ...folded()];
    const labels = rowLabels(rows, slice(), shown()?.replies ?? []);
    for (const row of rows) {
      out.push({ id: row.id, depth: row.folded ? 1 : 0, kind: "row", row, label: labels.get(row.id)! });
      bot(row);
      if (slice() === "nodes" && usage.branch(row.id)) out.push({ id: `${row.id}/about`, depth: 1, kind: "about", row });
      under(row.id, 1, row.value);
    }
    return out;
  });
  const labelOfRow = (id: string): Label | undefined => { const i = items().find((x) => x.id === id); return i && (i.kind === "row" || i.kind === "line") ? i.label : undefined; };
  const drawn = createMemo(() => items().slice(0, MAX_LINES));
  const opened = (id: string) => { rev(); return !!usage.branch(id); };
  const openRow = (r: Row) => usage.toggle(r.id, r.nodes, whereOf(slice(), r.key), LEVELS[0], botOf(slice(), r.key));
  /** To what a bot's runs were for, in its own row; the keyboard goes with it. */
  const openBot = (bot: string, alone = false): void => {
    const id = `key:construct/${bot}`;
    if (!usage.branch(id)) {
      // One node may have a row for it where another counts it among its `other`.
      const own = view()?.rows.find((r) => r.id === id)?.nodes ?? [];
      const nodes = usage.bots().filter((r) => r.reply?.bots.some((b) => b.bot === bot)).map((r) => r.node);
      usage.toggle(id, [...new Set([...own, ...nodes])], whereOf("consumers", `construct/${bot}`), LEVELS[0], bot);
    }
    // Other rows are open so far that it is not drawn: they close.
    if (!alone && !drawn().some((i) => i.id === id)) { usage.closeDetail(metric()); return openBot(bot, true); }
    focusSoon(() => [...body?.querySelectorAll<HTMLElement>(".tm-row") ?? []].find((e) => e.dataset.id === id)?.querySelector<HTMLElement>(".tm-open") ?? null);
  };
  let body: HTMLDivElement | undefined;
  const openLine = (l: Line, where: UsageWhere) => usage.toggle(l.id, [l.node], { ...where, [l.level]: l.key }, LEVELS[LEVELS.indexOf(l.level) + 1] as Level);

  const Name = (q: { id: string; depth: number; label: Label; can: boolean; open: () => void; note?: string }) => (
    <span class="tm-name" role="cell" style={{ "padding-left": `${10 + q.depth * 18}px` }}>
      <Show when={q.can} fallback={<span class="tm-leaf" title={q.label.text}>{q.label.text}</span>}>
        <span class="tm-who" classList={{ named: q.label.id !== null }} {...tip.handlers(q.id, () => q.label.id !== null)}>
          <button type="button" class="tm-open" aria-expanded={opened(q.id)} title={q.label.id === null ? q.label.text : undefined} aria-describedby={tip.describes(q.id)} onClick={() => q.open()}><FoldIcon open={opened(q.id)} /><span>{q.label.text}</span></button>
          <Show when={q.label.id}>{(id) => <IconButton size="compact" variant="quiet" class="tm-copy" label={copied() === q.id ? wording.telemetry.copied : wording.telemetry.copyId(q.label.text)} onClick={() => copy(q.id, id())}><Icon name={copied() === q.id ? "action.check" : "action.copy"} /></IconButton>}</Show>
        </span>
      </Show>
      <Show when={q.note}><small title={q.note}>{q.note}</small></Show>
    </span>
  );
  const Cells = (q: { sum: Sum; gap: boolean; share: number | null; approx: boolean }) => (
    <>
      <For each={cols()}>{(c) => <span role="cell" class="is-num" classList={{ "tm-main": c.main }} title={c.title?.(q.sum)}>{c.value(q.sum, q.gap)}</span>}</For>
      <span role="cell"><ShareBar pct={q.share} text={shareText(q.share, valueOf(q.sum, metric()), q.approx)} /></span>
    </>
  );
  /** Above a bot's lines: how often it ran, what came of it and what a result cost. */
  const Summary = (q: { sum: BotSum; path: string; cover: ReturnType<typeof coverOf> }) => {
    const nodeName = (id: string) => nodeLabel()(id);
    const old = () => q.sum.failed.filter((f) => tooOld(f.error)), lost = () => q.sum.failed.filter((f) => !tooOld(f.error));
    return (
      <Show when={!q.sum.waiting || q.sum.answered} fallback="…">
        <Show when={q.sum.answered}>
          <span class="tm-facts"><For each={botFacts(q.sum, periodText(), q.cover)}>{(f) => <span><span>{f.head}</span> <b>{f.figure}</b><Show when={f.more}> <small>{f.more}</small></Show></span>}</For></span>
          <span class="tm-fine">{wording.telemetry.bot.price}</span>
        </Show>
        <Show when={old().length}><span class="tm-fine">{wording.telemetry.bot.tooOld(old().map((f) => nodeName(f.node)).join(", "))}</span></Show>
        <Show when={lost().length}><span class="tm-fine"><span class="bad">{wording.telemetry.notIncluded(lost().map((f) => `${nodeName(f.node)} (${reason(f.error)})`).join(", "))}</span> <Button size="compact" onClick={() => usage.againBot(q.path)}>{wording.telemetry.retry}</Button></span></Show>
        <Show when={q.sum.waiting}><span class="tm-fine">…</span></Show>
      </Show>
    );
  };
  /** A node's stages, how much of it is overhead and what nobody can name. */
  const about = (r: Row): string => {
    const o = overheadOf(shown()?.replies.filter((x) => r.nodes.includes(x.id)) ?? []);
    if (!o) return UNKNOWN;
    const w = wording.telemetry, pc = (n: number) => `${view()?.approx ? "~" : ""}${n > 0 && n < 1 ? "<1" : Math.round(n)}%`;
    const rest = r.sum.rest ? ` · ${tokens(r.sum.rest)} ${w.unlisted}` : "";
    return `${w.overhead} ${pc(o.overhead)} · ${w.unknown} ${pc(o.unknown)} — ${o.stages.filter((s) => s.stage !== "unknown").map((s) => `${w.stage[s.stage] ?? s.stage} ${pc(s.share)}`).join(" · ")}${rest}`;
  };

  // ---- the period -------------------------------------------------------------------------------------
  const [asking, setAsking] = createSignal<Period | null>(null);
  let pick!: HTMLDivElement;
  createEffect(on(() => asking() !== null, (is) => { if (is) onCleanup(listenOutsidePress(window, (t) => pick.contains(t), () => setAsking(null))); }));
  /** By the keyboard: the focus goes back to what opened it, not to nowhere. */
  const leave = () => { setAsking(null); pick.querySelector<HTMLElement>(".tm-range")?.focus(); };
  const apply = () => { const a = asking(); if (a && validPeriod(a)) { leave(); setPeriod(a); } };
  const atEnd = () => period().to >= dayOf(new Date());

  return (
    <section class="telemetry" aria-busy={busy()}>
      <div class="tm-head">
        <RegionTitle>{lexicon.sections.telemetry}</RegionTitle>
        {p.tabs}
        <div class="tm-pick ui-seg" role="group" aria-label={wording.telemetry.metric}>
          <For each={METRICS}>{(m) => <button type="button" classList={{ on: metric() === m }} aria-current={metric() === m ? "true" : undefined} onClick={() => setMetric(m)}>{wording.telemetry.metrics[m]}</button>}</For>
        </div>
        <span class="sp" />
        <div class="tm-when" ref={pick} onKeyDown={(e) => { if (e.key === "Escape" && asking()) { e.preventDefault(); e.stopPropagation(); leave(); } }}>
          <IconButton label={wording.telemetry.earlier} onClick={() => setPeriod(shifted(period(), -1))}><Icon name="action.left" /></IconButton>
          <Button class="tm-range" aria-haspopup="dialog" aria-expanded={!!asking()} title={wording.telemetry.period} onClick={() => setAsking(asking() ? null : period())}>{periodLabel(period())} <FoldIcon open /></Button>
          <IconButton label={wording.telemetry.later} disabled={atEnd()} onClick={() => setPeriod(shifted(period(), 1))}><Icon name="action.right" /></IconButton>
          <Show when={asking() !== null}>
            <form class="tm-ask ui-pop" role="dialog" aria-label={wording.telemetry.period} onSubmit={(e) => { e.preventDefault(); apply(); }}>
              <label>{wording.telemetry.from}<input ref={(el) => focusSoon(() => el)} class="ui-field" type="date" max={dayOf(new Date())} value={asking()!.from} aria-invalid={!validPeriod(asking()!)} onInput={(e) => setAsking({ ...asking()!, from: e.currentTarget.value })} /></label>
              <label>{wording.telemetry.to}<input class="ui-field" type="date" max={dayOf(new Date())} value={asking()!.to} aria-invalid={!validPeriod(asking()!)} onInput={(e) => setAsking({ ...asking()!, to: e.currentTarget.value })} /></label>
              <Button type="submit" variant="primary" disabled={!validPeriod(asking()!)} title={validPeriod(asking()!) ? undefined : wording.telemetry.badPeriod(MAX_DAYS)}>{wording.telemetry.apply}</Button>
            </form>
          </Show>
        </div>
        <Button icon={<Icon name="action.refresh" />} disabled={!nodes().length} onClick={again}>{wording.telemetry.refresh}</Button>
      </div>

      <Show when={nodes().length} fallback={<div class="arc-empty">{wording.telemetry.noNodes}</div>}>
          <div class="tm-body" ref={body} classList={{ stale: stale() }}>
            <div class="tm-top">
            <Region class="tm-by" title={wording.telemetry.groupBy}>
              <div class="tm-pick" role="group" aria-label={wording.telemetry.groupBy}>
                <For each={SLICES}>{(s) => <Choice class="tm-slice" mark={<Icon name={MARK[s]} />} name={wording.telemetry.slices[s]} title={wording.telemetry.slices[s]} selected={slice() === s} onClick={() => setSlice(s)} />}</For>
              </div>
            </Region>
            <Show when={!failed()} fallback={<div class="tm-fail"><Notice tone="danger">{wording.telemetry.notIncluded(view()!.missing.map((m) => `${m.name} (${reason(m.error)})`).join(", "))}</Notice><Button onClick={again}>{wording.telemetry.retry}</Button></div>}>
            <section class="ui-region tm-chart" aria-label={wording.telemetry.totals[metric()]}>
            <div class="ui-region-hd tm-sum" title={metric() === "tokens" && view()?.answered ? count(view()!.value) : undefined}>
              <RegionTitle>{wording.telemetry.totals[metric()]}</RegionTitle>
              <b>{loading() ? "…" : atLeast(figure(metric(), view()?.value ?? null), !!view()?.gap)}</b>
              <Show when={wording.telemetry.notes[metric()]}>{(n) => <small>{n()}</small>}</Show>
              <i class="ui-region-rule" aria-hidden="true" />
              <Show when={!inTauri}><Tag>{wording.telemetry.demo}</Tag></Show>
              <span class="ui-region-m">{wording.telemetry.extent(days(), `${loading() ? "…" : view()?.rows.length ?? 0} ${view()?.rows.length === 1 ? wording.telemetry.group[slice()] : wording.telemetry.slices[slice()]}`)}</span>
            </div>
            <Show when={!loading() && (view()?.missing.length || view()?.waiting.length || view()?.since || cover().length)}>
              <div class="tm-gaps micro" role="status">
                <Show when={view()!.missing.length}><span class="bad">{wording.telemetry.notIncluded(view()!.missing.map((m) => `${m.name} (${reason(m.error)})`).join(", "))}</span><Button size="compact" onClick={again}>{wording.telemetry.retry}</Button></Show>
                <Show when={view()!.waiting.length}><span>{wording.telemetry.waiting(view()!.waiting.join(", "))}</span></Show>
                <Show when={view()!.since}>{(s) => <span>{wording.telemetry.since(dateLabel(s()))}</span>}</Show>
                <Show when={cover().length}><span>{cover().join(" · ")}</span></Show>
              </div>
            </Show>
            <UsageChart columns={loading() ? [] : view()?.columns ?? []} metric={metric()} week={week()} missing={missing()} />
            </section>
            </Show>
            </div>
            <Show when={!failed()}><Show when={!none()} fallback={<div class="arc-empty">{wording.telemetry.none}</div>}>
              <Show when={slice() === "consumers" && view()?.answered ? shown() : null}>{(s) => (
                <TelemetryWaste replies={(rev(), usage.bots())} period={{ from: s().edges[0], to: s().edges[s().edges.length - 1] }} periodText={periodText()} nodeName={nodeLabel()} tooOld={tooOld} reason={reason}
                  away={[...view()!.missing.map((m) => `${m.name} (${reason(m.error)})`), ...view()!.waiting]} onOpen={openBot} onRetry={usage.againBots} />
              )}</Show>
              <section class="ui-region tm-sheet"><div class="tm-scroll"><div class="tm-table" role="table" aria-label={wording.telemetry.slices[slice()]} style={{ "--tm-cols": cols().length }}>
                <div class="tm-row tm-th ui-tr is-head" role="row">
                  <span role="columnheader">{wording.telemetry.group[slice()]}</span>
                  <For each={cols()}>{(c) => <span role="columnheader" class="is-num" aria-sort={c.main ? "descending" : undefined}>{c.head}{c.main ? <> <Icon name="action.down" /></> : ""}</span>}</For>
                  <span role="columnheader">{wording.telemetry.heads.share}</span>
                </div>
                <Rows each={drawn()}>{(item) => {
                  // An id never changes its kind.
                  const as = <K extends Item["kind"]>(_: K) => item() as Extract<Item, { kind: K }>;
                  switch (item().kind) {
                    case "row": return (
                      <div class="tm-row ui-tr" role="row" data-id={item().id}>
                        <Name id={as("row").id} depth={item().depth} label={as("row").label} can={as("row").row.kind !== "other"} open={() => openRow(as("row").row)} />
                        <Cells sum={as("row").row.sum} gap={as("row").row.gap} share={as("row").row.share} approx={!!view()?.approx} />
                      </div>
                    );
                    case "line": return (
                      <div class="tm-row sub ui-tr" role="row" data-id={item().id}>
                        <Name id={as("line").id} depth={item().depth} label={as("line").label} can={as("line").line.level !== "call"} open={() => openLine(as("line").line, as("line").where)}
                          note={[as("line").line.project, as("line").line.stage && !as("line").line.rest ? wording.telemetry.stage[as("line").line.stage!] : null, as("line").line.mark ? wording.telemetry.mark[as("line").line.mark!] : null].filter(Boolean).join(" · ")} />
                        <Cells sum={as("line").line.sum} gap={as("line").line.sum.gaps[metric()]} share={as("line").share} approx />
                      </div>
                    );
                    case "cause": return (
                      <div class="tm-row sub cause ui-tr" role="row">
                        <Name id={item().id} depth={item().depth} label={{ text: as("cause").name, id: null }} can={false} open={() => {}} note={as("cause").note} />
                        <Cells sum={as("cause").sum} gap={as("cause").sum.gaps[metric()]} share={as("cause").share} approx />
                      </div>
                    );
                    case "bot": return <div class="tm-row note ui-tr" role="row"><span role="cell" class="micro"><Summary sum={as("bot").sum} path={as("bot").path} cover={as("bot").cover} /></span></div>;
                    case "part": return <div class="tm-row note ui-tr" role="row"><span role="cell" class="micro">{as("part").text}</span></div>;
                    case "about": return <div class="tm-row note ui-tr" role="row"><span role="cell" class="micro">{about(as("about").row)}</span></div>;
                    case "foot": return (
                      <div class="tm-row note ui-tr" role="row"><span role="cell" class="micro" style={{ "padding-left": `${10 + item().depth * 18}px` }}>
                        <Show when={!as("foot").busy} fallback="…">
                          <Show when={as("foot").error}>{(e) => <span class="bad">{reason(e())} </span>}</Show>
                          <Show when={as("foot").more || as("foot").error} fallback={as("foot").none ? wording.telemetry.none : ""}>
                            <Button size="compact" onClick={() => usage.more(as("foot").path)}>{as("foot").error ? wording.telemetry.retry : wording.telemetry.more}</Button>
                          </Show>
                        </Show>
                      </span></div>
                    );
                  }
                }}</Rows>
                <Show when={items().length > MAX_LINES}><div class="tm-row note ui-tr" role="row"><span role="cell" class="micro">{wording.telemetry.cut(MAX_LINES)}</span></div></Show>
              </div></div></section>
            </Show></Show>
          </div>
      </Show>
      {tip.view("top", (row) => <Show when={labelOfRow(row)}>{(l) => <div class="tm-tip"><b>{l().text}</b><code>{l().id}</code></div>}</Show>)}
    </section>
  );
}
