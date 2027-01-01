import { For, Show, createEffect, createMemo, createResource, createSignal, on, onCleanup, type JSX } from "solid-js";
import { constructCall } from "../constructStore";
import { dateOf, does, lastOf, lifeOf, linesOf, periodOf, plain, slotsOf, span, taskOver, tasksSorted, wakesOf, type BotTask, type ConstructDetails, type ConstructNode, type ConstructRun, type LedgerPage, type LedgerRecord, type LedgerSearch, type Placed, type Postmortem, type RecordKind, type VersionDiff } from "../constructs";
import type { Decision } from "../decisions";
import { harnessOf, modeOf } from "../botAdvice";
import BotAdvice from "./BotAdvice";
import BotDiff from "./BotDiff";
import { kept } from "../kept";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { Badge, type BadgeTone, Button, ChoiceGroup, createArmed, Dialog, FoldIcon, Icon, IconButton, Notice, StateIcon, Tag } from "../ui";

const Fact = (q: { k: string; v: string | null | undefined }) => <Show when={q.v}><dt>{q.k}</dt><dd>{q.v}</dd></Show>;
/** Lines of any JSON a source or an agent gave: text only, an address stays text to copy. */
export const Lines = (q: { v: unknown }) => <ul class="ct-lines"><For each={linesOf(q.v)}>{(l) => <li>{l}</li>}</For></ul>;

export type Part = "about" | "tasks" | "ledger" | "runs";
type Act = (method: string, params?: Record<string, unknown>) => Promise<unknown>;

/** Everything about one bot. Commands go through `onAct`, which knows which bot the user opened. */
export function Details(p: { x: Placed; now: number; busy: boolean; error: string | null; part?: Part; task?: string | null; decisions: Decision[]; onDecision: (d: Decision) => void; onAct: Act; onRestore: () => void; onClose: () => void }) {
  const w = () => wording.constructs;
  const b = () => p.x.bot;
  const lost = () => p.x.node.error !== null;
  const off = () => p.busy || lost();
  const can = (f: Parameters<typeof does>[1]) => !b().chat && does(p.x.node, f);
  const [picked, setPart] = createSignal<Part>(p.part ?? "about");
  // An older server has one page: what it did stands under what it is.
  const parts = (): Part[] => ["about", ...(can("queue") && b().queue ? ["tasks" as const] : []), ...(can("ledger") ? ["ledger" as const] : []), "runs"];
  const paged = () => parts().length > 2;
  const part = () => (parts().includes(picked()) ? picked() : "about");
  const shows = (x: Part) => (paged() ? part() === x : x === "about" || x === "runs");
  // Read again whenever the list says that something about it changed.
  const stamp = createMemo(() => (lost() ? null : JSON.stringify([p.x.node.id, b().id, b().revision, b().last_run, b().pending, b().attention, b().state, b().asks, b().trial, b().version, b().queue, b().life, b().running, b().comparing])));
  const [more] = createResource(stamp, async () => {
    const [d, h] = await Promise.all([constructCall(p.x.node.id, "get", { id: b().id }), constructCall(p.x.node.id, "history", { id: b().id, limit: 60 })]);
    return { d: d as ConstructDetails, runs: h.runs as ConstructRun[] };
  });
  const seen = () => (more.state === "errored" ? undefined : more.latest);
  const time = (ms: number | null) => (ms === null ? "—" : new Date(ms - p.x.node.skew).toLocaleString());
  const rights = (d: ConstructDetails) => { const r = d.spec.permissions, whole = d.spec.work.agent?.workspace; return [whole && (d.spec.work.agent?.harness ? wording.advice.limitedIn(whole) : w().wholeIn(whole)), r.network && w().network, ...r.read.map(w().reads), ...r.actions.map((a) => w().writes(a.kind, a.target))].filter(Boolean).join(" · ") || w().noRights; };
  // Asked again after a press; its node knows whether there is anything new to read.
  const [asks, setAsks] = createSignal(0);
  /** The version shown beside the running one. */
  const [compared, setCompared] = createSignal<number | null>(null);
  const [mortem] = createResource(() => (part() === "ledger" && can("postmortem") && stamp() !== null ? [stamp(), asks()] as const : null), async () => (await constructCall(p.x.node.id, "postmortem", { id: b().id, look: true })) as Postmortem);
  const mortemSays = () => (mortem.state === "errored" ? undefined : mortem.latest);
  const mortemIs = () => { const m = mortemSays(); return !m ? w().postmortemHint : m.state === "queued" || m.state === "running" ? w().postmortemAsked : m.state === "nothing_new" ? w().postmortemNothing : m.error ?? w().postmortemHint; };
  const group = () => (lost() ? "unknown" as const : b().state);
  return (
    <Dialog size="wide" class="ct-box" icon="nav.constructs" label={b().name} title={`${b().name}`} crumb={p.x.node.name} onClose={() => p.onClose()} hint={w().asleep}
      actions={<><Show when={b().life?.ended && !lost() && can("life")}><Button variant="success" disabled={p.busy} title={w().restoreHint} onClick={() => p.onRestore()}>{w().restore}</Button></Show><Button keyName="Esc" onClick={() => p.onClose()}>{lexicon.verbs.close}</Button></>}>
      <Show when={paged()}><ChoiceGroup size="compact" label={w().parts.label} value={part()} onChange={setPart}
        items={parts().map((id) => ({ id, get label() { return id === "tasks" ? w().parts.tasks((b().queue?.active ?? 0) + (b().queue?.queued ?? 0) + (b().queue?.held ?? 0) + (b().queue?.waiting ?? 0)) : w().parts[id]; } }))} /></Show>
      <div class="ct-body">
        <p class="ct-text ct-now"><Badge tone={({ unknown: "neutral", active: "success", failed: "danger", paused: "warning", stopped: "neutral" } as const)[group()]}>{w().groups[group()]}</Badge> {lastOf(p.x, p.now)}</p>
        <Show when={p.error}>{(e) => <Notice tone="danger"><span role="alert">{e()}</span></Notice>}</Show>
        <Show when={shows("about")}>
          <For each={b().asks.map((a) => a.version)}>{(v) => <Rights version={v} wants={() => b().asks.find((a) => a.version === v)?.wants ?? []} off={off()} onAct={p.onAct} />}</For>
          <Show when={p.decisions.length}>
            <h4>{w().question}</h4>
            <For each={p.decisions}>{(d) => <div class="ct-ev"><b>{wording.decide.kinds[d.kind]}</b><p class="micro">{d.ask}</p><Button size="compact" variant="caution" onClick={() => p.onDecision(d)}>{w().acts.details}</Button></div>}</For>
          </Show>
          <Show when={seen()?.d.events.some((e) => e.yours)}>
            <h4>{w().settle}</h4>
            <For each={seen()!.d.events.filter((e) => e.yours)}>{(e) => (
              <div class="ct-ev">
                <b>{e.key}</b>
                <span class="micro">{[e.target, time(e.at_ms), e.error].filter(Boolean).join(" · ")}</span>
                <p class="micro">{e.stage === "unknown" ? w().settleHint : w().settleFailed}</p>
                <div class="ct-row">
                  <Show when={e.stage === "unknown"}>
                    <Button size="compact" disabled={off()} onClick={() => void p.onAct("resolve", { key: e.key, written: true })}>{w().written}</Button>
                    <Show when={seen()!.d.spec.work.verify}><Button size="compact" disabled={off()} onClick={() => void p.onAct("retry")}>{w().lookAgain}</Button></Show>
                  </Show>
                  <Button size="compact" variant="caution" disabled={off()} onClick={() => void p.onAct("resolve", { key: e.key, written: false })}>{e.stage === "unknown" ? w().notWritten : w().again}</Button>
                  <Button size="compact" variant="quiet" disabled={off()} onClick={() => void p.onAct("drop", { key: e.key })}>{w().dropIt}</Button>
                </div>
              </div>
            )}</For>
          </Show>
          <Show when={b().about}><p class="ct-text">{b().about}</p></Show>
          <dl class="ct-facts">
            <Show when={seen()}>{(m) => <LifeFacts d={m().d} skew={p.x.node.skew} now={p.now} />}</Show>
            <Fact k={w().nextStep} v={b().next} />
            <Show when={b().queue}>{(q) => <Fact k={lexicon.entities.task.many} v={slotsOf(q())} />}</Show>
            <Fact k={w().when} v={periodOf(b().trigger)} />
            <Show when={seen() && wakesOf(seen()!.d)}>{(x) => (
              <>
                <Fact k={wording.wakes.why} v={x().why} />
                <Fact k={wording.wakes.idle} v={x().calls} />
                <Fact k={wording.wakes.trial} v={x().trial} />
              </>
            )}</Show>
            <Show when={seen()}>{(m) => (
              <>
                <Fact k={wording.advice.mode} v={modeOf(m().d)} />
                <Show when={harnessOf(m().d).length}><dt>{wording.advice.harness.title}</dt><dd><Lines v={harnessOf(m().d)} /></dd></Show>
              </>
            )}</Show>
            <Fact k={w().next} v={time(b().next_ms)} />
            <Fact k={w().lastGood} v={b().last_ok_ms === null ? "—" : `${time(b().last_ok_ms)} · ${span(p.now + p.x.node.skew - b().last_ok_ms!)}`} />
            <Fact k={w().calls} v={w().callsOf(b().ai_today, b().ai_per_day, b().ai_total)} />
            <Show when={seen()}>{(m) => (
              <>
                <Fact k={w().rights} v={rights(m().d)} />
                <Show when={m().d.spec.secrets.length}><Fact k={w().secrets} v={m().d.spec.secrets.map((s) => `${s.from} → ${s.for.join(", ")}`).join(" · ")} /></Show>
                <Fact k={w().limits} v={((l) => m().d.spec.work.agent?.workspace ? `${l.timeout_s} s` : w().limitsOf(l.timeout_s, l.processes, l.memory_mb, l.output_kb))(m().d.spec.limits)} />
                <dt>{w().version}</dt>
                <dd class="ct-row"><For each={m().d.versions.slice(-6)}>{(v) => (
                  <Show when={!v.runs && v.tested && !v.asks} fallback={<span class="micro">{w().version.toLowerCase()} {v.version}: {v.runs ? w().runsNow : w().untestedVersion}</span>}>
                    <Button size="compact" disabled={off()} onClick={() => void p.onAct("use", { version: v.version, revision: b().revision })}>{w().useVersion(v.version)}</Button>
                  </Show>
                )}</For></dd>
                <Show when={can("diff") && m().d.versions.length > 1}>
                  <dt>{w().diff}</dt>
                  <dd class="ct-row"><For each={m().d.versions.slice(-6).filter((v) => !v.runs).map((v) => v.version)}>{(v) => (
                    <Button size="compact" variant="quiet" aria-pressed={compared() === v} disabled={lost()} onClick={() => setCompared(compared() === v ? null : v)}>{w().diffWith(v)}</Button>
                  )}</For></dd>
                </Show>
              </>
            )}</Show>
          </dl>
          <Show when={compared() !== null && compared() !== b().version && can("diff") ? compared() : null}>{(v) => <Compared node={p.x.node.id} bot={b().id} from={Math.min(v(), b().version)} to={Math.max(v(), b().version)} />}</Show>
          <Show when={can("advice") && !b().life?.ended && !b().life?.ending}><BotAdvice x={p.x} stamp={stamp()} off={off()} onAct={p.onAct} /></Show>
        </Show>
        <Show when={more.state === "errored"}><Notice tone="danger">{plain(more.error)}</Notice></Show>
        <Show when={shows("tasks")}><Tasks node={p.x.node} bot={b().id} stamp={stamp()} now={p.now} off={off()} mark={p.task ?? null} decisions={p.decisions} onDecision={p.onDecision} onAct={p.onAct} /></Show>
        <Show when={shows("ledger")}>
          <Show when={can("postmortem")}><div class="ct-row"><Button size="compact" disabled={off() || (mortemSays()?.state ?? "none") !== "none"} title={w().postmortemHint} onClick={() => void p.onAct("postmortem").then(() => setAsks(asks() + 1))}>{w().postmortem}</Button><span class="micro">{mortemIs()}</span></div></Show>
          <Ledger node={p.x.node} bot={b().id} stamp={stamp()} />
        </Show>
        <Show when={shows("runs") && seen()}>{(m) => <><Show when={!paged()}><h4>{w().history}</h4></Show><Runs runs={m().runs} skew={p.x.node.skew} /></>}</Show>
      </div>
    </Dialog>
  );
}

/** What differs between two versions, as the bot's node says. */
function Compared(p: { node: string; bot: string; from: number; to: number }) {
  const [diff] = createResource(() => [p.node, p.bot, p.from, p.to] as const, async ([node, id, from, version]) => (await constructCall(node, "diff", { id, from, version })) as VersionDiff);
  return (
    <Show when={diff.state !== "errored"} fallback={<Notice tone="danger">{plain(diff.error)}</Notice>}>
      <Show when={diff.latest}>{(d) => <BotDiff d={d()} />}</Show>
    </Show>
  );
}

/** More rights for one version. The user says yes to the list they read: another one under the same version has to be read first. */
function Rights(p: { version: number; wants: () => string[]; off: boolean; onAct: Act }) {
  const w = () => wording.constructs;
  const [read, setRead] = createSignal([...p.wants()]);
  const same = () => JSON.stringify(read()) === JSON.stringify(p.wants());
  return (
    <Notice tone="warning">
      <p><b>{w().allowTitle(p.version)}</b></p>
      <ul class="ct-wants"><For each={read()}>{(x) => <li>{x}</li>}</For></ul>
      <Show when={same()} fallback={<><p role="alert">{wording.decide.blocks.changed}</p><Button size="compact" onClick={() => setRead([...p.wants()])}>{wording.decide.again}</Button></>}>
        <Button size="compact" variant="success" disabled={p.off} onClick={(e) => { if (e.detail < 2) void p.onAct("approve", { version: p.version }); }}>{w().allow}</Button>
      </Show>
    </Notice>
  );
}

/** What it is for, when its life ends and what was seen of that. An older bot says none of it. */
export function LifeFacts(p: { d: ConstructDetails; skew: number; now: number }) {
  const w = () => wording.constructs;
  const s = () => p.d.spec;
  const life = () => p.d.life;
  const look = () => life()?.last_look;
  return (
    <>
      <Fact k={w().goal} v={s().goal} />
      <Show when={s().accept?.length}><dt>{w().accept}</dt><dd><Lines v={s().accept} /></dd></Show>
      <Show when={life()}>{(l) => (
        <>
          <Fact k={w().life} v={[lifeOf(l().spec) ?? w().lifeForever, l().spec.kind === "persistent" ? null : w().ends[l().spec.end]].filter(Boolean).join(", ")} />
          <Show when={l().spec.kind !== "persistent"}>
            <Fact k={w().lastLook} v={look() ? `${w().looks[look()!.evidence.state] ?? look()!.evidence.state} · ${span(p.now + p.skew - look()!.at_ms)}${look()!.evidence.error ? ` · ${look()!.evidence.error}` : ""}` : w().noLook} />
            <Show when={linesOf(l().ended?.proof ?? l().proof ?? look()?.evidence.proof).length}><dt>{w().proof}</dt><dd><Lines v={l().ended?.proof ?? l().proof ?? look()?.evidence.proof} /></dd></Show>
          </Show>
        </>
      )}</Show>
      <Show when={s().effects?.length}><dt title={w().effectsHint}>{w().effects}</dt><dd><Lines v={s().effects} /></dd></Show>
      <Fact k={w().authors} v={s().authors?.join(", ")} />
      <Fact k={w().madeBy} v={p.d.parent ? w().madeByBot(p.d.parent.bot) : null} />
      <Show when={p.d.runs?.length}><dt>{w().nowRuns}</dt><dd><ul class="ct-lines"><For each={p.d.runs}>{(r) => <li>{w().runSince(r.task ?? r.run, span(p.now + p.skew - r.since_ms))}</li>}</For></ul></dd></Show>
    </>
  );
}

export function Runs(p: { runs: ConstructRun[]; skew: number }) {
  const w = () => wording.constructs;
  return (
    <Show when={p.runs.length} fallback={<p class="micro">{w().noHistory}</p>}>
      <ol class="ct-runs"><For each={p.runs}>{(r) => (
        <li classList={{ bad: !r.ok }}>
          <span class="micro">{new Date(r.at_ms - p.skew).toLocaleString()}</span> <b><StateIcon state={r.ok ? "done" : "failed"} /> {w().kinds[r.kind] ?? r.kind}</b>{" "}
          <span>{[r.times > 1 ? w().times(r.times) : r.events ? w().events(r.events) : null, r.ai ? `AI ${r.ai}` : null, r.reason, `${Math.max(1, Math.round(r.ms / 100)) / 10} s`].filter(Boolean).join(" · ")}</span>
          <Show when={r.notes?.length || r.log}><details><summary><FoldIcon open={false} /> {w().log}</summary><pre>{[...(r.notes ?? []), r.log].filter(Boolean).join("\n")}</pre></details></Show>
        </li>
      )}</For></ol>
    </Show>
  );
}

const TASK_TONE: Record<string, BadgeTone> = { running: "success", starting: "info", held: "warning", interrupted: "warning", failed: "danger" };

/** The queue of a bot: what runs, what waits and for whom. */
function Tasks(p: { node: ConstructNode; bot: string; stamp: string | null; now: number; off: boolean; mark: string | null; decisions: Decision[]; onDecision: (d: Decision) => void; onAct: Act }) {
  const w = () => wording.tasks;
  const [turn, setTurn] = createSignal(0);
  const [got] = createResource(() => (p.stamp === null ? null : [p.stamp, turn()] as const), async () => ((await constructCall(p.node.id, "task.list", { id: p.bot })) as { tasks: BotTask[] }).tasks);
  const list = kept(() => (got.state === "errored" ? [] : got.latest ?? []), "key");
  const by = createMemo(() => tasksSorted(list()));
  const arming = createArmed<string>({ timeoutMs: 3000 });
  const ago = (ms: number) => span(p.now + p.node.skew - ms);
  const at = (ms: number) => dateOf(ms - p.node.skew);
  const set = (t: BotTask, action: "pause" | "resume" | "cancel" | "priority", value?: number) => void p.onAct("task.set", { key: t.key, action, ...(value === undefined ? {} : { value }) }).then(() => setTurn(turn() + 1));
  const Row = (q: { t: BotTask }) => {
    const t = q.t;
    const over = () => taskOver(t);
    const held = () => p.decisions.find((d) => t.holds.includes(d.hold!.id));
    return (
      <li class="ct-task" classList={{ mark: p.mark === t.key }} ref={(el) => { if (p.mark === t.key) queueMicrotask(() => el.scrollIntoView?.({ block: "nearest" })); }}>
        <div class="ct-task-h"><Badge size="compact" tone={TASK_TONE[t.state] ?? "neutral"}>{w().states[t.state] ?? t.state}</Badge><b>{t.title || t.key}</b></div>
        <p class="micro">{[t.title && t.title !== t.key ? t.key : null, t.started_ms !== null && !over() ? w().since(ago(t.started_ms)) : null, t.state === "running" && t.progress_ms !== null ? w().sign(ago(t.progress_ms)) : null,
          t.wait ? w().waits(t.wait.what ?? w().something, t.wait.until_ms === null ? null : at(t.wait.until_ms)) : null, t.deadline_ms === null ? null : w().due(at(t.deadline_ms)), t.after.length && !over() ? w().after(t.after.join(", ")) : null, t.resource].filter(Boolean).join(" · ")}</p>
        <Show when={!over() && t.step}>{(s) => <p class="ct-task-r">{s().text}<span class="micro"> · {span(p.now + p.node.skew - s().at_ms)}</span></p>}</Show>
        <Show when={t.error ?? t.result}>{(r) => <p class="ct-task-r" classList={{ bad: !!t.error }}>{r()}</p>}</Show>
        <Show when={t.attempts.length}><details class="ct-over"><summary><FoldIcon open={false} /> {w().tries(t.attempts.length)}</summary><ul class="ct-lines"><For each={t.attempts}>{(a) => <li>{a.way}<span class="micro"> · {[a.conditions, a.seen].filter(Boolean).join(" · ")}</span></li>}</For></ul></details></Show>
        <Show when={!over()}>
          <div class="ct-row">
            <Show when={held()}>{(d) => <Button size="compact" variant="caution" onClick={() => p.onDecision(d())}>{wording.constructs.acts.details}</Button>}</Show>
            <Show when={t.state === "paused" || t.state === "failed"} fallback={<Button size="compact" disabled={p.off} onClick={() => set(t, "pause")}>{w().pause}</Button>}><Button size="compact" disabled={p.off} onClick={() => set(t, "resume")}>{t.state === "failed" ? wording.constructs.acts.retry : w().resume}</Button></Show>
            <Button size="compact" variant="danger" disabled={p.off} confirm={`${lexicon.verbs.confirm}?`} armed={arming.is(t.key)} onBlur={arming.confirm().onBlur} onClick={() => arming.press(t.key, () => set(t, "cancel"))}>{w().cancel}</Button>
            <span class="ct-prio"><IconButton size="compact" variant="quiet" label={w().laterThan} title={w().laterThan} disabled={p.off || t.priority <= 0} onClick={() => set(t, "priority", t.priority - 1)}><Icon name="action.less" /></IconButton><span class="micro">{w().priority(t.priority)}</span><IconButton size="compact" variant="quiet" label={w().sooner} title={w().sooner} disabled={p.off || t.priority >= 9} onClick={() => set(t, "priority", t.priority + 1)}><Icon name="action.add" /></IconButton></span>
          </div>
        </Show>
      </li>
    );
  };
  return (
    <>
      <Show when={got.state === "errored"}><Notice tone="danger">{plain(got.error)}</Notice></Show>
      <Show when={got.state !== "errored" && got.latest && !got.latest.length}><p class="micro">{w().none}</p></Show>
      <ul class="ct-tasks"><For each={by().open}>{(t) => <Row t={t} />}</For></ul>
      <Show when={by().over.length}><details class="ct-over"><summary><FoldIcon open={false} /> {w().over(by().over.length)}</summary><ul class="ct-tasks"><For each={by().over}>{(t) => <Row t={t} />}</For></ul></details></Show>
    </>
  );
}

/** Types into a search and gets the pages of it, the newest search only. */
export function createPages<T>(ask: (query: string, last: T | null) => Promise<{ rows: T[]; more: boolean }>, stamp: () => unknown) {
  const [query, setQuery] = createSignal("");
  const [rows, setRows] = createSignal<T[]>([]);
  const [state, setState] = createSignal<{ more: boolean; busy: boolean; error: string | null; asked: boolean }>({ more: false, busy: false, error: null, asked: false });
  let turn = 0, timer: ReturnType<typeof setTimeout> | undefined;
  const go = async (next: boolean) => {
    const mine = ++turn;
    setState({ ...state(), busy: true });
    try {
      const r = await ask(query().trim(), next ? rows().at(-1) ?? null : null);
      if (mine !== turn) return;
      setRows(next ? [...rows(), ...r.rows] : r.rows);
      setState({ more: r.more, busy: false, error: null, asked: true });
    } catch (e) { if (mine === turn) setState({ ...state(), busy: false, error: plain(e), asked: true }); }
  };
  createEffect(on(stamp, () => void go(false)));
  onCleanup(() => { turn++; clearTimeout(timer); });
  return { query, rows, state, older: () => { if (!state().busy) void go(true); }, type: (v: string) => { setQuery(v); clearTimeout(timer); timer = setTimeout(() => void go(false), 250); } };
}

/** A search field over a list, and its way to older ones. */
export function Pages(p: { of: ReturnType<typeof createPages<any>>; hint: string; none: string; nothing: string; more: string; children: JSX.Element }) {
  const s = () => p.of.state();
  return (
    <>
      <input class="ui-field arc-q wide ct-find" type="search" aria-label={p.hint} placeholder={p.hint} value={p.of.query()} onInput={(e) => p.of.type(e.currentTarget.value)} />
      <Show when={s().error}>{(e) => <Notice tone="danger">{e()}</Notice>}</Show>
      {p.children}
      <Show when={s().asked && !s().error && !p.of.rows().length}><p class="micro ct-note">{p.of.query().trim() ? p.nothing : p.none}</p></Show>
      <Show when={s().more}><div class="ct-row"><Button size="compact" disabled={s().busy} onClick={p.of.older}>{p.more}</Button></div></Show>
    </>
  );
}

const KINDS: readonly RecordKind[] = ["result", "decision", "attempt", "fact", "hold", "end", "postmortem"];

/** What the bot noted (`ledger.search`): its way, not only its runs. Also of one that is gone from the list. */
export function Ledger(p: { node: Pick<ConstructNode, "id" | "skew">; bot: string; stamp: unknown }) {
  const w = () => wording.ledger;
  const [kind, setKind] = createSignal<RecordKind | null>(null);
  const pages = createPages<LedgerRecord>(async (query, last) => {
    const q: LedgerSearch = { bot: p.bot, limit: 40, ...(query ? { query } : {}), ...(kind() ? { kind: kind()! } : {}), ...(last ? { before: last.seq } : {}) };
    const r = await constructCall(p.node.id, "ledger.search", { ...q }) as LedgerPage;
    return { rows: r.records, more: r.more };
  }, () => [p.stamp, kind()]);
  return (
    <Pages of={pages} hint={w().search} none={w().none} nothing={w().nothing} more={w().more}>
      <div class="ct-tags"><For each={KINDS}>{(k) => <Tag selected={kind() === k} onClick={() => setKind(kind() === k ? null : k)}>{w().kinds[k]}</Tag>}</For></div>
      <ol class="ct-log"><For each={pages.rows()}>{(r) => {
        const d = r.data as { way?: string; conditions?: string } | undefined;
        return (
          <li class={`is-${r.kind}`}>
            <span class="micro">{dateOf(r.at_ms - p.node.skew)}</span> <b>{w().kinds[r.kind] ?? r.kind}</b><Show when={r.task}><span class="micro"> {r.task}</span></Show>
            <Show when={r.kind === "attempt" && d?.way}><p>{w().way(d!.way!, d?.conditions ?? "")}</p></Show>
            <Show when={r.text}><p>{r.text}</p></Show>
            <Show when={r.artifact}><p class="micro">{r.artifact}</p></Show>
          </li>
        );
      }}</For></ol>
    </Pages>
  );
}
