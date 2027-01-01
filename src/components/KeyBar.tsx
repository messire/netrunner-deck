import { Show, type JSX } from "solid-js";
import type { Account, Tree } from "../api";
import { localId } from "../servers";
import { accountLabel } from "../api";
import { Icon } from "../ui";
import { buildLine } from "../build";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";

/** A key cap and what it does. `waits`: somebody waits for it. */
const Key = (p: { cap: string; waits?: boolean; children: JSX.Element }) => <span class="key" classList={{ o: p.waits }}><kbd>{p.cap}</kbd>{p.children}</span>;

/** Key hints: only keys Deck really handles (src/actions.ts), each only where it does something, plus the right click; the build on the right. */
export default function KeyBar(p: { tree?: Tree; selectedPane: string | null; account?: Account; waiting: number; deck: boolean; server?: { name: string; kind: string; version: string | null } }) {
  const where = () => {
    const pane = p.tree?.panes.find((x) => x.pane_id === p.selectedPane);
    return pane ? `${localId(pane.workspace_id)} · ${localId(pane.tab_id)} · ${localId(pane.pane_id)}` : "—";
  };
  return (
    <footer class="keys">
      <Key cap="F1">{wording.keys.identity}</Key>
      <Key cap="CTRL+K">{lexicon.sections.commandInterface}</Key>
      <Key cap="CTRL+,">{lexicon.sections.deckConfig}</Key>
      <Show when={p.deck}><Key cap="R-CLICK">{wording.keys.menu}</Key></Show>
      <Show when={p.waiting}><Key cap="F2" waits>{wording.keys.input(p.waiting)}</Key></Show>
      <div class="right"><Show when={p.deck}><span class="where">{where()}</span></Show><span class="who d"><Show when={p.account}><Icon name="action.check" /> </Show>{p.account ? accountLabel(p.account) : lexicon.empty.activeIdentity}</span>
        <span class="build" title={`Netrunner Deck ${__DECK_VERSION__}, commit ${__DECK_COMMIT__}, built ${new Date(__DECK_BUILT__).toLocaleString()}${p.server ? `
${p.server.name}: ${p.server.kind} ${p.server.version ?? "?"}` : ""}`}>
          {buildLine(__DECK_VERSION__, __DECK_COMMIT__, import.meta.env.DEV)}{p.server?.version ? ` · ${p.server.kind} ${p.server.version}` : ""}
        </span></div>
    </footer>
  );
}
