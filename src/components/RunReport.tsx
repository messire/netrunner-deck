import { For, Show, createMemo, createSignal, onCleanup, onMount, untrack, type JSX } from "solid-js";
import { Button, FoldIcon, Icon, IconButton, StateIcon } from "../ui";
import { MOST, MdText } from "./LeftOut";
import type { createTip } from "../ui";
import { actionsOf, isLocal, quoteLine, type Report, type ReplyDraft, type ShownReply } from "../reports";
import type { ReplyHead, WorkerNote } from "../transcript";
import { reportWords, told, type Short } from "../brief";
import { baseName, sizeLabel, splitAttachments } from "../attach";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";

/** The one tooltip of a chat's headers: a title that does not fit, whole. */
export type TitleTip = ReturnType<typeof createTip<string>>;

/** `CLAUDE  title`, then the time at the right. A title that is cut shows whole on hover and while its message holds the focus. */
export function Who(p: { title?: string; /** The message hands the task on. */ task?: boolean; when: string; tip: TitleTip; children?: JSX.Element }) {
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
      <span class="who-n" ref={name}>CLAUDE<Show when={p.title}>{(t) => <span class="who-t"><Show when={p.task} fallback=" · "> <Icon name="nav.tasks" /> </Show>{t()}</span>}</Show></span>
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
  /** Nobody answered what it asks: its actions are the point of the message. */
  const asks = () => p.report.type === "blocked" && !p.report.replies?.length;
  const stays = () => asks() || p.report.state !== "open" || !!p.name || !!p.busy || !!p.error;
  return (
    <div class={`run-acts${stays() ? " stays" : ""}`}>
      <Show when={p.name}>{(n) => <span class="run-name" title={n()}>{n()}</span>}</Show>
      <span class="run-do">
      <Show when={p.report.state === "closed"} fallback={
        <Button size="compact" variant="quiet" icon={<Icon name="action.reply" />} disabled={!can().reply} aria-label={`${wording.comms.reply}: ${p.report.title}`} title={wording.comms.replyHint(p.report.title)} onClick={() => p.on.onReply()}>{wording.comms.reply}</Button>
      }><span class="run-closed"><StateIcon state="done" /> {wording.comms.runClosed}</span></Show>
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
      </span>
    </div>
  );
}

/** A message's short part, and DETAILS for all of it. */
export function Brief(p: { short: Short; full: string; md: (text: string) => string }) {
  const [open, setOpen] = createSignal(false);
  return (<>
    <MdText text={open() ? p.full : p.short.text} md={p.md} />
    <Show when={p.short.more}>
      <div class="report-more"><Button size="compact" variant="quiet" aria-expanded={open()} icon={<FoldIcon open={open()} />} onClick={() => setOpen(!open())}>{open() ? wording.comms.reportLess : wording.comms.reportMore}</Button></div>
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
    <div class={`msg agent report is-${what()}${p.report?.state === "closed" ? " closed" : ""}${enter ? " msg-enter" : ""}`}><div class="bub">
      <Who title={p.report?.title} when={p.when} tip={p.tip}>
        <Show when={what() === "failed" || what() === "blocked"}><span class={`tag ${what()}`}><StateIcon state={what() === "failed" ? "failed" : "input"} /> {what() === "failed" ? lexicon.states.failed : lexicon.states.inputRequired}</span></Show>
        <Show when={what() === "completed"}><span class="tag done" title={lexicon.states.complete}><StateIcon state="done" /></span></Show>
      </Who>
      <Show when={words().full} fallback={<div class="mdtext report-plain">{p.report ? "" : `${p.note.label || p.note.worker}: `}{wording.comms.report[what()]}</div>}>
        <Brief short={words()} full={words().full} md={p.md} />
      </Show>
      {p.acts}
    </div></div>
  );
}

/** The files that went with a message. */
export const SentFiles = (p: { paths: string[] }) => <Show when={p.paths.length}><div class="chat-files sent"><For each={p.paths}>{(path) => <div class="fchip ok" title={path}><span class="fn">{baseName(path)}</span></div>}</For></div></Show>;

/** The user's answer to a report, in the owner's chat: `YOU ↩ title`, what it answers, the words. */
export function GivenReplyCard(p: { reply: ShownReply; title: string | undefined; when: string; words: (text: string) => JSX.Element }) {
  const said = createMemo(() => splitAttachments(p.reply.text));
  return (
    <div class="msg user given-reply"><div class="bub">
      <div class="who feed"><span class="who-n" title={p.title}>YOU <Icon name="action.reply" /> {p.title ?? "…"}</span><span class="when">{p.when}</span></div>
      <Show when={p.reply.quote}><div class="uquote">{quoteLine(told(p.reply.quote).text)}</div></Show>
      <div class="utext">{p.words(said().text || (said().files.length ? "" : "…"))}</div>
      <SentFiles paths={said().files} />
    </div></div>
  );
}

/** The message an answer quotes, over the user's own words; whose it was and when, when that is known. */
export function Quote(p: { of: ReplyHead; when: (ts: number) => string }) {
  return <div class="uquote"><Show when={p.of.by}>{(by) => <div class="uq-who">{authorOf(by())} {p.when(p.of.at ?? 0)}</div>}</Show>{p.of.quote.length > MOST ? `${p.of.quote.slice(0, MOST)}…` : p.of.quote}</div>;
}
export const authorOf = (by: "user" | "assistant") => (by === "user" ? "YOU" : "CLAUDE");

/** From here on the bar tells how long the quote is. */
const LONG_QUOTE = 32 * 1024;
/** Over the input while the user answers a report or a message: whom, what, and why the last try did not go. `here`: what this chat is called. */
export function ReplyBar(p: { draft: ReplyDraft; report: Report | undefined; here: string; when: (ts: number) => string; sending: boolean; onDrop: () => void }) {
  const own = () => (isLocal(p.draft) ? p.draft : undefined);
  const to = () => (own() ? p.here : p.report?.title);
  const size = createMemo(() => (own() && !own()!.raw ? new Blob([p.draft.quote]).size : 0));
  return (
    <div id="chat-reply" class={`chat-editing chat-reply${p.draft.error ? " bad" : ""}`} role="status">
      <span class="rt"><Icon name="action.reply" /> {wording.comms.replyTo} · <b title={to()}>{to() ?? "…"}</b></span>
      <Show when={own()}>{(d) => <span class="ra">{authorOf(d().by)} {p.when(d().at)}<Show when={size() >= LONG_QUOTE}> · {sizeLabel(size())}</Show></span>}</Show>
      <span class="rq" title={p.draft.quote.slice(0, 1500)}>{quoteLine(p.draft.quote)}</span>
      <Show when={p.sending}><span class="run-wait">{wording.comms.pending.sending}</span></Show>
      <Show when={own()?.raw && !p.draft.error}><span class="run-wait">{wording.comms.leftOut.loading}</span></Show>
      <IconButton size="compact" variant="quiet" label={wording.comms.dropReply} title={wording.comms.dropReply} disabled={p.sending} onClick={() => p.onDrop()}><Icon name="action.close" /></IconButton>
      <Show when={p.draft.error}>{(e) => <div class="re">{e()}</div>}</Show>
    </div>
  );
}
