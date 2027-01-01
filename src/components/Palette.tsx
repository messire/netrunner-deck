import { Show, createEffect, createMemo, createSignal, on, onCleanup, onMount, untrack } from "solid-js";
import { wording } from "../lexicon/copy";
import { MenuRow, cursorAfter, cursorOn, digitPick, focusSoon, holdFocus, listenOutsidePress, RegionTitle, RunMark, StateIcon } from "../ui";
import type { StateName } from "../theme/icons";
import { Rows } from "../rows";

/** One palette entry; `keys` are extra words the filter matches (ids, agent names). */
export interface PaletteItem {
  id: string;
  label: string;
  hint?: string;
  keys?: string;
  danger?: boolean;
  /** The sign before the label. */
  state?: StateName;
  /** The sign is an identity's, not a run's. */
  identity?: boolean;
  run: () => void;
}

/**
 * Command palette (Ctrl+K) and account picker (F1): a filter box over a list.
 * Type to filter, ↑/↓ to move, Enter to run, Esc to close; a digit alone picks
 * that row when `digits` is on (accounts are numbered as the server lists them).
 */
export default function Palette(p: { title: string; items: PaletteItem[]; digits?: boolean; onClose: () => void }) {
  let input!: HTMLInputElement;
  let box: HTMLDivElement | undefined;
  holdFocus(() => box);
  const [q, setQ] = createSignal("");
  /** The entry the cursor was put on; null: the first one. */
  const [at, setAt] = createSignal<string | null>(null);

  const shown = createMemo(() => {
    const words = q().toLowerCase().split(/\s+/).filter(Boolean);
    if (!words.length) return p.items;
    return p.items.filter((it) => {
      // Not tracked: `keys` hold every lexicon set's words, so a switch finds the same entries
      // and a chat that changes how it is does not leave the list under the user's hand.
      const hay = untrack(() => `${it.label} ${it.hint ?? ""} ${it.keys ?? ""}`).toLowerCase();
      return words.every((w) => hay.includes(w));
    });
  });
  const cur = createMemo(() => cursorOn(shown(), at()));
  let list!: HTMLDivElement;
  /** The pointer leads from its first real move: a list that scrolls under a still pointer does not take the cursor. */
  let pointer = false;
  createEffect(on(cur, (i) => list.querySelectorAll(".menu-item")[i]?.scrollIntoView({ block: "nearest" }), { defer: true }));
  const type = (text: string) => { setQ(text); setAt(null); };

  const run = (it: PaletteItem | undefined) => { if (!it) return; p.onClose(); it.run(); };

  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Escape") { e.preventDefault(); p.onClose(); return; }
    const to = cursorAfter(e.key, cur(), shown().length, "clamp");
    if (to !== null) { e.preventDefault(); pointer = false; setAt(shown()[to]?.id ?? null); return; }
    if (e.key === "Enter") { e.preventDefault(); run(shown()[cur()]); return; }
    const n = p.digits && q() === "" ? digitPick(e.key, p.items.length) : null;
    if (n !== null) { e.preventDefault(); run(p.items[n]); }
  };

  onMount(() => {
    // Focus after the keydown that opened us has fully dispatched; focusing
    // synchronously inside that handler loses to xterm's textarea.
    focusSoon(() => input);
    onCleanup(listenOutsidePress(window, (t) => !!t.closest(".palette"), () => p.onClose()));
  });

  return (
    <div class="palette-backdrop">
      <div ref={box} class="palette ui-pop" onKeyDown={onKey} onPointerMove={(e) => { if (e.movementX || e.movementY) pointer = true; }}>
        <div class="palette-head"><RegionTitle>{p.title}</RegionTitle><span class="micro">{wording.commands.help(!!p.digits)}</span></div>
        <input ref={input} class="ui-field palette-input" value={q()} onInput={(e) => type(e.currentTarget.value)} placeholder="type to filter…" spellcheck={false} />
        <div ref={list} class="palette-list">
          <Show when={!shown().length}><div class="menu-item off"><span>{wording.common.nothingMatches}</span></div></Show>
          <Rows each={shown()}>
            {(it, i) => (
              <MenuRow list="filter" danger={it().danger} state={i() === cur() ? "cursor" : undefined} onPoint={() => { if (pointer) setAt(it().id); }} onPick={() => run(it())}
                label={<>{p.digits ? <b class="num">{String(i() + 1).padStart(2, "0")}</b> : null}<Show when={it().state}>{(s) => (it().identity ? <StateIcon state={s()} /> : <RunMark state={s()} />)}</Show>{it().label}</>} hint={it().hint} />
            )}
          </Rows>
        </div>
      </div>
    </div>
  );
}
