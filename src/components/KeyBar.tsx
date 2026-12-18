import { Show } from "solid-js";
import type { Account, Tree } from "../api";
import { localId } from "../servers";
import { accountLabel } from "../api";
import { buildLine } from "../build";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";

/** Key hints: only keys Deck really handles (src/actions.ts), plus the mouse actions; the build on the right. */
/** Background jobs shown above the keys while they run: archive deletes. */
export interface JobLine { done: number; total: number; queued: number; left: number }

export default function KeyBar(p: { tree?: Tree; selectedPane: string | null; account?: Account; waiting: number; server?: { name: string; kind: string; version: string | null }; jobs?: JobLine | null }) {
  const where = () => {
    const pane = p.tree?.panes.find((x) => x.pane_id === p.selectedPane);
    return pane ? `${localId(pane.workspace_id)} · ${localId(pane.tab_id)} · ${localId(pane.pane_id)}` : "—";
  };
  return (
    <div class="bottom">
    <Show when={p.jobs}>{(j) => (
      <div class="jobline">
        <span class="on">▞ {wording.archives.jobDeleting(j().done, j().total)}</span>
        <Show when={j().queued}><span>{wording.archives.jobQueued(j().queued)}</span></Show>
        <span>{wording.archives.jobLeft(j().left)}</span>
      </div>
    )}</Show>
    <footer class="keys">
      <span><b>F1</b>{wording.keys.identity}</span>
      <span class={p.waiting ? "o" : ""}><b>F2</b>{wording.keys.input(p.waiting)}</span>
      <span><b>CTRL+K</b>{lexicon.sections.commandInterface}</span>
      <span><b>R-CLICK</b>{wording.keys.menu}</span>
      <div class="right"><span>{where()}</span><span class="d">◆ {p.account ? accountLabel(p.account) : lexicon.empty.activeIdentity}</span>
        <span class="build" title={`Netrunner Deck ${__DECK_VERSION__}, commit ${__DECK_COMMIT__}, built ${new Date(__DECK_BUILT__).toLocaleString()}${p.server ? `
${p.server.name}: ${p.server.kind} ${p.server.version ?? "?"}` : ""}`}>
          {buildLine(__DECK_VERSION__, __DECK_COMMIT__, import.meta.env.DEV)}{p.server?.version ? ` · ${p.server.kind} ${p.server.version}` : ""}
        </span></div>
    </footer>
    </div>
  );
}
