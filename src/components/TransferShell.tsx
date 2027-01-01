import { Show, type JSX } from "solid-js";
import type { Step } from "../jobs";
import { wording } from "../lexicon/copy";
import { Button, Dialog, Notice, TaskProgress, StateIcon } from "../ui";

/** What a transfer dialog shows while a transfer runs (owned by App, so it outlives the dialog). */
export interface TransferState { step: Step; error?: string | null; done?: string | null;
  /** Done, but the source still has what a MOVE should have removed. */
  left?: boolean }

/** Started, not stopped by an error and not finished. */
export const transferRunning = (st: TransferState | null | undefined) => !!st && !st.error && !st.done;

/**
 * The frame both COPY TO / MOVE TO dialogs share: the heading, Esc and the backdrop,
 * the progress and result of the run, and the footer. What travels (the choice, its
 * conflicts, the target folder) is the body, and each dialog keeps its own.
 */
export default function TransferShell(p: {
  mode: "copy" | "move";
  to: { name: string };
  crumb: JSX.Element;
  state: TransferState | null;
  /** The choice can be sent (the shell adds: nothing is running). */
  ready: boolean;
  /** The start button's label after a failed run (the caller's wording: "COPY AGAIN", or the verb alone). */
  retryLabel: string;
  onStart: () => void;
  onClose: () => void;
  children: JSX.Element;
}) {
  const running = () => transferRunning(p.state);
  const verb = () => (p.mode === "move" ? "MOVE" : "COPY");
  return (
    <Dialog onClose={() => p.onClose()} size="wide" class="xfer" tone={p.mode === "move" ? "danger" : "neutral"} icon={p.mode === "move" ? undefined : "action.copy"}
      title={<>{verb()} TO {p.to.name.toUpperCase()}</>} crumb={p.crumb}
      hint={running() ? "closing this leaves the transfer running" : undefined}
      actions={<>
        <Button keyName="Esc" onClick={() => p.onClose()}>{p.state?.done || running() ? "CLOSE" : "CANCEL"}</Button>
        <Show when={!p.state?.done}>
          <Button variant={p.mode === "move" ? "danger" : "primary"} disabled={running() || !p.ready} onClick={() => p.onStart()}>
            {running() ? `${verb()}ING…` : p.state?.error ? p.retryLabel : verb()}
          </Button>
        </Show>
      </>}>
      {p.children}
      <Show when={p.state}>{(st) => (
        <TaskProgress percent={st().step.percent ?? null} label={st().error ? <><StateIcon state="failed" /> {wording.transfer.stopped}</> : st().done ? <><StateIcon state="done" /> {wording.transfer.finished}</> : st().step.phase} />
      )}</Show>
      <Show when={p.state?.error}>{(e) => <Notice tone="danger">{e()}</Notice>}</Show>
      <Show when={p.state?.done}>{(d) => <Notice tone={p.state?.left ? "warning" : "success"}>{d()}</Notice>}</Show>
    </Dialog>
  );
}
