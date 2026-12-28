import { For, Show, createMemo, createSignal, onCleanup, onMount, untrack, type JSX } from "solid-js";
import { Button, IconButton } from "../ui";
import { MdText } from "./LeftOut";
import type { createTip } from "../ui";
import { actionsOf, quoteLine, type Report, type ReplyDraft, type ShownReply } from "../reports";
import type { WorkerNote } from "../transcript";
import { reportWords, told, type Short } from "../brief";
import { baseName, splitAttachments } from "../attach";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";

/** The one tooltip of a chat's headers: a title that does not fit, whole. */
export type TitleTip = ReturnType<typeof createTip<string>>;

/** `CLAUDE · title`, then the time at the right. A title that is cut shows whole on hover and while its message holds the focus. */
export function Who(p: { title?: string; when: string; tip: TitleTip; children?: JSX.Element }) {
  let name: HTMLSpanElement | undefined;
  let head: HTMLDivElement | undefined;
  const cut = () => !!name && name.scrollWidth > name.clientWidth;
  onMount(() => {
    // The header itself takes no focus: the row of actions under the message does.
    const bub = head?.closest(".bub");
    const into = (e: Event) => { if (p.title && head && cut() && (e.target as Element).matches(":focus-visible")) p.tip.show(p.title, head, true); };
    bub?.addEventListener("focusin", into);
    bub?.addEventListener("focusout", p.tip.hide);
    onCleanup(() => { bub?.removeEventListener("focusin", into); bub?.removeEventListener("focusout", p.tip.hide); });
  });
  return (
    <div class="who feed" ref={head} {...p.tip.handlers(p.title ?? "", cut)}>
      <span class="who-n" ref={name}>CLAUDE<Show when={p.title}>{(t) => <> · {t()}</>}</Show></span>
      {p.children}
      <span class="when">{p.when}</span>
    </div>
  );
}

export interface RunHandlers {
  onReply: () => void;
  onOpen: () => void;
  onClose: () => void;
  onRestore: () => void;
}

/**
 * The row under a message about one run: ↩ REPLY at the left, OPEN and CLOSE
 * at the right. Its place is always kept, so showing it on hover or focus
 * moves nothing. A closed run's row stays in view: ✓ CLOSED and RESTORE.
 * `name`: the message is about several runs, so each row says whose it is and stays.
 */
export function RunActs(p: { report: Report; name?: string; busy?: "closing" | "restoring"; error?: string; on: RunHandlers }) {
  const can = () => actionsOf(p.report);
  const stays = () => p.report.state !== "open" || !!p.name || !!p.busy || !!p.error;
  return (
    <div class={`run-acts${stays() ? " stays" : ""}`}>
      <Show when={p.name}>{(n) => <span class="run-name" title={n()}>{n()}</span>}</Show>
      <Show when={p.report.state === "closed"} fallback={
        <Button size="compact" variant="quiet" icon="↩" disabled={!can().reply} title={wording.comms.replyHint(p.report.title)} onClick={() => p.on.onReply()}>{wording.comms.reply}</Button>
      }><span class="run-closed">✓ {wording.comms.runClosed}</span></Show>
      <Show when={p.error}>{(e) => <span class="run-err" title={e()}>{e()}</span>}</Show>
      <span class="sp" />
      <Show when={p.busy}>{(b) => <span class="run-wait">{wording.comms.runBusy[b()]}</span>}</Show>
      <Show when={!p.busy && p.report.state === "offline"}><span class="run-wait">{lexicon.states.offline}</span></Show>
      <Show when={p.report.state === "closed"} fallback={<>
        <Button size="compact" variant="quiet" disabled={!can().open} title={wording.comms.openRunHint} onClick={() => p.on.onOpen()}>{wording.comms.openRun}</Button>
        <Button size="compact" variant="caution" disabled={!can().close || !!p.busy} title={wording.comms.closeRunHint} onClick={() => p.on.onClose()}>{wording.comms.closeRun}</Button>
      </>}>
        <Button size="compact" variant="quiet" disabled={!can().restore || !!p.busy} title={can().restore ? wording.comms.restoreRunHint : wording.comms.restoreGone} onClick={() => p.on.onRestore()}>{wording.comms.restoreRun}</Button>
      </Show>
    </div>
  );
}

/** A message's short part, and DETAILS for all of it. */
export function Brief(p: { short: Short; full: string; md: (text: string) => string }) {
  const [open, setOpen] = createSignal(false);
  return (<>
    <MdText text={open() ? p.full : p.short.text} md={p.md} />
    <Show when={p.short.more}>
      <div class="report-more"><Button size="compact" variant="quiet" aria-expanded={open()} onClick={() => setOpen(!open())}>{open() ? wording.comms.reportLess : wording.comms.reportMore}</Button></div>
    </Show>
  </>);
}

/** One report in its owner's chat: what the run said in that turn, and what can be done with the run. */
export function ReportCard(p: {
  note: WorkerNote; report: Report | undefined; when: string; md: (text: string) => string; tip: TitleTip; enter?: boolean;
  /** What the MAIN wrote about it: behind DETAILS, so nothing is said twice. */
  aside?: string;
  acts?: JSX.Element;
}) {
  const what = () => p.note.what;
  // Asked once: the class is worked out anew with every read of the reports,
  // and a card that is there already must not slide in again.
  const enter = untrack(() => p.enter);
  const words = createMemo(() => reportWords(p.report?.text ?? "", p.aside));
  return (
    <div class={`msg agent report${p.report?.state === "closed" ? " closed" : ""}${enter ? " msg-enter" : ""}`}><div class="bub">
      <Who title={p.report?.title} when={p.when} tip={p.tip}>
        <Show when={what() === "failed" || what() === "blocked"}><span class={`tag ${what()}`}>{what() === "failed" ? lexicon.states.failed : lexicon.states.inputRequired}</span></Show>
      </Who>
      <Show when={words().full} fallback={<div class="mdtext report-plain">{p.report ? "" : `${p.note.label || p.note.worker}: `}{wording.comms.report[what()]}</div>}>
        <Brief short={words()} full={words().full} md={p.md} />
      </Show>
      {p.acts}
    </div></div>
  );
}

/** The user's answer to a report, in the owner's chat: `YOU ↩ title`, what it answers, the words. */
export function GivenReplyCard(p: { reply: ShownReply; title: string | undefined; when: string; words: (text: string) => JSX.Element }) {
  const said = createMemo(() => splitAttachments(p.reply.text));
  return (
    <div class="msg user given-reply"><div class="bub">
      <div class="who feed"><span class="who-n" title={p.title}>YOU ↩ {p.title ?? "…"}</span><span class="when">{p.when}</span></div>
      <Show when={p.reply.quote}><div class="uquote">{quoteLine(told(p.reply.quote).text)}</div></Show>
      <div class="utext">{p.words(said().text || (said().files.length ? "" : "…"))}</div>
      <Show when={said().files.length}><div class="chat-files sent"><For each={said().files}>{(path) => <div class="fchip ok" title={path}><span class="fn">{baseName(path)}</span></div>}</For></div></Show>
    </div></div>
  );
}

/** Over the input while the user answers a report: whom, what, and why the last try did not go. */
export function ReplyBar(p: { draft: ReplyDraft; report: Report | undefined; sending: boolean; onDrop: () => void }) {
  return (
    <div class={`chat-editing chat-reply${p.draft.error ? " bad" : ""}`} role="status">
      <span class="rt">↩ {wording.comms.replyTo} · <b title={p.report?.title}>{p.report?.title ?? "…"}</b></span>
      <span class="rq" title={p.draft.quote.slice(0, 1500)}>{quoteLine(p.draft.quote)}</span>
      <Show when={p.sending}><span class="run-wait">{wording.comms.pending.sending}</span></Show>
      <IconButton size="compact" variant="quiet" label={wording.comms.dropReply} title={wording.comms.dropReply} disabled={p.sending} onClick={() => p.onDrop()}>×</IconButton>
      <Show when={p.draft.error}>{(e) => <div class="re">{e()}</div>}</Show>
    </div>
  );
}
