import { For, createSignal, onCleanup, onMount } from "solid-js";
import { MenuRow, createArmed, cursorAfter, listenOutsidePress, listenWindowKeys } from "../ui";
import Reveal from "./Reveal";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";

/**
 * One menu item. `danger` items are destructive (close): the first click arms
 * them ("CONFIRM?"), the second within 3 s runs them, so a stray right-click
 * never kills a session. An item with `items` opens them as a submenu.
 */
export interface MenuItem {
  label: string;
  hint?: string;
  danger?: boolean;
  disabled?: boolean;
  run?: () => void;
  items?: MenuItem[];
}

export interface MenuState { x: number; y: number; title: string; items: MenuItem[] }

/** Context menu anchored at a point; closes on Esc, outside click, or after an action. */
export default function ContextMenu(p: { menu: MenuState; onClose: () => void }) {
  let el!: HTMLDivElement;
  let subEl: HTMLDivElement | undefined;
  // A danger item asks once more; it disarms by itself after 3 s.
  const arming = createArmed<number>({ timeoutMs: 3000 });
  const armed = arming.armed;
  const [sub, setSub] = createSignal<{ at: number; items: MenuItem[]; x: number; y: number } | null>(null);

  // The keyboard's row, in the menu and in the open submenu (-1: the pointer leads).
  const [at, setAt] = createSignal(-1);
  const [subAt, setSubAt] = createSignal(-1);

  const click = (item: MenuItem, i: number) => {
    if (item.disabled || item.items) return;
    if (item.danger && armed() !== i) {
      arming.arm(i);
      return;
    }
    p.onClose();
    item.run?.();
  };
  const openSub = (item: MenuItem, i: number, row: HTMLElement) => {
    if (!item.items || item.disabled) { setSub(null); return; }
    if (sub()?.at === i) return;
    const r = row.getBoundingClientRect();
    setSubAt(-1);
    setSub({ at: i, items: item.items, x: r.right + 2, y: r.top - 5 });
  };

  const place = (node: HTMLElement, x: number, y: number) => {
    const r = node.getBoundingClientRect();
    node.style.left = `${Math.max(8, Math.min(x, window.innerWidth - r.width - 8))}px`;
    node.style.top = `${Math.max(8, Math.min(y, window.innerHeight - r.height - 8))}px`;
  };

  onMount(() => {
    // Keep the menu inside the window.
    place(el, p.menu.x, p.menu.y);
    const row = (i: number) => el.querySelectorAll<HTMLElement>(":scope > .menu-item")[i];
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") { e.stopPropagation(); if (sub()) setSub(null); else p.onClose(); return; }
      const s = sub(), inSub = !!s && subAt() >= 0;
      const list = inSub ? s.items : p.menu.items;
      const cur = inSub ? subAt() : at();
      const to = cursorAfter(e.key, cur < 0 && e.key === "ArrowUp" ? 0 : cur, list.length, "wrap");
      if (to !== null) { if (inSub) setSubAt(to); else { setSub(null); setAt(to); } }
      else if (e.key === "ArrowLeft" && s) { setSub(null); setAt(s.at); }
      else if (e.key === "ArrowRight" || e.key === "Enter") {
        const item = list[cur];
        if (!item) return;
        if (inSub) { if (e.key === "Enter" && !item.disabled) { p.onClose(); item.run?.(); } }
        else if (item.items) { openSub(item, cur, row(cur)); setSubAt(0); }
        else if (e.key === "Enter") click(item, cur);
      } else return;
      e.preventDefault();
      e.stopPropagation();
    };
    onCleanup(listenWindowKeys(window, onKey));
    onCleanup(listenOutsidePress(window, (t) => el.contains(t) || !!subEl?.contains(t), () => p.onClose()));
  });

  const Row = (q: { item: MenuItem; i: number; inSub: boolean }) => (
    <MenuRow list="menu" danger={q.item.danger} disabled={q.item.disabled}
      state={!q.inSub && armed() === q.i ? "armed" : (q.inSub ? subAt() : sub()?.at ?? at()) === q.i ? "cursor" : undefined}
      label={!q.inSub && armed() === q.i ? `${lexicon.verbs.confirm}?` : q.item.label}
      hint={q.item.hint || q.item.items ? <>{q.item.hint ? <span>{q.item.hint}</span> : null}{q.item.items ? <i class="arr" aria-hidden="true" /> : null}</> : undefined}
      onPoint={(row) => { if (q.inSub) setSubAt(-1); else setAt(-1); if (!q.inSub) openSub(q.item, q.i, row); }}
      onPick={(row) => { if (q.inSub) { if (!q.item.disabled) { p.onClose(); q.item.run?.(); } } else if (q.item.items) openSub(q.item, q.i, row); else click(q.item, q.i); }} />
  );

  return (
    <>
      <div class="menu ui-pop" ref={el} onContextMenu={(e) => e.preventDefault()}>
        <div class="ui-pop-t">{p.menu.title}</div>
        <For each={p.menu.items}>{(item, i) => <Row item={item} i={i()} inSub={false} />}</For>
      </div>
      <Reveal as="menu" when={sub()}>{(s) => (
        <div class="menu sub ui-pop" ref={(n) => { subEl = n; queueMicrotask(() => place(n, s().x, s().y)); }} onContextMenu={(e) => e.preventDefault()}>
          <For each={s().items} fallback={<div class="menu-item off"><span>{wording.menu.noTarget}</span></div>}>{(item, i) => <Row item={item} i={i()} inSub />}</For>
        </div>
      )}</Reveal>
    </>
  );
}
