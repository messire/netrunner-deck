import { For, Show, createSignal } from "solid-js";
import { callText, dateOf, plain, span } from "../constructs";
import { laterAt, type LaterChoice } from "../decisions";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { holdBlock, type HoldBlock, type PlacedTask } from "../taskRules";
import type { Tasks } from "../taskStore";
import type { TaskHold } from "../tasks";
import { Button, Dialog, Notice } from "../ui";

const LATER: readonly LaterChoice[] = ["hour", "morning", "monday", "open"];

/**
 * One question of a task, opened (#142); the same as a bot's (`DecisionBox`). `hold` is what the user reads: it stays as it
 * was, and an answer goes out for exactly that. Whatever the list says meanwhile only locks the buttons.
 */
export function HoldBox(p: { hold: TaskHold; of: Pick<PlacedTask, "node" | "nodeName" | "skew"> & { title: string }; /** By question. */ drafts: Map<string, string>; store: Tasks; now: number; onAgain: (h: TaskHold) => void; onClose: () => void }) {
  const w = () => wording.decide;
  const key = () => `${p.of.node}|${p.hold.subject.of === "task" ? p.hold.subject.task : ""}|${p.hold.id}`;
  const node = () => p.store.nodes().find((n) => n.id === p.of.node);
  let first!: HTMLElement;
  const [text, setText] = createSignal(p.drafts.get(key()) ?? "");
  const write = (s: string) => { setText(s); if (s) p.drafts.set(key(), s); else p.drafts.delete(key()); };
  const [putOff, setPutOff] = createSignal(false), [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null), [refused, setRefused] = createSignal<HoldBlock | null>(null);
  const block = () => holdBlock(p.hold, node()) ?? refused();
  const current = () => node()?.holds.find((h) => h.id === p.hold.id && h.seq !== p.hold.seq);
  const off = () => busy() || block() !== null;
  const words = () => text().trim();
  const send = async (answer: "allow_once" | "decline" | "reply" | "later", until_ms?: number) => {
    if (off() || (answer === "reply" && !words()) || (answer === "allow_once" && words())) return;
    setBusy(true); setError(null);
    try {
      await p.store.answer(p.of.node, p.hold, { answer, ...(words() && answer !== "later" ? { text: words() } : {}), ...(until_ms === undefined ? {} : { until_ms }) });
      if (answer !== "later") p.drafts.delete(key());
      p.onClose();
    } catch (e) { if (/\b(conflict|stale)\b/.test(String(e))) setRefused("changed"); else if (/\balready_answered\b/.test(String(e))) setRefused("gone"); else setError(plain(e)); setBusy(false); }
  };
  const Fact = (q: { k: string; v: string | null | undefined }) => <Show when={q.v}><dt>{q.k}</dt><dd>{q.v}</dd></Show>;
  const call = () => p.hold.kind === "call";
  const asked = () => { const q = p.hold.call.question; return typeof q === "string" ? q : p.hold.risk || callText(p.hold); };
  return (
    <Dialog size="wide" class="ct-box dc-box" tone="warning" icon="state.input" label={`${w().kinds[p.hold.kind]} · ${p.of.title}`} title={`${w().kinds[p.hold.kind]}`} crumb={`${p.of.title} · ${p.of.nodeName} · ${p.hold.id}`} busy={busy()} dismiss="press"
      onClose={() => p.onClose()} initialFocus={() => first}
      onKey={(e) => { if (e.key === "Enter" && (e as KeyboardEvent).ctrlKey && words()) { void send("reply"); return true; } }}
      actions={<Show when={!putOff()} fallback={<>
        <span class="micro">{w().laterTitle}</span><span class="sp" />
        <For each={LATER}>{(c) => <Button disabled={off()} onClick={(e) => { if (e.detail > 1) return; const at = laterAt(c, Date.now()); void send("later", at === null ? undefined : at + p.of.skew); }}>{w().laterIn[c]}</Button>}</For>
        <Button variant="quiet" onClick={() => setPutOff(false)}>{lexicon.verbs.cancel}</Button>
      </>}>
        <Button keyName="Esc" variant="quiet" onClick={() => p.onClose()}>{lexicon.verbs.close}</Button><span class="sp" />
        <Button disabled={off()} onClick={() => setPutOff(true)}>{w().later}</Button>
        <Button variant="caution" disabled={off()} onClick={() => void send("decline")}>{w().decline}</Button>
        <Button keyName="Ctrl+Enter" variant={call() ? "secondary" : "primary"} disabled={off() || !words()} title={words() ? undefined : w().needsWords} onClick={() => void send("reply")}>{w().answer}</Button>
        <Show when={call()}><Button variant="success" disabled={off() || !!words()} title={words() ? w().allowHasWords : undefined} onClick={() => void send("allow_once")}>{w().allowOnce}</Button></Show>
      </Show>}>
      <div class="ct-body">
        <Show when={block()}>{(b) => (
          <Notice tone="warning">
            <p role="alert">{w().blocks[b()]}</p>
            <Show when={b() === "changed" && current()}>{(c) => <Button size="compact" onClick={() => p.onAgain(c())}>{w().again}</Button>}</Show>
          </Notice>
        )}</Show>
        <Show when={error()}>{(e) => <Notice tone="danger"><span role="alert">{e()}</span></Notice>}</Show>
        <h4>{call() ? w().why : w().theQuestion}</h4>
        <p class="ct-text">{call() ? p.hold.risk || p.hold.rule : asked()}</p>
        <Show when={call()}>
          <h4>{w().exact}</h4>
          <pre class="dc-call" tabindex="0" ref={(el) => (first = el)} aria-label={w().exact}>{callText(p.hold)}</pre>
        </Show>
        <dl class="ct-facts">
          <Show when={call()}><Fact k={w().tool} v={p.hold.tool} /></Show>
          <Fact k={w().folder} v={p.hold.cwd} />
          <Fact k={w().asked} v={`${dateOf(p.hold.at_ms - p.of.skew)} · ${span(p.now + p.of.skew - p.hold.at_ms)}`} />
          <Fact k={w().putOffTo} v={p.hold.state === "later" && p.hold.until_ms ? dateOf(p.hold.until_ms - p.of.skew) : null} />
        </dl>
        <Show when={p.hold.advice || p.hold.consequence}>
          <section class="dc-own" aria-label={w().ownWords}>
            <h4>{w().ownWords}</h4>
            <dl class="ct-facts"><Fact k={w().advice} v={p.hold.advice} /><Fact k={w().consequence} v={p.hold.consequence} /></dl>
            <p class="micro">{w().ownWordsHint}</p>
          </section>
        </Show>
        <h4>{call() ? w().scope : w().scopeAnswer}</h4>
        <p class="ct-text">{w().scopes[p.hold.kind]}</p>
        <label class="dc-words"><span class="ct-k">{w().words}</span>
          <textarea ref={(el) => { if (!call()) first = el; }} class="ui-field arc-q wide" rows={2} disabled={off()} placeholder={call() ? w().wordsCall : w().wordsQuestion} value={text()} onInput={(e) => write(e.currentTarget.value)} />
        </label>
      </div>
    </Dialog>
  );
}
