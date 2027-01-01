import { For, Show, createEffect, createResource, createSignal, on } from "solid-js";
import { cameTo, endOf, mayApply, parseExamples, took, type Advice, type Compared, type Plan, type Verdict } from "../botAdvice";
import { constructCall } from "../constructStore";
import { plain, type ConstructDetails, type Placed } from "../constructs";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { Badge, Button, FoldIcon, Notice, createArmed, type BadgeTone } from "../ui";

const TONE: Record<Verdict, BadgeTone> = { same: "success", better: "success", other: "warning", worse: "danger", neither: "danger" };
const List = (q: { k: string; v: string[] }) => <Show when={q.v.length}><dt>{q.k}</dt><dd><ul class="ct-lines"><For each={q.v}>{(x) => <li>{x}</li>}</For></ul></dd></Show>;

/**
 * From the advice for one bot to a comparison, to applying it and back (#229). Closed until it is opened, and only then
 * is its node asked. Nothing here goes by itself: a comparison, a new version and the way back are a press each.
 */
export default function BotAdvice(p: { x: Placed; stamp: string | null; off: boolean; onAct: (method: string, params?: Record<string, unknown>) => Promise<unknown> }) {
  const w = () => wording.advice;
  const node = () => p.x.node.id, id = () => p.x.bot.id;
  const call = (method: string, params: Record<string, unknown> = {}) => constructCall(node(), method, { id: id(), ...params });
  const [open, setOpen] = createSignal(false);
  const [turn, setTurn] = createSignal(0);
  const [got] = createResource(() => (open() && p.stamp !== null ? [p.stamp, turn()] as const : null), async () => (await call("advise")) as Advice);
  const a = () => (got.state === "errored" ? undefined : got.latest);
  const [plan, setPlan] = createSignal<Plan | null>(null);
  /** The examples as the user left them; `null`: those of its node. */
  const [typed, setTyped] = createSignal<string | null>(null);
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  /** The version that ran before the draft became one. */
  const [before, setBefore] = createSignal<number | null>(null);
  const arming = createArmed<string>({ timeoutMs: 3000 });
  // What was planned for one draft says nothing of another one.
  createEffect(on(() => a()?.id, (now, had) => { if (had === undefined || now === had) return; setPlan(null); setTyped(null); arming.disarm(); if (before() === null && !busy()) setError(w().changed); }));

  const doing = async (work: () => Promise<unknown>) => {
    if (busy()) return;
    setBusy(true); setError(null);
    try { await work(); } catch (e) { setError(plain(e)); } finally { setBusy(false); setTurn(turn() + 1); }
  };
  const examples = () => { const t = typed(); if (t === null) return plan()?.examples; const e = parseExamples(t); if (typeof e === "string") throw new Error(e); return e; };
  const look = () => doing(async () => {
    const r = (await call("compare", { draft: a()!.id, examples: examples() })) as { plan: Plan };
    setPlan(r.plan); setTyped(null);
  });
  const start = () => doing(async () => {
    const r = (await p.onAct("compare", { draft: a()!.id, examples: plan()!.examples, confirm: true })) as boolean;
    if (r) setPlan(null);
  });
  const say = (declined: boolean) => doing(() => call("advise", { draft: a()!.id, declined }));
  const apply = () => doing(async () => {
    const read = a()!;
    // An event raises the revision too: what counts is that the advice is still the one that was read.
    const now = (await call("advise")) as Advice;
    if (now.id !== read.id || !now.draft || !mayApply(now.comparison)) throw new Error(w().changed);
    if (!(await p.onAct("update", { revision: now.from.revision, spec: now.draft }))) return;
    const d = (await call("get")) as ConstructDetails;
    setBefore(now.from.version);
    // With a right it did not have, it waits for the user's yes above, and that one tries it.
    if (d.last_version > now.from.version && !d.asks.some((x) => x.version === d.last_version)) await p.onAct("trial", { version: d.last_version, apply: true });
  });
  const off = () => p.off || busy();
  const result = () => a()?.comparison ?? null;
  const runs = () => result()?.state === "running";

  const Line = (q: { l: Compared }) => (
    <li class="ct-task">
      <div class="ct-task-h"><Badge size="compact" tone={TONE[q.l.verdict]}>{w().verdicts[q.l.verdict]}</Badge><b>{q.l.key}</b><Show when={!q.l.judged}><Badge size="compact" tone="neutral">{w().notJudged}</Badge></Show></div>
      <Show when={q.l.missed}><p class="ct-task-r bad">{w().missed}</p></Show>
      <dl class="ct-facts ba-sides"><dt>{w().asItIs}</dt><dd>{cameTo(q.l.from)}</dd><dt>{w().draft}</dt><dd>{cameTo(q.l.to)}</dd></dl>
    </li>
  );
  const PlanBox = (q: { v: Plan }) => (
    <div class="ba-plan" role="group" aria-label={w().plan}>
      <Show when={!q.v.can}><Notice tone="warning"><p><b>{w().cannot}</b></p><ul class="ct-wants"><For each={q.v.why}>{(x) => <li>{x}</li>}</For></ul><p>{w().cannotHint}</p></Notice></Show>
      <dl class="ct-facts">
        <dt>{w().costs}</dt><dd>{w().callsOf(q.v.calls, q.v.examples.length)}{q.v.whole ? ` ${w().wholeCalls}` : ""}</dd>
        <dt>{w().today}</dt><dd>{w().dayOf(q.v.used, q.v.per_day, q.v.keeps)}</dd>
        <dt>{w().safe}</dt><dd>{q.v.whole ? w().safeWhole : w().safeAsk}</dd>
      </dl>
      <Show when={q.v.unjudged}><p class="ct-text">{w().unjudged(q.v.unjudged)}</p></Show>
      <details class="ct-over ba-examples"><summary><FoldIcon open={false} /> {w().examples(q.v.examples.length)}</summary>
        <p class="micro ct-note">{w().examplesHint}{q.v.servers.length ? ` ${w().answersFor(q.v.servers.join(", "))}` : ""}</p>
        <textarea class="ui-field arc-q wide ct-wish" rows={8} spellcheck={false} aria-label={w().examplesLabel} value={typed() ?? JSON.stringify(q.v.examples, null, 2)} onInput={(e) => setTyped(e.currentTarget.value)} />
        <div class="ct-row"><Button size="compact" disabled={off() || typed() === null} onClick={() => void look()}>{w().readExamples}</Button></div>
      </details>
      <div class="ct-row"><Button size="compact" variant="success" disabled={off() || !q.v.can || typed() !== null} onClick={(e) => { if (e.detail < 2) void start(); }}>{w().start}</Button><Button size="compact" variant="quiet" onClick={() => { setPlan(null); setTyped(null); }}>{lexicon.verbs.cancel}</Button></div>
    </div>
  );
  return (
    <details class="ct-over ba" data-advice={a()?.is} onToggle={(e) => { if (e.target === e.currentTarget) setOpen(e.currentTarget.open); }}>
      <summary><FoldIcon open={false} /> {w().title}</summary>
      <Show when={got.state === "errored"}><Notice tone="danger">{plain(got.error)}</Notice></Show>
      <Show when={error()}>{(e) => <Notice tone="danger"><span role="alert">{e()}</span></Notice>}</Show>
      <Show when={before() !== null && p.x.bot.version !== before()}>
        <Notice tone="success"><p>{w().applied(p.x.bot.version, before()!)}</p><Button size="compact" disabled={off()} onClick={() => { const v = before()!; void doing(async () => { if (await p.onAct("use", { version: v, revision: p.x.bot.revision })) setBefore(null); }); }}>{wording.constructs.useVersion(before()!)}</Button></Notice>
      </Show>
      <Show when={before() !== null && p.x.bot.version === before() && p.x.bot.trial === "failed"}><Notice tone="danger">{w().trialFailed(before()!)}</Notice></Show>
      <Show when={a()} fallback={<Show when={got.loading}><p class="micro">{w().reads}</p></Show>}>{(v) => (
        <Show when={!v().declined} fallback={<div class="ct-row"><span class="ct-note">{w().declined}</span><Button size="compact" disabled={off()} onClick={() => void say(false)}>{w().showAgain}</Button></div>}>
          <p class="ct-text">{w().is[v().is]}</p>
          <dl class="ct-facts">
            <List k={w().changes} v={v().changes} />
            <List k={w().byHand} v={v().words} />
            <List k={w().risks} v={v().risks} />
            <List k={w().gaps} v={v().gaps} />
            <List k={w().basis} v={v().basis} />
          </dl>
          <Show when={v().draft}>
            <h5>{w().comparison}</h5>
            <Show when={result()} fallback={<p class="ct-text">{w().notCompared}</p>}>{(c) => (
              <div class="ba-result">
                <p class="ct-text ct-now" role="status"><Badge size="compact" tone={endOf(c()).tone}>{w().states[c().state === "done" && !c().may_apply ? "worse" : c().state]}</Badge><span>{endOf(c()).text}</span></p>
                <Show when={c().lines.length}>
                  <ul class="ct-tasks"><For each={c().lines}>{(l) => <Line l={l} />}</For></ul>
                </Show>
                <Show when={c().state === "done"}><dl class="ct-facts"><dt>{w().inAll(w().asItIs)}</dt><dd>{took(c().from)}</dd><dt>{w().inAll(w().draft)}</dt><dd>{took(c().to)}</dd></dl></Show>
              </div>
            )}</Show>
            <Show when={plan()}>{(x) => <PlanBox v={x()} />}</Show>
            <Show when={!runs()}>
              <Show when={!plan()}><div class="ct-row"><Button size="compact" disabled={off()} onClick={() => void look()}>{result() ? w().compareAgain : w().compare}</Button><span class="micro ct-note">{w().compareHint}</span></div></Show>
              <h5>{w().yours}</h5>
              <p class="ct-text">{mayApply(result()) ? w().applyHint(v().from.version) : w().mayNot}</p>
              <div class="ct-row">
                <Button size="compact" variant="success" disabled={off() || !mayApply(result())} confirm={`${lexicon.verbs.confirm}?`} armed={arming.is(v().id)} onBlur={arming.confirm().onBlur} onClick={() => arming.press(v().id, () => void apply())}>{w().apply}</Button>
                <Button size="compact" variant="quiet" disabled={off()} onClick={() => void say(true)}>{w().decline}</Button>
              </div>
            </Show>
          </Show>
          <Show when={!v().draft && v().is === "words"}><div class="ct-row"><Button size="compact" variant="quiet" disabled={off()} onClick={() => void say(true)}>{w().decline}</Button></div></Show>
        </Show>
      )}</Show>
    </details>
  );
}
