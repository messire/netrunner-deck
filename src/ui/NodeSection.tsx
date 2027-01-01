import { Show, type JSX } from "solid-js";
import { FoldIcon } from "./Icon";
import { Notice } from "./Notice";

/**
 * What a node's section in Deck Config holds: `settings`, Deck's own settings for that
 * node (identities, auto-switch); `service`, a service that runs on the node and is asked
 * over its bridge (ICE, Cyberware), so it can fail with an error.
 */
export type NodeSectionKind = "settings" | "service";

/** One node's fold in a Deck Config section: its name as the summary, the body, the last error under it. */
export function NodeSection(p: { kind: NodeSectionKind; name: string; error?: string | null; children: JSX.Element }) {
  return (
    <details class={p.kind === "service" ? "acc-server ice-node" : "acc-server"} open>
      <summary><FoldIcon open={false} /><span class="lbl">{p.name.toUpperCase()}</span></summary>
      {p.children}
      <Show when={p.error}>{(e) => <div role="alert"><Notice tone="danger">{e()}</Notice></div>}</Show>
    </details>
  );
}
