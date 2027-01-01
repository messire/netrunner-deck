import { For, Show, createMemo, createSignal, type JSX } from "solid-js";
import { api } from "../api";
import { callText, dateOf, plain, span, type ConstructNode, type Hold } from "../constructs";
import { Unanswered, type Constructs as Store } from "../constructStore";
import { blockOf, laterAt, sorted, waitingFor, type Decision, type LaterChoice, type Settled } from "../decisions";
import { kept } from "../kept";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { tagId } from "../servers";
import { Badge, Button, Dialog, FoldIcon, Notice, StateIcon } from "../ui";

const LATER: readonly LaterChoice[] = ["hour", "morning", "monday", "open"];

/** What a settled one came to, and by whom. */
const outcomeOf = (s: Pick<Settled, "mine" | "state">) => { const w = wording.decide, how = s.state && s.state !== "open" ? w.states[s.state] ?? s.state : null; return s.mine ? w.byYou(how) : w.elsewhere(how); };

/** A fold with a number that starts closed, for what needs nothing now. */
function Apart(p: { label: string; hint?: string; open?: boolean; children: JSX.Element }) {
  const [open, setOpen] = createSignal(!!p.open);
  return (
    <section class="ct-group" aria-label={p.label}>
      <button type="button" class="ct-gh" aria-expanded={open()} onClick={() => setOpen(!open())}><FoldIcon open={open()} /> {p.label}</button>
      <Show when={open()}><Show when={p.hint}>{(h) => <p class="micro ct-note">{h()}</p>}</Show>{p.children}</Show>
    </section>
  );
}

/** What waits for the user over every node (#121): one row each, the most urgent first. */
export function Decisions(p: { store: Store; now: number; onOpen: (d: Decision) => void; onBot: (id: string) => void }) {
  const w = () => wording.decide;
  const rows = kept(() => p.store.decisions(), "id");
  const by = createMemo(() => sorted(rows(), p.now));
  const settled = kept(() => p.store.settled().map((s) => ({ id: s.d.id, ...s })), "id");
  const others = kept(() => waitingFor(p.store.nodes()), "id");

  const Row = (q: { d: Decision; over?: string }) => {
    const left = () => (q.d.due === null ? null : q.d.due - p.now);
    const urgent = () => left() !== null && left()! < 24 * 3_600_000;
    return (
      <button type="button" class={`dc ui-row is-${q.d.state}`} classList={{ "is-attention": q.d.state === "now", "is-error": urgent() && !q.over, over: !!q.over }} data-decision={q.d.id} title={q.d.ask} onClick={(e) => { if (e.detail < 2) p.onOpen(q.d); }}>
        <span class="dc-h"><StateIcon state={q.over ? "done" : q.d.state === "now" ? "input" : q.d.state === "lost" ? "lost" : "paused"} /><b>{w().kinds[q.d.kind]}</b>
          <Show when={!q.over && left() !== null}><Badge size="compact" tone={urgent() ? "danger" : "neutral"}>{left()! < 0 ? w().overdue : w().due(span(left()!))}</Badge></Show>
          <Show when={q.d.at_ms}>{(at) => <span class="dc-t">{span(p.now - at())}</span>}</Show></span>
        <span class="dc-a" classList={{ mono: q.d.kind === "call" }}>{q.d.ask}</span>
        <span class="dc-w">{[q.d.botName, q.d.nodeName, q.d.hold?.task].filter(Boolean).join(" · ")}</span>
        <Show when={q.over}>{(t) => <span class="dc-o">{t()}</span>}</Show>
      </button>
    );
  };

  return (
    <>
      <For each={settled()}>{(s) => <Row d={s.d} over={outcomeOf(s)} />}</For>
      <For each={by().now}>{(d) => <Row d={d} />}</For>
      <Show when={!by().now.length && !settled().length}><div class="hk-empty">{lexicon.flavor.allQuiet}<br />{w().quietHint}</div></Show>
      <Show when={by().later.length}><Apart label={w().putOff(by().later.length)}><For each={by().later}>{(d) => <Row d={d} />}</For></Apart></Show>
      <Show when={by().lost.length}><Apart label={w().lost(by().lost.length)} hint={w().lostHint} open><For each={by().lost}>{(d) => <Row d={d} />}</For></Apart></Show>
      <Show when={others().length}>
        <Apart label={w().others(others().length)} hint={w().othersHint}>
          <For each={others()}>{(o) => (
            <button type="button" class="dc is-other ui-row" onClick={() => p.onBot(o.id)}><span class="dc-a">{o.what}</span><span class="dc-w">{o.x.bot.name} · {o.x.node.name}</span></button>
          )}</For>
        </Apart>
      </Show>
    </>
  );
}

/**
 * One question, opened. `d` is what the user reads: it stays as it was, and an answer goes out for exactly that. Whatever
 * the list says meanwhile only locks the buttons.
 */
export function DecisionBox(p: { d: Decision; /** By question. */ drafts: Map<string, string>; store: Store; now: number; onAgain: (d: Decision) => void; onClose: () => void; onTask: (d: Decision) => void; onOpenPane: (pane: string) => void; hasPane: (pane: string) => boolean }) {
  const w = () => wording.decide;
  const h = (): Hold => p.d.hold!;
  const node = (): ConstructNode | undefined => p.store.nodes().find((n) => n.id === p.d.node);
  let first!: HTMLElement;
  const [text, setText] = createSignal(p.drafts.get(p.d.id) ?? "");
  const write = (s: string) => { setText(s); if (s) p.drafts.set(p.d.id, s); else p.drafts.delete(p.d.id); };
  const [putOff, setPutOff] = createSignal(false);
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<unknown>(null);
  // What the node refused stands until the user reads it again.
  const block = () => { const e = error(); return blockOf(p.d, p.store.nodes()) ?? (e instanceof Unanswered ? e.why : null); };
  const current = () => p.store.decisions().find((x) => x.id === p.d.id);
  const over = () => p.store.settled().find((s) => s.d.id === p.d.id);
  const off = () => busy() || block() !== null;
  const words = () => text().trim();
  const send = async (answer: "allow_once" | "decline" | "reply" | "later", until_ms?: number) => {
    if (off() || (answer === "reply" && !words()) || (answer === "allow_once" && words())) return;
    setBusy(true); setError(null);
    try {
      await p.store.answer(p.d, { answer, ...(words() && answer !== "later" ? { text: words() } : {}), ...(until_ms === undefined ? {} : { until_ms }) });
      if (answer !== "later") p.drafts.delete(p.d.id);
      p.onClose();
    } catch (e) { setError(() => e); setBusy(false); }
  };
  const Fact = (q: { k: string; v: string | null | undefined }) => <Show when={q.v}><dt>{q.k}</dt><dd>{q.v}</dd></Show>;
  const link = () => (/^https?:\/\//.test(h().thread ?? "") ? h().thread! : null);
  const pane = () => { const id = h().who ? tagId(p.d.node, h().who!) : null; return id && p.hasPane(id) ? id : null; };
  return (
    <Dialog size="wide" class="ct-box dc-box" tone="warning" icon="state.input" label={`${w().kinds[p.d.kind]} · ${p.d.botName}`} title={`${w().kinds[p.d.kind]}`} crumb={`${p.d.botName} · ${p.d.nodeName} · ${h().id}`} busy={busy()} dismiss="press"
      onClose={() => p.onClose()} initialFocus={() => first}
      onKey={(e) => { if (e.key === "Enter" && (e as KeyboardEvent).ctrlKey && words()) { void send("reply"); return true; } }}
      actions={<Show when={!putOff()} fallback={<>
        <span class="micro">{w().laterTitle}</span><span class="sp" />
        <For each={LATER}>{(c) => <Button disabled={off()} onClick={(e) => { if (e.detail > 1) return; const at = laterAt(c, Date.now()); void send("later", at === null ? undefined : at + (node()?.skew ?? 0)); }}>{w().laterIn[c]}</Button>}</For>
        <Button variant="quiet" onClick={() => setPutOff(false)}>{lexicon.verbs.cancel}</Button>
      </>}>
        <Button keyName="Esc" variant="quiet" onClick={() => p.onClose()}>{lexicon.verbs.close}</Button><span class="sp" />
        <Button disabled={off()} onClick={() => setPutOff(true)}>{w().later}</Button>
        <Button variant="caution" disabled={off()} onClick={() => void send("decline")}>{w().decline}</Button>
        <Button keyName="Ctrl+Enter" variant={p.d.kind === "call" ? "secondary" : "primary"} disabled={off() || !words()} title={words() ? undefined : w().needsWords} onClick={() => void send("reply")}>{w().answer}</Button>
        <Show when={p.d.kind === "call"}><Button variant="success" disabled={off() || !!words()} title={words() ? w().allowHasWords : undefined} onClick={() => void send("allow_once")}>{w().allowOnce}</Button></Show>
      </Show>}>
      <div class="ct-body">
        <Show when={block()}>{(b) => (
          <Notice tone="warning">
            <p role="alert">{w().blocks[b()]}<Show when={b() === "gone" && over()}>{(s) => <> <b>{outcomeOf(s())}.</b></>}</Show></p>
            <Show when={b() === "changed" && current()}>{(c) => <Button size="compact" onClick={() => p.onAgain(c())}>{w().again}</Button>}</Show>
          </Notice>
        )}</Show>
        <Show when={error() && !(error() instanceof Unanswered)}><Notice tone="danger"><span role="alert">{plain(error())}</span></Notice></Show>

        <h4>{p.d.kind === "call" ? w().why : w().theQuestion}</h4>
        <p class="ct-text">{p.d.kind === "call" ? h().risk || h().rule : p.d.ask}</p>
        <Show when={p.d.kind === "call"}>
          <h4>{w().exact}</h4>
          <pre class="dc-call" tabindex="0" ref={(el) => (first = el)} aria-label={w().exact}>{callText(h())}</pre>
        </Show>
        <dl class="ct-facts">
          <Show when={p.d.kind === "call"}><Fact k={w().tool} v={h().tool} /></Show>
          <Fact k={w().folder} v={h().cwd} />
          <Fact k={w().taskOf} v={h().task} />
          <Fact k={w().dueAt} v={p.d.due === null ? null : dateOf(p.d.due)} />
          <Fact k={w().asked} v={p.d.at_ms === null ? null : `${dateOf(p.d.at_ms)} · ${span(p.now - p.d.at_ms)}`} />
          <Fact k={w().askedBefore} v={h().before} />
          <Fact k={w().putOffTo} v={h().state === "later" && h().until_ms ? dateOf(h().until_ms! - (node()?.skew ?? 0)) : null} />
          <Fact k={w().thread} v={link() ? null : h().thread} />
        </dl>
        <Show when={h().advice || h().consequence}>
          <section class="dc-own" aria-label={w().ownWords}>
            <h4>{w().ownWords}</h4>
            <dl class="ct-facts"><Fact k={w().advice} v={h().advice} /><Fact k={w().consequence} v={h().consequence} /></dl>
            <p class="micro">{w().ownWordsHint}</p>
          </section>
        </Show>
        <h4>{p.d.kind === "call" ? w().scope : w().scopeAnswer}</h4>
        <p class="ct-text">{w().scopes[h().kind]}</p>
        <Show when={h().bot_version !== p.d.version}><p class="micro">{w().oldVersion(h().bot_version, p.d.version)}</p></Show>
        <div class="ct-row dc-go">
          <Button size="compact" onClick={() => p.onTask(p.d)}>{h().task ? w().openTask : w().openBot}</Button>
          <Show when={pane()}>{(id) => <Button size="compact" onClick={() => { p.onClose(); p.onOpenPane(id()); }}>{w().openRun}</Button>}</Show>
          <Show when={link()}>{(url) => <Button size="compact" title={url()} onClick={() => void api.openExternal(url()).catch((e) => setError(() => e))}>{w().openThread}</Button>}</Show>
        </div>
        <label class="dc-words"><span class="ct-k">{w().words}</span>
          <textarea ref={(el) => { if (p.d.kind !== "call") first = el; }} class="ui-field arc-q wide" rows={2} disabled={off()} placeholder={p.d.kind === "call" ? w().wordsCall : w().wordsQuestion} value={text()} onInput={(e) => write(e.currentTarget.value)} />
        </label>
      </div>
    </Dialog>
  );
}
