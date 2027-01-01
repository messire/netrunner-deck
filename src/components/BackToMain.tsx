import { Show, createMemo } from "solid-js";
import type { Tree } from "../api";
import { chatsOf, controllerOf, whereOf } from "../orchestra";
import { wording } from "../lexicon/copy";
import { Button, focusSoon, Icon } from "../ui";

/** The button goes with the worker, so the keyboard is taken to where one writes to the MAIN. */
const field = () => (document.activeElement === document.body ? document.querySelector<HTMLElement>(".main .term textarea") : null);

/**
 * The way back from a worker to its MAIN (#258), in the head of its chat: one press, whatever the sidebar shows or hides. Not there on a
 * MAIN and on a chat of its own; while the MAIN is not open it stands still and says why.
 */
export default function BackToMain(p: { tree?: Tree; paneId: string; onOpen?: (pane: string) => void }) {
  const way = createMemo(() => controllerOf(chatsOf(p.tree), p.paneId), undefined, { equals: (a, b) => a === b || (!!a && !!b && a.kind === b.kind && (a.kind === "gone" || (b.kind === "main" && a.chat.id === b.chat.id && a.chat.label === b.chat.label))) });
  const main = () => { const w = way(); return w?.kind === "main" ? w.chat : null; };
  const says = () => { const c = main(), w = c && whereOf(c); return c ? wording.sidebar.orchestra.toMainHint(c.label, [w!.repo, w!.branch].filter(Boolean).join(" / ")) : wording.sidebar.orchestra.toMainGone; };
  return (
    <Show when={p.onOpen && way()}>
      <Button class="to-main" icon={<Icon name="action.reply" />} title={says()} aria-label={says()} aria-disabled={main() ? undefined : "true"}
        onClick={() => { const c = main(); if (c) { p.onOpen?.(c.id); focusSoon(field); } }}>{wording.sidebar.orchestra.toMain}</Button>
    </Show>
  );
}
