import { Show, createMemo, createSignal, onCleanup, onMount, untrack } from "solid-js";
import { wording } from "../lexicon/copy";
import { MenuRow, cursorAfter, cursorOn, digitPick, focusSoon, holdFocus, listenOutsidePress, RegionTitle } from "../ui";
import { Rows } from "../rows";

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
  let box: HTMLDivElement | undefined;
  holdFocus(() => box);
  const [q, setQ] = createSignal("");
  /** The entry the cursor was put on; null: the first one. */
  const [on, setOn] = createSignal<string | null>(null);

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
  const cur = createMemo(() => cursorOn(shown(), on()));
  const type = (text: string) => { setQ(text); setOn(null); };

  const run = (it: PaletteItem | undefined) => { if (!it) return; p.onClose(); it.run(); };

  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Escape") { e.preventDefault(); p.onClose(); return; }
    const to = cursorAfter(e.key, cur(), shown().length, "clamp");
    if (to !== null) { e.preventDefault(); setOn(shown()[to]?.id ?? null); return; }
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
      <div ref={box} class="palette ui-pop" onKeyDown={onKey}>
        <div class="palette-head"><RegionTitle>{p.title}</RegionTitle><span class="micro">{wording.commands.help(!!p.digits)}</span></div>
        <input ref={input} class="ui-field palette-input" value={q()} onInput={(e) => type(e.currentTarget.value)} placeholder="type to filter…" spellcheck={false} />
        <div class="palette-list">
          <Show when={!shown().length}><div class="menu-item off">nothing matches</div></Show>
          <Rows each={shown()}>
            {(it, i) => (
              <MenuRow list="filter" danger={it().danger} state={i() === cur() ? "cursor" : undefined} onPoint={() => setOn(it().id)} onPick={() => run(it())}
                label={<>{p.digits ? <b class="num">{String(i() + 1).padStart(2, "0")}</b> : null}{it().label}</>} hint={it().hint} />
            )}
          </Rows>
        </div>
      </div>
    </div>
  );
}
