import { For, createEffect, on, onCleanup, onMount, untrack } from "solid-js";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import type { RaisedNotice } from "../notices";
import { NoticeCard, focusSoon, modalOpen } from "../ui";

/**
 * The notices over the page (src/notices.ts says which and how long). They hang from the top of the chat's
 * side, `right` from the window's edge: never over the window's buttons, and too short to reach the composer.
 * The pointer, the focus, a dialog over them and a hidden window stop their clock. What is read out stands in a live region of its
 * own, one line a card: a count, a fold or a closing says nothing.
 */
export default function Notices(p: {
  list: readonly RaisedNotice[];
  right: number;
  onClose: (id: number) => void;
  onFold: (id: number, open: boolean) => void;
  onHold: (who: string, on: boolean) => void;
}) {
  let box!: HTMLDivElement;
  /** What had the focus before the cards. */
  let from: HTMLElement | null = null;
  const inside = (t: EventTarget | null) => t instanceof Node && box.contains(t);
  onMount(() => {
    const seen = () => p.onHold("hidden", document.hidden);
    seen();
    document.addEventListener("visibilitychange", seen);
    onCleanup(() => document.removeEventListener("visibilitychange", seen));
  });
  // Under a dialog nobody reads them: they are out of sight and wait for its end.
  createEffect(() => { const on = modalOpen(); untrack(() => p.onHold("modal", on)); });
  // A card that goes takes the pointer and the focus along without a word of it.
  createEffect(on(() => p.list.length, (n) => { if (!n) p.onHold("pointer", false); if (!inside(document.activeElement)) p.onHold("focus", false); }, { defer: true }));
  const close = (id: number) => {
    const had = inside(document.activeElement), back = from;
    p.onClose(id);
    if (had) focusSoon(() => box.querySelector<HTMLElement>(".ui-note-x") ?? (back?.isConnected ? back : null));
  };
  return (
    <>
      <div ref={box} class="notices" classList={{ under: modalOpen() }} style={{ "--right": `${p.right}px` }} onPointerEnter={() => p.onHold("pointer", true)} onPointerLeave={() => p.onHold("pointer", false)}
        onFocusIn={(e) => { const was = e.relatedTarget; if (was instanceof HTMLElement && !inside(was)) from = was; p.onHold("focus", true); }}
        onFocusOut={(e) => { if (!inside(e.relatedTarget)) p.onHold("focus", false); }}>
        <For each={p.list}>{(c) => (
          <NoticeCard tone={c.tone} sign={c.sign} source={c.source} count={c.count} text={c.text} detail={c.detail} open={c.open} onFold={(open) => p.onFold(c.id, open)}
            action={c.action && { label: c.action.label, run: () => { const { run } = c.action!; p.onClose(c.id); run(); } }}
            words={{ details: wording.alerts.details, close: lexicon.verbs.close }} onClose={() => close(c.id)} />
        )}</For>
      </div>
      <div class="ui-read" role="status" aria-live="polite" aria-atomic="false" aria-relevant="additions">
        <For each={p.list}>{(c) => untrack(() => <p>{`${c.source}: ${c.text}`}</p>)}</For>
      </div>
    </>
  );
}
