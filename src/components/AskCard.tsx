import { For, Show, createSignal } from "solid-js";
import { allow, answerQuestions, askSummary, deny, questionsOf, type Ask } from "../agent";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { ActionCard, Button, CardActions, Option } from "../ui";

/**
 * A question a headless Claude session waits on, as a card in the chat:
 * a tool permission (allow / always allow / deny with a note),
 * AskUserQuestion (options, several when the question allows, or own text),
 * or the plan of plan mode (approve, approve and accept edits, keep planning).
 * `answer` gets the response the SDK's `canUseTool` would return.
 */
export default function AskCard(p: {
  ask: Ask;
  md: (text: string) => string;
  answer: (response: Record<string, unknown>, then?: "acceptEdits") => Promise<void>;
}) {
  const [busy, setBusy] = createSignal(false);
  const [note, setNote] = createSignal("");
  const send = async (response: Record<string, unknown>, then?: "acceptEdits") => {
    if (busy()) return;
    setBusy(true);
    try { await p.answer(response, then); } finally { setBusy(false); }
  };
  const ask = () => p.ask;

  if (ask().tool === "AskUserQuestion") {
    const qs = questionsOf(ask());
    const [picked, setPicked] = createSignal<Record<string, string[]>>({});
    const [own, setOwn] = createSignal<Record<string, string>>({});
    const toggle = (q: string, label: string, multi: boolean) => setPicked((m) => {
      const cur = m[q] ?? [];
      const next = multi ? (cur.includes(label) ? cur.filter((x) => x !== label) : [...cur, label]) : [label];
      return { ...m, [q]: next };
    });
    const chosen = () => {
      const out: Record<string, string[]> = {};
      for (const q of qs) {
        const typed = (own()[q.question] ?? "").trim();
        out[q.question] = [...(picked()[q.question] ?? []), ...(typed ? [typed] : [])];
      }
      return out;
    };
    const complete = () => qs.every((q) => chosen()[q.question].length > 0);
    return (
      <ActionCard kind="question" heading="▲ CLAUDE ASKS">
        <For each={qs}>{(q) => (
          <div class="ask-q">
            <div class="ask-qt"><Show when={q.header}><span class="ask-tag">{q.header}</span></Show>{q.question}</div>
            <For each={q.options}>{(o, i) => (
              <Option mark={q.multiSelect ? ((picked()[q.question] ?? []).includes(o.label) ? "■" : "□") : i() + 1} label={o.label} hint={o.description}
                state={(picked()[q.question] ?? []).includes(o.label) ? "selected" : undefined} disabled={busy()} onPick={() => toggle(q.question, o.label, q.multiSelect)} />
            )}</For>
            <input class="ask-own" placeholder="…or your own answer" value={own()[q.question] ?? ""} disabled={busy()}
              onInput={(e) => { const v = e.currentTarget.value; setOwn((m) => ({ ...m, [q.question]: v })); }}
              onKeyDown={(e) => { if (e.key === "Enter" && complete()) void send(answerQuestions(ask(), chosen())); }} />
          </div>
        )}</For>
        <CardActions>
          <Button variant="primary" disabled={busy() || !complete()} onClick={() => send(answerQuestions(ask(), chosen()))}>ANSWER</Button>
          <Button disabled={busy()} onClick={() => send(deny("The user did not answer the question."))}>SKIP</Button>
        </CardActions>
      </ActionCard>
    );
  }

  const sum = askSummary(ask());
  if (ask().tool === "ExitPlanMode") {
    return (
      <ActionCard kind="plan" heading="▲ THE PLAN IS READY">
        <Show when={sum.body}><div class="mdtext ask-plan" innerHTML={p.md(sum.body)} /></Show>
        <input class="ask-own" placeholder="what to change (for KEEP PLANNING)" value={note()} disabled={busy()} onInput={(e) => setNote(e.currentTarget.value)} />
        <CardActions>
          <Button variant="primary" disabled={busy()} onClick={() => send(allow(ask()), "acceptEdits")}>APPROVE · AUTO-ACCEPT EDITS</Button>
          <Button disabled={busy()} onClick={() => send(allow(ask()))}>APPROVE</Button>
          <Button disabled={busy()} onClick={() => send(deny(note().trim() || "Keep planning."))}>KEEP PLANNING</Button>
        </CardActions>
      </ActionCard>
    );
  }

  return (
    <ActionCard kind="question" heading={<>▲ {lexicon.actions.request.allow} {ask().tool.toUpperCase()}?</>}>
      <div class="ask-head">{sum.head}</div>
      <Show when={sum.body}><pre class="tool-io ask-body">{sum.body}</pre></Show>
      <input class="ask-own" placeholder="…or tell Claude what to do instead (DENY)" value={note()} disabled={busy()}
        onInput={(e) => setNote(e.currentTarget.value)}
        onKeyDown={(e) => { if (e.key === "Enter" && note().trim()) void send(deny(note().trim())); }} />
      <CardActions>
        <Button variant="primary" disabled={busy()} onClick={() => send(allow(ask()))}>{lexicon.actions.request.allow}</Button>
        <Show when={ask().suggestions.length}>
          <Button disabled={busy()} title={wording.comms.allowAlwaysHint} onClick={() => send(allow(ask(), ask().input, true))}>{lexicon.actions.request.alwaysAllow}</Button>
        </Show>
        <Button disabled={busy()} onClick={() => send(deny(note().trim() || undefined))}>{lexicon.actions.request.deny}</Button>
      </CardActions>
    </ActionCard>
  );
}
