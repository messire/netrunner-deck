import { For, Index, Show, createEffect, createMemo, createSignal, on, onCleanup, type JSX } from "solid-js";
import { inTauri, invoke } from "../tauri";
import { labelOf, type ServerView } from "../servers";
import { wording } from "../lexicon/copy";
import { lexicon } from "../lexicon";
import { Badge, Button, ChoiceGroup, Icon, Notice, Region, RegionTitle, Scale, StateIcon, Tag } from "../ui";
import {
  CALL_PARTS, DASH, LATE_MS, RANGES, RANGE_IDS, alternatives, callRows, clock, colAbout, colName, coverOf, coverText, eventText, failedText, factText, figure, freshFinding, groupName, ioOf, markOf, placeName, procName, readingsOf, seenUntil, sentence, sideAt, span, stateOf, topRows, verdictOf, whyNone,
  type By, type CallRow, type NameOf, type Range, type Reading,
} from "../health";
import { createHealth, type HealthTransport } from "../healthLoad";
import type { Finding, Place, Proc, StationState, View } from "../health-rpc";
import { HealthCharts, MarkShape } from "./HealthCharts";
import "../health.css";

/** Through the Rust side, which lays both computers' figures beside each other. */
const overTauri: HealthTransport = {
  view: (ask) => invoke("health_view", ask),
  cancel: (ticket) => void invoke("health_cancel", { ticket }).catch(() => {}),
  detail: (server, on) => invoke("health_detail", { server, on }),
};
/** Findings that are over and events shown at once. */
const FEW = 2, EVENTS = 7;
const TONE = { likely: "danger", possible: "warning", early: "info" } as const;

/** A measured state as the shared mark. */
const MARK = { ok: "done", slow: "warning", bad: "failed", unknown: "unknown" } as const;

/** System Health (#169): where Deck is slow, now and in the past days. Asks for one node, only while it is open. */
export default function HealthView(p: { servers: ServerView[]; tabs: JSX.Element; node: string | null; onNode: (id: string) => void; range: Range; onRange: (r: Range) => void; /** An agent's chat by its pane. */ chatName: (server: string, pane: string) => string | null }) {
  const [rev, setRev] = createSignal(0);
  const load = createHealth(overTauri, () => setRev((n) => n + 1));
  onCleanup(load.stop);
  // Ages go on while no answer comes.
  const [now, setNow] = createSignal(Date.now());
  const clockTimer = setInterval(() => { if (!document.hidden) setNow(Date.now()); }, 1000);
  const seen = () => { load.show(!document.hidden); setNow(Date.now()); };
  document.addEventListener("visibilitychange", seen);
  onCleanup(() => { clearInterval(clockTimer); document.removeEventListener("visibilitychange", seen); });

  const nodes = createMemo(() => p.servers.filter((s) => s.kind === "deck-server").map((s) => ({ id: s.id, name: labelOf(s) })), [], { equals: (a: { id: string; name: string }[], b: { id: string; name: string }[]) => JSON.stringify(a) === JSON.stringify(b) });
  const server = createMemo(() => nodes().find((n) => n.id === p.node)?.id ?? nodes()[0]?.id ?? null);
  const nodeName = () => nodes().find((n) => n.id === server())?.name ?? "";
  createEffect(on([server, () => p.range], ([id, range]) => { if (id) load.open({ server: id, range: RANGES[range] }); }));

  const shown = createMemo(() => { rev(); return load.shown(); });
  const view = () => shown()?.view ?? null;
  const error = () => { rev(); return load.error(); };
  const stale = () => { rev(); return load.stale(); };
  const by = () => Math.max(0, now() - (shown()?.at ?? now()));
  // Turns once; what reads it is not reckoned again every second.
  const late = createMemo(() => by() > LATE_MS);
  const verdict = createMemo(() => { const v = view(); return v && verdictOf(v, late()); });
  const empty = () => { const v = view(); return !!v && v.cover.every((c) => c.age_ms === null) && !v.findings.length; };
  const whole = () => { const v = view(); return v ? v.to - v.from : 0; };
  const nameOf: NameOf = (x: Proc) => (x.pane && server() ? p.chatName(server()!, x.pane) : null);

  const [until, setUntil] = createSignal<number | null>(null);
  createEffect(() => { rev(); now(); setUntil(load.detailUntil()); });
  const [refused, setRefused] = createSignal<string | null>(null);
  const [asking, setAsking] = createSignal(false);
  const detail = async () => {
    setAsking(true); setRefused(null);
    try { await load.setDetail(until() === null); } catch (e) { setRefused(e instanceof Error ? e.message : String(e)); } finally { setAsking(false); }
  };
  createEffect(on(server, () => setRefused(null), { defer: true }));

  const [all, setAll] = createSignal(false);
  const [side, setSide] = createSignal<"node" | "desk">("node");
  const [sort, setSort] = createSignal<By>("cpu");
  const w = () => wording.health;

  // ---- parts ---------------------------------------------------------------------------------------------
  const Fig = (q: { v: View; f: Reading }) => (
    <div class="hl-fact" classList={{ hot: q.f.hot, old: !q.f.fresh, part: q.f.pct !== undefined }} title={q.f.value === null ? whyNone(coverOf(q.v, q.f.side), q.f.col === "mem_used_pm" ? "mem_avail_mib" : q.f.col) : [factText({ ...q.f, value: q.f.value }), colAbout(q.f.col)].filter(Boolean).join(": ")}>
      <small>{q.f.pct === undefined ? colName(q.f.col) : q.f.col === "mem_used_pm" ? w().by.rss : w().by.cpu}</small><Show when={q.f.pct !== undefined}><Scale pct={q.f.pct!} /></Show><b>{figure(q.f.col, q.f.value)}</b>
    </div>
  );
  const Found = (q: { f: Finding; v: View }) => {
    const fresh = () => q.f.ended !== null || freshFinding(q.v, q.f, late());
    return (
    <li class="hl-found" classList={{ over: q.f.ended !== null || !fresh() }}>
      <StateIcon state={MARK[!fresh() ? "unknown" : q.f.sure === "possible" ? "slow" : "bad"]} past={q.f.ended !== null || !fresh()} />
      <div>
        <p>{sentence(q.f, fresh() ? q.v.now : seenUntil(q.v, q.f.facts[0]?.side ?? q.f.side), nodeName(), nameOf)}</p>
        <small>{w().shownBy} <For each={q.f.facts}>{(f, i) => <><Show when={i()}> · </Show><span title={colAbout(f.col)}>{factText(f)}</span></>}</For><Show when={alternatives(q.f)}>{(x) => <> — {x()}</>}</Show></small>
      </div>
      <span class="micro">{q.f.ended === null ? w().since(clock(q.f.began, whole())) : `${clock(q.f.began, whole())} – ${clock(q.f.ended, whole())}`}</span>
      <Badge size="compact" tone={!fresh() ? "warning" : q.f.ended === null ? TONE[q.f.sure] : "neutral"} title={w().sureHint[q.f.sure]}>{fresh() ? w().sure[q.f.sure] : w().lastSeen}</Badge>
    </li>
    );
  };
  const answer = () => {
    const x = verdict()!;
    return x.kind === "found" ? w().problems(x.now.filter((f) => freshFinding(view()!, f, late())).length) : x.kind === "seen" ? w().problemsSeen(x.now.length) : { clear: w().clear, partly: w().partly, unclear: w().unclear, unknown: w().unknown }[x.kind];
  };
  const answerState = createMemo((): StationState => ({ found: "bad", seen: "unknown", clear: "ok", partly: "unknown", unclear: "slow", unknown: "unknown" } as const)[verdict()?.kind ?? "unknown"]);

  /** What is the matter, where on the way, and why: one block, the way always at the same place. */
  const Now = (q: { v: View }) => (
    <div class="hl-answer ui-region">
      <div class="hl-verdict" role="status">
        <StateIcon state={MARK[answerState()]} /><b class={answerState()}>{answer()}</b>
        <small>{verdict()!.why.length ? verdict()!.why.join(" · ") : verdict()!.kind === "clear" ? w().clearNote : ""}</small>
        <Show when={!inTauri}><Tag>{w().demo}</Tag></Show>
      </div>
      <Chain v={q.v} />
      <Show when={verdict()!.now.length}><div role="status"><ul><For each={verdict()!.now}>{(f) => <Found f={f} v={q.v} />}</For></ul></div></Show>
      <Show when={verdict()!.earlier.length}>
        <div class="hl-earlier"><span class="micro">{w().earlier}</span><Show when={verdict()!.earlier.length > FEW}><Button size="compact" variant="quiet" aria-expanded={all()} onClick={() => setAll(!all())}>{all() ? w().showLess : w().showMore(verdict()!.earlier.length - FEW)}</Button></Show></div>
        <ul><For each={all() ? verdict()!.earlier : verdict()!.earlier.slice(0, FEW)}>{(f) => <Found f={f} v={q.v} />}</For></ul>
      </Show>
    </div>
  );

  /** How fresh a station's figures are. The queues go by the link beside them: its gaps are told there. */
  const Fresh = (q: { v: View; place: Place }) => (
    <Show when={coverOf(q.v, sideAt(q.place))}>{(c) => {
      const x = createMemo(() => coverText(c(), by()), undefined, { equals: (a, b) => a.text === b.text }), old = () => c().stale || late();
      return <p class="hl-fresh" classList={{ bad: x().bad || late() }} title={w().cover}><Show when={old()}><Badge size="compact" tone="warning">{w().old}</Badge></Show><span>{x().age}</span><Show when={q.place !== "queues" && x().gaps}>{(gaps) => <span class="hl-gaps">{gaps()}</span>}</Show></p>;
    }}</Show>
  );
  const Chain = (q: { v: View }) => (
    <ol class="hl-chain" aria-label={w().chain}>
      <Index each={q.v.chain.map((s) => s.place)}>{(place) => {
        const state = createMemo(() => stateOf(q.v, place(), late())), readings = createMemo(() => readingsOf(q.v, place(), late()));
        return (
          <li class={`hl-station ${state()}`}>
            <div class="hl-st-head" title={w().placeHint[place()]}><StateIcon state={MARK[state()]} /><b>{placeName(place())}</b><span>{w().state[state()]}</span><i aria-hidden="true" /></div>
            <Index each={readings()} fallback={<div class="hl-fact old"><small>{w().noneYet}</small><b>{DASH}</b></div>}>{(f) => <Fig v={q.v} f={f()} />}</Index>
            <Fresh v={q.v} place={place()} />
          </li>
        );
      }}</Index>
    </ol>
  );

  /** The figures of a side are not of now. */
  const oldSide = (v: View, of: "node" | "desk" | "link") => { const c = coverOf(v, of); return late() || !c || c.stale || c.age_ms === null || (of !== "desk" && !v.connected); };

  const TopList = (q: { v: View }) => {
    const top = () => (side() === "node" ? q.v.top_node : q.v.top_desk);
    const cell = (x: Proc, col: "cpu_pm" | "rss_kib" | "io"): [string, string | undefined] => {
      const v = col === "io" ? ioOf(x) : x[col];
      return [figure(col === "io" ? "rd_bs" : col, v), v === null ? whyNone(coverOf(q.v, side()), col === "io" ? "rd_bs" : col) : undefined];
    };
    const Cell = (z: { x: Proc; col: "cpu_pm" | "rss_kib" | "io"; main: boolean }) => <span role="cell" classList={{ "hl-main": z.main }} title={cell(z.x, z.col)[1]}>{cell(z.x, z.col)[0]}</span>;
    return (
      <Region class="hl-top" title={w().top} actions={<>
          <ChoiceGroup size="compact" label={w().topWhere} value={side()} onChange={setSide} items={[{ id: "node", label: w().place.server, title: nodeName() }, { id: "desk", label: w().place.desk }]} />
          <ChoiceGroup size="compact" label={w().topBy} value={sort()} onChange={setSort} items={(["cpu", "rss", "io"] as const).map((id) => ({ id, label: w().by[id] }))} />
      </>}>
        <Show when={topRows(top(), sort()).length} fallback={<p class="micro">{w().noTop}</p>}>
          <div class="hl-table" classList={{ old: oldSide(q.v, side()) }} role="table" aria-label={w().top}>
            <div class="hl-tr ui-tr is-head" role="row"><span role="columnheader">{w().topWho}</span><For each={["cpu", "rss", "io"] as const}>{(id) => <span role="columnheader" aria-sort={sort() === id ? "descending" : undefined} title={w().topNote[id]}>{w().by[id]}{sort() === id ? <> <Icon name="action.down" /></> : ""}</span>}</For></div>
            <Index each={topRows(top(), sort()).slice(0, 8)}>{(x) => (
              <div class="hl-tr ui-tr" role="row" title={`${procName(x(), side(), nameOf)} · ${w().procs(x().procs)}`}>
                <span role="cell" class="hl-who"><Show when={x().kind === "agent"}><small>{w().agent}</small></Show><span>{procName(x(), side(), nameOf)}</span></span>
                <Cell x={x()} col="cpu_pm" main={sort() === "cpu"} /><Cell x={x()} col="rss_kib" main={sort() === "rss"} /><Cell x={x()} col="io" main={sort() === "io"} />
              </div>
            )}</Index>
          </div>
          <p class="micro"><Show when={oldSide(q.v, side()) && coverOf(q.v, side())}>{(c) => <span class="hl-old"><Badge size="compact" tone="warning">{w().old}</Badge> {coverText(c(), by()).age}<br /></span>}</Show>{w().topNote[sort()]} · {w().seen(top()!.seen, top()!.hidden)}</p>
        </Show>
      </Region>
    );
  };

  const Events = (q: { v: View }) => {
    const list = createMemo(() => [...q.v.events].filter((e) => e.began <= q.v.to && (e.ended ?? q.v.to) >= q.v.from).sort((a, b) => b.began - a.began));
    return (
      <Region class="hl-events" title={w().events} meta={list().length ? w().many(list().length) : undefined}>
        <Show when={list().length} fallback={<p class="micro">{w().noEvents}</p>}>
          <ul><Index each={list().slice(0, EVENTS)}>{(e) => (
            <li title={[eventText(e()), ...e().facts.map(factText)].join("\n")}><MarkShape kind={markOf(e().kind)} /><time>{clock(e().began, whole())}</time><span>{eventText(e())}</span><small>{markOf(e().kind) !== "trouble" ? "" : e().ended === null ? (late() || coverOf(q.v, e().side)?.stale ? w().lastSeen.toLowerCase() : w().goesOn) : span(e().ended! - e().began)}</small></li>
          )}</Index></ul>
        </Show>
      </Region>
    );
  };

  const Calls = (q: { v: View }) => {
    const rows = createMemo(() => callRows(q.v.calls));
    const share = (r: CallRow, part: (typeof CALL_PARTS)[number]) => (r.parts ? r.parts[part] : null);
    const pc = (n: number | null) => (n === null ? DASH : n > 0 && n < 1 ? "<1%" : `${Math.round(n)}%`);
    const hint = (r: CallRow, part: (typeof CALL_PARTS)[number]) => (!r.parts ? w().whole : part === "serve" && r.node ? w().ofIt(figure("x_us", r.node.wait), figure("x_us", r.node.run), figure("x_us", r.node.write)) : w().partHint[part]);
    return (
      <Region class="hl-calls" title={w().calls} meta={<>{w().callsNote} · {w().outbox}: {oldSide(q.v, "link") ? DASH : q.v.queues.filter((x) => x.n).map((x) => w().outboxOf(w().prio[x.prio] ?? String(x.prio), figure("x_bytes", x.bytes), figure("x_ms", x.oldest_ms))).join(" · ") || w().outboxNone}</>}>
        <Show when={rows().length} fallback={<p class="micro">{w().noCalls}</p>}>
          <div class="hl-table wide" role="table" aria-label={w().calls}>
            <div class="hl-tr ui-tr is-head" role="row">
              <span role="columnheader">{w().heads.group}</span><span role="columnheader">{w().heads.n}</span><span role="columnheader" title={w().p95Hint} aria-sort="descending">{w().heads.p95} <Icon name="action.down" /></span>
              <For each={CALL_PARTS}>{(part) => <span role="columnheader" title={w().partHint[part]}>{w().part[part]}</span>}</For><span role="columnheader">{w().heads.bad}</span>
            </div>
            <Index each={rows()}>{(r) => (
              <div class="hl-tr ui-tr" role="row">
                <span role="cell" class="hl-who"><span>{groupName(r().group)}</span></span>
                <span role="cell">{r().n.toLocaleString("en-US")}</span>
                <span role="cell" classList={{ "hl-main": r().p95 !== null, few: r().p95 === null }}>{r().p95 === null ? w().tooFew : figure("x_us", r().p95)}</span>
                <For each={CALL_PARTS}>{(part) => <span role="cell" class="hl-share" classList={{ most: r().most === part, zero: !share(r(), part) }} style={{ "--part": `${share(r(), part) ?? 0}%` }} title={hint(r(), part)}>{pc(share(r(), part))}</span>}</For>
                <span role="cell" classList={{ bad: !!failedText(r()) }}>{failedText(r()) || "0"}</span>
              </div>
            )}</Index>
          </div>
        </Show>
      </Region>
    );
  };

  return (
    <section class="telemetry health">
      <div class="tm-head">
        <RegionTitle>{lexicon.sections.telemetry}</RegionTitle>
        {p.tabs}
        <Show when={nodes().length}>
          <select class="ui-field asel hl-node" aria-label={w().pickNode} title={nodeName()} onChange={(e) => p.onNode(e.currentTarget.value)}><For each={nodes()}>{(n) => <option value={n.id} selected={n.id === server()}>{n.name}</option>}</For></select>
        </Show>
        <span class="sp" />
        <ChoiceGroup label={w().range} value={p.range} onChange={p.onRange} items={RANGE_IDS.map((id) => ({ id, label: w().ranges[id] }))} />
        <Button class="hl-detail" aria-pressed={until() !== null} disabled={asking() || view()?.support !== "yes" || !view()?.connected} title={until() !== null ? w().detailOff : w().detailHint} onClick={() => void detail()}>
          {until() !== null ? w().detailOn(clock(until()!, RANGES["1h"])) : w().detail}
        </Button>
      </div>

      <Show when={nodes().length} fallback={<div class="arc-empty">{w().noNodes}</div>}>
        <Show when={refused()}>{(e) => <Notice tone="danger">{w().detailFailed(e())}</Notice>}</Show>
        <Show when={error()}>{(e) => <div class="hl-error"><Notice tone="danger">{w().failedView(e())}</Notice><Button size="compact" onClick={load.again}>{w().retry}</Button></div>}</Show>
        <Show when={view()} fallback={<Show when={!error()}><div class="arc-empty" role="status">{w().loadingView}</div></Show>}>{(v) => (
          <div class="tm-body" classList={{ stale: stale() }} aria-busy={stale()}>
            <Show when={v().support === "yes"} fallback={
              <div class="hl-none"><Notice tone="warning"><Show when={v().support === "old"} fallback={w().away}><b>{w().tooOldTitle}</b><br />{w().tooOld}</Show></Notice></div>
            }>
              <Show when={!empty()} fallback={<><div class="hl-answer ui-region"><Chain v={v()} /></div><div class="arc-empty" role="status">{w().empty}<p class="micro">{w().emptyHint}</p></div></>}>
                <Now v={v()} />
                <div class="hl-mid">
                  <Region class="hl-time" title={w().timeline} meta={<span class="hl-legend"><span><i class="hl-key peak" aria-hidden="true" />{w().legend.peak}</span><span><i class="hl-key limit" aria-hidden="true" />{w().legend.limit}</span><span><i class="hl-key gap" aria-hidden="true" />{w().legend.gap}</span></span>}>
                    <HealthCharts view={v()} late={late()} />
                  </Region>
                  <div><TopList v={v()} /><Events v={v()} /></div>
                </div>
                <Calls v={v()} />
              </Show>
            </Show>
          </div>
        )}</Show>
      </Show>
    </section>
  );
}
