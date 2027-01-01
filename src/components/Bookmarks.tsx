import { For, Show, createMemo } from "solid-js";
import { serverOf } from "../servers";
import { chatsOf, stateOf, whereOf } from "../orchestra";
import { indexTree } from "../tree";
import { CLOSED_KEEP_MS, paneName, type Bookmark } from "../nav";
import type { Pane, Tree } from "../api";
import { chatState, lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { Badge, Icon, RUN_STATE, StateIcon } from "../ui";
import { spoken, type About, type RunTip } from "./Cells";

/** The bookmarked sessions, above everything else in the sidebar: one click from any other. */
export default function Bookmarks(p: {
  tip: RunTip;
  tree?: Tree;
  list: Bookmark[];
  selectedPane: string | null;
  /** Names of the servers, when more than one is shown. */
  serverName: (id: string) => string | undefined;
  /** Its last known tree is what is shown: the server cannot be reached. */
  isOffline?: (server: string) => boolean;
  onSelect: (pane: string) => void;
  onRemove: (pane: string) => void;
  onMenu: (e: MouseEvent, pane: Pane) => void;
}) {
  const index = createMemo(() => indexTree(p.tree));
  const chats = createMemo(() => chatsOf(p.tree, index()));
  const open = createMemo(() => p.list.map((b) => b.pane).filter((id) => index().panes.has(id)));
  /** Closed ones, until they are restored, removed or too old. */
  const closed = createMemo(() => p.list.filter((b) => b.closed !== undefined && !index().panes.has(b.pane)));
  const Remove = (q: { id: string; name: string }) => <button class="bm-x" title={wording.nav.unmark} aria-label={`${wording.nav.unmark}: ${q.name}`} onClick={() => p.onRemove(q.id)}><Icon name="action.close" /></button>;
  return (
    <Show when={open().length || closed().length}>
      <nav class="bm" aria-label={wording.nav.bookmarks}>
        <div class="bm-hd"><Icon name="nav.bookmark" /> {wording.nav.bookmarks}<span class="cnt">{String(open().length + closed().length).padStart(2, "0")}</span></div>
        <For each={open()}>{(id) => {
          const pane = () => index().panes.get(id);
          const offline = () => p.isOffline?.(serverOf(id)) ?? false;
          /** As the activity matrix has it; a pane without an agent is no chat there. What an offline server said last is not what is so now. */
          const state = () => offline() ? "unknown" : chats().get(id)?.state ?? stateOf(pane()?.agent_status ?? "unknown", false);
          const name = () => paneName(index(), id);
          /** Who started it, else where it works. */
          const from = () => {
            const c = chats().get(id);
            return c ? chats().get(c.owner ?? "")?.label ?? whereOf(c).repo : "";
          };
          const about = (): About => ({ name: name(), state: RUN_STATE[state()], word: offline() ? lexicon.states.offline : chatState(state()), lines: [from(), p.serverName(serverOf(id)), pane()?.cwd] });
          return (
            <div class="bm-line ui-row" classList={{ sel: id === p.selectedPane }}>
              <button class="bm-it" aria-current={id === p.selectedPane ? "true" : undefined}
                      aria-label={spoken(about())} {...p.tip.handlers(about)}
                      onClick={() => p.onSelect(id)} onContextMenu={(e) => { e.preventDefault(); const x = pane(); if (x) p.onMenu(e, x); }}>
                <StateIcon state={RUN_STATE[state()]} />
                <span class="nm">{name()}</span>
                <span class="from">{from()}</span>
                <Show when={offline()}><Badge size="compact">{lexicon.states.offline}</Badge></Show>
              </button>
              <Remove id={id} name={name()} />
            </div>
          );
        }}</For>
        <For each={closed()}>{(b) => {
          const name = () => b.name ?? lexicon.phrases.unnamed;
          const until = () => new Date(b.closed! + CLOSED_KEEP_MS).toLocaleDateString([], { day: "2-digit", month: "2-digit", year: "numeric" });
          return (
            <div class="bm-line ui-row">
              <span class="bm-it" style={{ cursor: "default" }} title={[name(), p.serverName(serverOf(b.pane)), lexicon.phrases.closed, wording.nav.closedHint(until())].filter(Boolean).join(" · ")}>
                <StateIcon state="unknown" />
                <span class="nm">{name()}</span>
                <span class="from" />
                <Badge size="compact">{lexicon.phrases.closed}</Badge>
              </span>
              <Remove id={b.pane} name={name()} />
            </div>
          );
        }}</For>
      </nav>
    </Show>
  );
}
