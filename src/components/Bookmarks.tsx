import { For, Show, createMemo } from "solid-js";
import { serverOf } from "../servers";
import { chainOf, chatsOf, whereOf } from "../orchestra";
import { paneName, type Bookmark } from "../nav";
import type { AgentStatus, Pane, Tree } from "../api";
import { runState } from "../lexicon";
import { wording } from "../lexicon/copy";

const DOT: Partial<Record<AgentStatus, string>> = { working: "w", blocked: "b", done: "d" };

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
  const chats = createMemo(() => chatsOf(p.tree));
  const open = createMemo(() => p.list.map((b) => b.pane).filter((id) => p.tree?.panes.some((x) => x.pane_id === id)));
  return (
    <Show when={open().length}>
      <nav class="bm" aria-label={wording.nav.bookmarks}>
        <div class="bm-hd">★ {wording.nav.bookmarks}</div>
        <For each={open()}>{(id) => {
          const pane = () => p.tree?.panes.find((x) => x.pane_id === id);
          const status = () => chats().get(id)?.status ?? pane()?.agent_status ?? "unknown";
          const name = () => paneName(p.tree, id);
          /** Who started it, else where it works. */
          const from = () => {
            const c = chats().get(id);
            if (!c) return "";
            return chainOf(chats(), c).pop() ?? whereOf(c).repo;
          };
          return (
            <div class="bm-line">
              <button class={`bm-it ${id === p.selectedPane ? "sel" : ""}`} aria-current={id === p.selectedPane ? "true" : undefined}
                      title={[name(), from(), p.serverName(serverOf(id)), runState(status())].filter(Boolean).join(" · ")}
                      onClick={() => p.onSelect(id)} onContextMenu={(e) => { e.preventDefault(); const x = pane(); if (x) p.onMenu(e, x); }}>
                <i class={`bm-st ${DOT[status()] ?? ""}`} aria-hidden="true" />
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
