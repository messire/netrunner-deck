import { For, createEffect, createMemo, on, onCleanup, onMount, untrack } from "solid-js";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { type Box, type Place, type RaisedNotice, placeOf } from "../notices";
import { NoticeCard, focusSoon, modalOpen } from "../ui";

function boxOf(e: Element | null | undefined): Box | null {
  const r = e?.getBoundingClientRect();
  return r ? { left: r.left, right: r.right, top: r.top, bottom: r.bottom } : null;
}
/** What is there now, for `placeOf`. `right`: what the dock takes of the window's width. */
function measure(right: number): Place {
  const term = document.querySelector(".term"), part = (q: string) => boxOf(term?.querySelector(q)), bar = (q: string) => boxOf(document.querySelector(q));
  const title = bar(".titlebar"), keys = bar(".keys"), pane = part(".pane-body"), head = part(".th"), end = part(".chat-state");
  const page = { left: 0, right: innerWidth - right, top: title?.bottom ?? 0, bottom: keys?.top ?? innerHeight };
  const free = pane && { left: pane.left, right: pane.right, top: Math.max(pane.top, head?.bottom ?? 0), bottom: end?.top ?? pane.bottom };
  const asks = [...term?.querySelectorAll(".chat-menu") ?? []].map((e) => e.getBoundingClientRect()).filter((r) => !free || (r.bottom > free.top && r.top < free.bottom)).map((r) => r.top);
  return placeOf({ page, free, asks, side: bar(".side") });
}

/** The open menus and lists of the page. Not what stands above the cards anyway (a menu of the right button), nor what only the pointer shows. */
const openPops = () => [...document.querySelectorAll(".ui-pop:not(.menu,.palette,.prefs,.ui-tip,[aria-hidden])")].filter((e) => !e.closest("[inert]")).map((e) => e.getBoundingClientRect());

/**
 * The notices over the page (src/notices.ts says which, how long, and where by what is measured here). While there are any, what
 * moves the page under them measures again: a question that comes, a scroll, a size. The newest stands first; those that do
 * not fit beside it go into a column left of it, and wait out of sight where there is none.
 * The pointer, the keyboard's focus, a dialog over them and a hidden window stop their clock. What is read out stands in a live region of its
 * own, one line a card: a count, a fold or a closing says nothing.
 */
export default function Notices(p: {
  list: readonly RaisedNotice[];
  right: number;
  onClose: (id: number) => void;
  onFold: (id: number, open: boolean) => void;
  onHold: (who: string, on: boolean) => void;
  /** These do not fit now. */
  onAway: (ids: number[]) => void;
}) {
  let box!: HTMLDivElement;
  /** What had the focus before the cards. */
  let from: HTMLElement | null = null;
  /** The focus goes from a closed card to the next: it did not come from outside. */
  let moving = false;
  const inside = (t: EventTarget | null) => t instanceof Node && box.contains(t);
  onMount(() => {
    const seen = () => p.onHold("hidden", document.hidden);
    seen();
    document.addEventListener("visibilitychange", seen);
    onCleanup(() => document.removeEventListener("visibilitychange", seen));
  });
  const any = createMemo(() => p.list.length > 0);
  /** Puts the box where there is room now, then says what of it is seen: in one go, so that no card is judged by an old place. */
  const look = () => untrack(() => {
    const at = measure(p.right);
    Object.assign(box.style, { left: `${at.left}px`, top: `${at.top}px`, width: `${at.right - at.left}px`, height: `${at.bottom - at.top}px` });
    box.classList.toggle("low", at.low);
    const ids = p.list.map((c) => c.id).reverse(), edge = box.getBoundingClientRect().left;
    if (!inside(document.activeElement)) box.scrollLeft = 0;
    const cards = [...box.children].map((e) => e.getBoundingClientRect());
    // (By its middle: one that comes is still sliding in.)
    const seen = (c: DOMRect) => (c.left + c.right) / 2 > edge;
    p.onAway(ids.filter((_, i) => cards[i] && !seen(cards[i])));
    // What the user has opened lies under no card: they are out of sight until it is closed.
    const on = openPops().some((r) => cards.some((c) => seen(c) && c.left < r.right && c.right > r.left && c.top < r.bottom && c.bottom > r.top));
    box.classList.toggle("covers", on);
    p.onHold("popup", on);
  });
  createEffect(() => {
    if (!any()) { p.onHold("popup", false); return; }
    let due = 0;
    const soon = () => { due ||= requestAnimationFrame(() => { due = 0; look(); }); };
    const sizes = new ResizeObserver(soon), parts = new MutationObserver(soon);
    const frame = box.parentElement!;
    sizes.observe(frame);
    parts.observe(frame, { childList: true, subtree: true });
    frame.addEventListener("scroll", soon, { capture: true, passive: true });
    frame.addEventListener("input", soon);
    onCleanup(() => { cancelAnimationFrame(due); sizes.disconnect(); parts.disconnect(); frame.removeEventListener("scroll", soon, true); frame.removeEventListener("input", soon); });
  });
  createEffect(() => { void p.right; for (const c of p.list) void (c.id, c.open, c.count); if (any()) look(); });
  // Under a dialog nobody reads them: they are out of sight and wait for its end.
  createEffect(() => { const on = modalOpen(); untrack(() => p.onHold("modal", on)); });
  // A card that goes takes the pointer and the focus along without a word of it.
  createEffect(on(() => p.list.length, (n) => { if (!n) p.onHold("pointer", false); if (!inside(document.activeElement)) p.onHold("focus", false); }, { defer: true }));
  /** With the keyboard the focus goes on to the next card; a click gives it back, or the others would be held for good. */
  const close = (id: number, keyboard: boolean) => {
    const had = inside(document.activeElement), back = from;
    p.onClose(id);
    if (!had) return;
    focusSoon(() => {
      const next = keyboard ? box.querySelector<HTMLElement>(".ui-note-x") : null;
      moving = !!next;
      return next ?? (back?.isConnected ? back : null);
    });
  };
  return (
    <>
      <div ref={box} class="notices" classList={{ under: modalOpen() }} onPointerEnter={() => p.onHold("pointer", true)} onPointerLeave={() => p.onHold("pointer", false)}
        onFocusIn={(e) => { const was = e.relatedTarget; if (moving) moving = false; else if (!inside(was)) from = was instanceof HTMLElement ? was : null; p.onHold("focus", e.target.matches(":focus-visible")); }}
        onFocusOut={(e) => { if (!inside(e.relatedTarget)) { p.onHold("focus", false); box.scrollLeft = 0; } }}>
        <For each={[...p.list].reverse()}>{(c) => (
          <NoticeCard tone={c.tone} sign={c.sign} source={c.source} count={c.count} text={c.text} detail={c.detail} open={c.open} onFold={(open) => p.onFold(c.id, open)}
            action={c.action && { label: c.action.label, run: () => { const { run } = c.action!; p.onClose(c.id); run(); } }}
            words={{ details: wording.alerts.details, close: lexicon.verbs.close }} onClose={(e) => close(c.id, e.detail === 0)} />
        )}</For>
      </div>
      <div class="ui-read" role="status" aria-live="polite" aria-atomic="false" aria-relevant="additions">
        <For each={p.list}>{(c) => untrack(() => <p>{`${c.source}: ${c.text}`}</p>)}</For>
      </div>
    </>
  );
}
