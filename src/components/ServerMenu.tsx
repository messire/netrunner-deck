import { For, Show, createSignal, onCleanup, onMount } from "solid-js";
import { dotOf, labelOf, type ServerView } from "../servers";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import type { NodeNote } from "./Orchestrators";
import { cursorAfter, focusSoon, listenOutsidePress } from "../ui";
export { dotOf } from "../servers";

/** What the deck tab shows: every connected server, or one. */
export type Scope = "all" | string;

const versionOf = (s: ServerView) =>
  s.status.version ? `${s.kind} ${s.status.version}${s.status.protocol != null ? ` · p${s.status.protocol}` : ""}` : s.kind;

/**
 * The server menu under the active NETRUNNER DECK tab: show ALL or one
 * server (a filter, nothing reconnects), connect a found one, open SERVERS.
 * ↑↓ move, Enter picks, Esc closes; Alt+0…9 work without opening it.
 */
export default function ServerMenu(p: {
  connected: ServerView[];
  offered: ServerView[];
  scope: Scope;
  panes: (server: string) => number;
  /** How far what is shown of it can be trusted, when that is to be said. */
  mark?: (server: string) => NodeNote | null;
  onScope: (s: Scope) => void;
  onConnect: (id: string) => void;
  onManage: () => void;
  onClose: () => void;
}) {
  let box!: HTMLDivElement;
  const items = () => [...box.querySelectorAll<HTMLElement>("[role^=menuitem]:not([aria-disabled=true])")];
  const move = (d: number) => {
    const xs = items();
    const to = cursorAfter(d > 0 ? "ArrowDown" : "ArrowUp", xs.indexOf(document.activeElement as HTMLElement), xs.length, "wrap");
    if (to !== null) xs[to]?.focus();
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); p.onClose(); }
    else if (e.key === "ArrowDown") { e.preventDefault(); move(1); }
    else if (e.key === "ArrowUp") { e.preventDefault(); move(-1); }
  };
  const [ready, setReady] = createSignal(false);
  onMount(() => {
    focusSoon(() => box.querySelector<HTMLElement>("[aria-checked=true]") ?? items()[0], { then: () => setReady(true) });
    // The DECK tab opened it and toggles it: a press there is not "outside".
    onCleanup(listenOutsidePress(window, (t) => !!t.closest(".srv-menu") || !!t.closest(".vtab.deck"), () => p.onClose()));
  });
  const pick = (fn: () => void) => { p.onClose(); fn(); };
  const total = () => p.connected.reduce((n, s) => n + p.panes(s.id), 0);
  const online = () => p.connected.filter((s) => s.status.state === "online").length;

  return (
    <div ref={box} class="srv-menu ui-pop" id="srv-menu" role="menu" aria-label={lexicon.sections.nodes} onKeyDown={onKey} data-ready={ready()}>
      <div class="ui-pop-t">{wording.nodeMenu.show}</div>
      <button class="ui-row" role="menuitemradio" aria-checked={p.scope === "all"} onClick={() => pick(() => p.onScope("all"))}>
        <span class="chk">{p.scope === "all" ? "✓" : ""}</span>
        <span class={`dot ${online() === p.connected.length ? "ok" : online() ? "warn" : "bad"}`} />
        <span class="txt"><span class="nm">{wording.nodeMenu.all}</span><span class="sub">{wording.nodeMenu.summary(online(), p.connected.length, total())}</span></span>
        <span class="cnt">Alt+0</span>
      </button>
      <Show when={p.connected.length}><hr /></Show>
      <For each={p.connected}>{(s, i) => (
        <button class="ui-row" role="menuitemradio" aria-checked={p.scope === s.id} onClick={() => pick(() => p.onScope(s.id))} title={s.status.error ?? p.mark?.(s.id)?.title ?? s.address}>
          <span class="chk">{p.scope === s.id ? "✓" : ""}</span>
          <span class={`dot ${dotOf(s)}`} />
          <span class="txt"><span class="nm">{labelOf(s)}</span><span class="sub">{s.status.state === "offline" ? lexicon.states.offline : versionOf(s)}{p.mark?.(s.id) ? ` · ${p.mark(s.id)!.text}` : ""}</span></span>
          <span class="cnt">{p.panes(s.id)}{i() < 9 ? ` · Alt+${i() + 1}` : ""}</span>
        </button>
      )}</For>
      <Show when={p.offered.length}>
        <hr />
        <div class="ui-pop-t">{wording.nodeMenu.found}</div>
        <For each={p.offered}>{(s) => (
          <button role="menuitem" class="offer ui-row" onClick={() => pick(() => p.onConnect(s.id))} title={s.status.error ?? s.address}>
            <span class="chk" />
            <span class={`dot off ${s.new ? "new" : ""}`} />
            <span class="txt"><span class="nm">{labelOf(s)}</span><span class="sub">{s.status.state === "offline" ? wording.nodeMenu.noAccess : versionOf(s)}</span></span>
            <span class="cnt cy">{wording.nodeMenu.establish}</span>
          </button>
        )}</For>
      </Show>
      <hr />
      <button role="menuitem" class="foot ui-row" onClick={() => pick(p.onManage)}><span>{wording.nodeMenu.manage}</span><span class="cnt">Ctrl+,</span></button>
    </div>
  );
}
