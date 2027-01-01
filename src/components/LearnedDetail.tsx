import { For, Show, createEffect, createSignal, onCleanup } from "solid-js";
import { createStore, unwrap } from "solid-js/store";
import type { Learned, LearnedShow, LearnedStep } from "../catalog";
import { isAway, isMoved, learnedOut, stepWith } from "../catalogRules";
import type { Catalog } from "../catalogStore";
import { dateOf, plain } from "../constructs";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { createPart, orch } from "../orchPart";
import { Badge, Button, createArmed, Dialog, Icon, IconButton, Notice } from "../ui";
import { Fact, Lost, OriginText, Sect, Uses } from "./OrchParts";
import { Field } from "./RoleForm";

const isConflict = (e: unknown) => /\b(conflict|stale)\b/.test(String(e));
const Step = (p: { s: LearnedStep }) => <>{p.s.text}<Show when={p.s.command}>{(c) => <pre class="tk-proof">{c()}</pre>}</Show><p class="micro">{p.s.call ? wording.catalog.seenDone : wording.catalog.notSeen}</p></>;

/** One learned thing, opened (#142): by what it is known, what is a fact and whose words it is, what is a guess, what helped and whether that was seen. */
export default function LearnedDetail(p: { node: string; nodeName: string; id: string; cat: Catalog; onTask: (id: string) => void; onGone: () => void }) {
  const w = () => wording.catalog;
  const show = createPart(() => `${p.node}|${p.id}`, () => orch<LearnedShow>(p.node, "learn.show", { id: p.id }), 15_000);
  const [busy, setBusy] = createSignal(false), [error, setError] = createSignal<string | null>(null), [editing, setEditing] = createSignal<LearnedShow | null>(null);
  /** What the user reads: it stays as it was opened, a script too, and a yes is for exactly that. */
  const [read, setRead] = createSignal<LearnedShow | undefined>();
  createEffect(() => { const d = show.data(); if (d && !read()) setRead(d); });
  const moved = () => { const a = read(), b = show.data(); return !!a && !!b && isMoved(a, b); };
  const take = (d: LearnedShow) => { show.put(d); setRead(d); };
  let alive = true;
  onCleanup(() => { alive = false; });
  const arming = createArmed<string>();
  const run = async (work: () => Promise<void>) => {
    if (busy()) return;
    setBusy(true); setError(null);
    try { await work(); } catch (e) { setError(isConflict(e) ? w().conflict : plain(e)); void show.again(); } finally { setBusy(false); void p.cat.again(p.node, ["learned"]); }
  };
  const approve = (x: LearnedShow) => void run(async () => take(await orch<LearnedShow>(p.node, "learn.approve", { id: p.id, revision: x.item.revision })));
  return (
    <Show when={read()} fallback={<Lost part={show.part()} />}>{(x) => {
      const b = () => x().version.body, item = () => x().item;
      return (
        <div class="cv-d" data-learned={item().id}>
          <div class="hvh"><div class="hvh-l"><div class="hvh-t"><span class="nm">{item().title}</span><Badge tone={item().state === "active" ? "success" : "neutral"}>{w().states[item().state]}</Badge></div><div class="hvh-p">{item().id} · {p.nodeName}</div></div></div>
          <div class="cv-acts">
            <Show when={item().state === "draft" || item().state === "validated"}><Button size="compact" variant="success" disabled={busy() || moved()} title={w().approveHint} onClick={() => approve(x())}>{b().script ? w().approveScript : w().approve}</Button></Show>
            <Button size="compact" disabled={busy() || moved() || isAway(item())} onClick={() => setEditing(structuredClone(x()))}>{w().edit}</Button>
            <Button size="compact" variant="danger" disabled={busy() || moved()} title={w().forgetHint} confirm={w().sure} armed={arming.is("delete")} {...arming.confirm()} onClick={() => arming.press("delete", () => void run(async () => { await orch(p.node, "learn.delete", { id: p.id, revision: item().revision }); if (alive) p.onGone(); }))}>{lexicon.verbs.delete}</Button>
          </div>
          <Show when={error()}>{(e) => <Notice tone="danger"><span role="alert">{e()}</span></Notice>}</Show>
          <Show when={moved()}><Notice tone="warning"><p role="alert">{w().movedOn}</p><Button size="compact" onClick={() => setRead(show.data())}>{w().readAgain}</Button></Notice></Show>
          <Lost part={show.part()} />
          <p class="ct-text">{w().version(x().version.n)} · <OriginText o={x().version.origin} onTask={p.onTask} /> · {dateOf(x().version.at_ms)}</p>
          <Show when={x().version.note}>{(t) => <p class="ct-text">{w().because(t())}</p>}</Show>
          <Show when={item().why}>{(t) => <p class="ct-text">{w().stateWhy(w().states[item().state], t())}</p>}</Show>
          <Show when={b().script}>{(s) => <Sect title={w().script}><Notice tone="warning">{w().scriptHint}</Notice><pre class="dc-call" tabindex="0" aria-label={w().script}>{s()}</pre></Sect>}</Show>
          <Sect title={w().signs}><ul class="ct-lines"><For each={b().signs}>{(t) => <li>{t}</li>}</For></ul></Sect>
          <Show when={b().steps.length}><Sect title={w().steps}><ol class="ct-log"><For each={b().steps}>{(s) => <li classList={{ "is-hold": !s.call }}><Step s={s} /></li>}</For></ol></Sect></Show>
          <Show when={b().check}>{(c) => <Sect title={w().check}><Step s={c()} /></Sect>}</Show>
          <Show when={b().facts.length}><Sect title={w().facts}><ul class="ct-log"><For each={b().facts}>{(f) => <li>{f.quoted ? <q>{f.text}</q> : f.text}<p class="micro">{f.quoted ? w().quoted(f.source) : w().from(f.source)}</p></li>}</For></ul></Sect></Show>
          <Show when={b().hypotheses.length}><Sect title={w().guesses}><p class="micro">{w().guessesHint}</p><ul class="ct-lines"><For each={b().hypotheses}>{(t) => <li>{t}</li>}</For></ul></Sect></Show>
          <dl class="ct-facts"><Fact k={w().scope}>{b().scope ?? w().everywhere}</Fact><Show when={b().versions.length}><Fact k={w().forVersions}>{b().versions.join(", ")}</Fact></Show></dl>
          <Sect title={w().tried}><Show when={x().tried.length} fallback={<p class="ct-text">{w().triedNone}</p>}><ul class="ct-log"><For each={x().tried}>{(t) => <li>{w().cases[t.case]} <Badge size="compact" tone={t.ok ? "success" : "danger"}>{t.ok ? w().wentWell : w().wentWrong}</Badge><p class="micro">{t.seen}</p></li>}</For></ul></Show></Sect>
          <Sect title={w().uses}><Uses uses={item().uses} onTask={p.onTask} /></Sect>
          <Show when={editing()} keyed>{(of) => <LearnedForm node={p.node} of={of} onClose={() => setEditing(null)} onDone={(d) => { setEditing(null); take(d); void p.cat.again(p.node, ["learned"]); }} />}</Show>
        </div>
      );
    }}</Show>
  );
}

function LearnedForm(p: { node: string; of: LearnedShow; onDone: (d: LearnedShow) => void; onClose: () => void }) {
  const w = () => wording.catalog;
  const { kind: _, ...was } = p.of.version.body;
  const [x, set] = createStore<Learned>(structuredClone(was));
  /** Beside each step the one it was, for its proof. */
  const [wasStep, setWasStep] = createSignal<(LearnedStep | undefined)[]>(was.steps);
  const [note, setNote] = createSignal(""), [busy, setBusy] = createSignal(false), [error, setError] = createSignal<string | null>(null);
  const out = () => learnedOut(JSON.parse(JSON.stringify(x)) as Learned);
  const wrong = () => (!out().signs.length ? w().needsSign : JSON.stringify(out()) === JSON.stringify(learnedOut(was)) ? w().nothingChanged : null);
  const send = async () => {
    if (busy() || wrong()) return;
    setBusy(true); setError(null);
    try { p.onDone(await orch<LearnedShow>(p.node, "learn.edit", { id: p.of.item.id, revision: p.of.item.revision, note: note().trim(), item: out() })); } catch (e) { setError(isConflict(e) ? w().conflictForm : plain(e)); setBusy(false); }
  };
  const step = (i: number, c: { text?: string; command?: string }) => set("steps", i, stepWith({ ...unwrap(x.steps[i]) }, c, wasStep()[i]));
  const drop = (i: number) => { set("steps", x.steps.filter((_, j) => j !== i)); setWasStep(wasStep().filter((_, j) => j !== i)); };
  let first!: HTMLInputElement;
  const Lines = (q: { k: "signs" | "versions" | "hypotheses"; rows: number }) => <textarea class="ui-field arc-q wide" rows={q.rows} value={x[q.k].join("\n")} disabled={busy()} onInput={(e) => set(q.k, e.currentTarget.value.split("\n"))} />;
  return (
    <Dialog size="wide" class="ct-box cv-form" icon="action.edit" label={w().editTitle(p.of.item.title)} title={`${w().editTitle(p.of.item.title)}`} busy={busy()} dismiss="press" onClose={() => p.onClose()} initialFocus={() => first}
      actions={<><span class="micro">{wrong()}</span><span class="sp" /><Button keyName="Esc" onClick={() => p.onClose()}>{lexicon.verbs.cancel}</Button><Button variant="primary" disabled={busy() || wrong() !== null} onClick={() => void send()}>{w().saveVersion(p.of.item.last + 1)}</Button></>}>
      <div class="ct-body">
        <Show when={error()}>{(e) => <Notice tone="danger"><span role="alert">{e()}</span></Notice>}</Show>
        <Field label={w().note} hint={w().noteHint}><input class="ui-field arc-q wide" ref={(el) => (first = el)} value={note()} disabled={busy()} onInput={(e) => setNote(e.currentTarget.value)} /></Field>
        <Field label={w().signs} hint={w().onePerLine}><Lines k="signs" rows={3} /></Field>
        <Sect title={w().steps}>
          <p class="micro">{w().stepsHint}</p>
          <For each={x.steps}>{(s, i) => (
            <div class="cv-step"><div>
              <input class="ui-field arc-q wide" aria-label={w().stepText} placeholder={w().stepText} value={s.text} disabled={busy()} onInput={(e) => step(i(), { text: e.currentTarget.value })} />
              <input class="ui-field arc-q wide cv-code" aria-label={w().stepCommand} placeholder={w().stepCommand} value={s.command ?? ""} disabled={busy()} onInput={(e) => step(i(), { command: e.currentTarget.value })} />
              <span class="micro">{s.call ? w().seenDone : w().notSeen}</span></div>
              <IconButton size="compact" variant="quiet" label={w().removeStep(i() + 1)} disabled={busy()} onClick={() => drop(i())}><Icon name="action.remove" /></IconButton></div>
          )}</For>
          <Button size="compact" icon={<Icon name="action.add" />} disabled={busy()} onClick={() => set("steps", x.steps.length, { text: "", command: null, call: null })}>{w().addStep}</Button>
        </Sect>
        <Show when={x.facts.length}><Sect title={w().facts}><For each={x.facts}>{(f, i) => (
          <div class="cv-step"><div><span>{f.text}</span><span class="micro">{f.quoted ? w().quoted(f.source) : w().from(f.source)}</span></div><IconButton size="compact" variant="quiet" label={w().removeFact(i() + 1)} disabled={busy()} onClick={() => set("facts", x.facts.filter((_, j) => j !== i()))}><Icon name="action.remove" /></IconButton></div>
        )}</For></Sect></Show>
        <Field label={w().guesses} hint={w().onePerLine}><Lines k="hypotheses" rows={2} /></Field>
        <Field label={w().forVersions} hint={w().onePerLine}><Lines k="versions" rows={2} /></Field>
        <Field label={w().scope} hint={w().scopeHint}><input class="ui-field arc-q wide" value={x.scope ?? ""} disabled={busy()} onInput={(e) => set("scope", e.currentTarget.value)} /></Field>
        <Show when={was.script}><Field label={w().script}><textarea class="ui-field arc-q wide cv-code" rows={6} value={x.script ?? ""} disabled={busy()} onInput={(e) => set("script", e.currentTarget.value)} /></Field></Show>
      </div>
    </Dialog>
  );
}
