import { For, Show, createMemo } from "solid-js";
import { serverOf } from "../servers";
import { chatsOf, stateOf, whereOf } from "../orchestra";
import { indexTree } from "../tree";
import { paneName, type Bookmark } from "../nav";
import type { Pane, Tree } from "../api";
import { chatState } from "../lexicon";
import { wording } from "../lexicon/copy";
import { RunMark } from "../ui";

/** The bookmarked sessions, above everything else in the sidebar: one click from any other. */
export default function Bookmarks(p: {
  tree?: Tree;
  list: Bookmark[];
  selectedPane: string | null;
  /** Names of the servers, when more than one is shown. */
  serverName: (id: string) => string | undefined;
  onSelect: (pane: string) => void;
  onRemove: (pane: string) => void;
  onMenu: (e: MouseEvent, pane: Pane) => void;
}) {
  const index = createMemo(() => indexTree(p.tree));
  const chats = createMemo(() => chatsOf(p.tree, index()));
  const open = createMemo(() => p.list.map((b) => b.pane).filter((id) => index().panes.has(id)));
  return (
    <Show when={open().length}>
      <nav class="bm" aria-label={wording.nav.bookmarks}>
        <div class="bm-hd">★ {wording.nav.bookmarks}</div>
        <For each={open()}>{(id) => {
          const pane = () => index().panes.get(id);
          /** As the activity matrix has it; a pane without an agent is no chat there. */
          const state = () => chats().get(id)?.state ?? stateOf(pane()?.agent_status ?? "unknown", false);
          const name = () => paneName(index(), id);
          /** Who started it, else where it works. */
          const from = () => {
            const c = chats().get(id);
            return c ? chats().get(c.owner ?? "")?.label ?? whereOf(c).repo : "";
          };
          const about = () => [name(), from(), p.serverName(serverOf(id)), chatState(state())].filter(Boolean).join(" · ");
          return (
            <div class="bm-line">
              <button class={`bm-it ${id === p.selectedPane ? "sel" : ""}`} aria-current={id === p.selectedPane ? "true" : undefined}
                      title={about()} aria-label={about()}
                      onClick={() => p.onSelect(id)} onContextMenu={(e) => { e.preventDefault(); const x = pane(); if (x) p.onMenu(e, x); }}>
                <RunMark state={state()} />
                <span class="nm">{name()}</span>
                <span class="from">{from()}</span>
              </button>
              <button class="bm-x" title={wording.nav.unmark} aria-label={`${wording.nav.unmark}: ${name()}`} onClick={() => p.onRemove(id)}>×</button>
            </div>
          );
        }}</For>
      </nav>
    </Show>
  );
}
