import { For, createSignal } from "solid-js";
import { wording } from "../lexicon/copy";
import { Button, Dialog, Option, cursorAfter, digitPick } from "../ui";

/** What a new tab runs. `command` null = a plain shell. */
export interface TabKind { id: string; label: string; hint: string; command: string | null }

export const TAB_KINDS: TabKind[] = [
  { id: "claude", label: "CLAUDE", get hint() { return wording.newTab.claude; }, command: "claude" },
];

/** Picker shown on "+ new tab": digits or ↑↓ + Enter choose, a typed command runs instead. */
export default function NewTabBox(p: { initial: string; onPick: (kind: TabKind) => void; onClose: () => void }) {
  const start = Math.max(0, TAB_KINDS.findIndex((k) => k.id === p.initial));
  const [at, setAt] = createSignal(start);
  const [custom, setCustom] = createSignal("");
  let input!: HTMLInputElement;
  // Run the pick before closing: the owner's <Show> accessor behind onPick is gone once it closes.
  const pick = (k: TabKind) => { p.onPick(k); p.onClose(); };
  const go = () => {
    const c = custom().trim();
    if (c) pick({ id: "custom", label: c.toUpperCase(), hint: c, command: c });
    else pick(TAB_KINDS[at()]);
  };
  const onKey = (e: { key: string }) => {
    const to = cursorAfter(e.key, at(), TAB_KINDS.length, "wrap");
    if (to !== null) { setAt(to); return true; }
    const n = custom() ? null : digitPick(e.key, TAB_KINDS.length);
    if (n === null) return false;
    pick(TAB_KINDS[n]);
    return true;
  };
  return (
    <Dialog onClose={() => p.onClose()} class="newtab" keyStop="all" onEnter={go} onKey={onKey} initialFocus={() => input}
      title="NEW TAB" icon="action.add" hint="digits or ↑↓ to choose"
      actions={<><Button keyName="Esc" onClick={() => p.onClose()}>CANCEL</Button><Button keyName="Enter" variant="primary" onClick={go}>OPEN</Button></>}>
      <For each={TAB_KINDS}>{(k, i) => (
        <Option mark={i() + 1} label={k.label} hint={k.hint} state={i() === at() ? "cursor" : undefined} onPoint={() => setAt(i())} onPick={() => pick(k)} />
      )}</For>
      <input ref={input} class="ui-field arc-q wide" placeholder="…or a command to run instead, e.g. claude --resume (Enter)" value={custom()} onInput={(e) => setCustom(e.currentTarget.value)} />
    </Dialog>
  );
}
