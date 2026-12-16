import { For, createEffect, createMemo, createSignal, onCleanup, onMount, untrack } from "solid-js";
import { wording } from "../lexicon/copy";
import { MenuRow, cursorAfter, digitPick, focusSoon, listenOutsidePress } from "../ui";

/** One palette entry; `keys` are extra words the filter matches (ids, agent names). */
export interface PaletteItem {
  id: string;
  label: string;
  hint?: string;
  keys?: string;
  danger?: boolean;
  run: () => void;
}

/**
 * Command palette (Ctrl+K) and account picker (F1): a filter box over a list.
 * Type to filter, ↑/↓ to move, Enter to run, Esc to close; a digit alone picks
 * that row when `digits` is on (accounts are numbered as the server lists them).
 */
export default function Palette(p: { title: string; items: PaletteItem[]; digits?: boolean; onClose: () => void }) {
  let input!: HTMLInputElement;
  const [q, setQ] = createSignal("");
  const [cur, setCur] = createSignal(0);

  const shown = createMemo(() => {
    const words = q().toLowerCase().split(/\s+/).filter(Boolean);
    if (!words.length) return p.items;
    return p.items.filter((it) => {
      // Not tracked: `keys` hold every lexicon set's words, so a switch finds the same entries
      // and must not re-filter (that would put the cursor back on the first row).
      const hay = untrack(() => `${it.label} ${it.hint ?? ""} ${it.keys ?? ""}`).toLowerCase();
      return words.every((w) => hay.includes(w));
    });
  });
  createEffect(() => { shown(); setCur(0); });

  const run = (it: PaletteItem | undefined) => { if (!it) return; p.onClose(); it.run(); };

  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Escape") { e.preventDefault(); p.onClose(); return; }
    const to = cursorAfter(e.key, cur(), shown().length, "clamp");
    if (to !== null) { e.preventDefault(); setCur(to); return; }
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
      <div class="palette" onKeyDown={onKey}>
        <div class="palette-head"><span class="plate" style="margin:0">{p.title}</span><span class="micro">{wording.commands.help(!!p.digits)}</span></div>
        <input ref={input} class="ui-field palette-input" value={q()} onInput={(e) => setQ(e.currentTarget.value)} placeholder="type to filter…" spellcheck={false} />
        <div class="palette-list">
          <For each={shown()} fallback={<div class="menu-item off">nothing matches</div>}>
            {(it, i) => (
              <MenuRow list="filter" danger={it.danger} state={i() === cur() ? "cursor" : undefined} onPoint={() => setCur(i())} onPick={() => run(it)}
                label={<>{p.digits ? <b class="num">{String(i() + 1).padStart(2, "0")}</b> : null}{it.label}</>} hint={it.hint} />
            )}
          </For>
        </div>
      </div>
    </div>
  );
}
