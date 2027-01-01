import type { JSX } from "solid-js";
import Reveal from "../components/Reveal";
import type { StateName } from "../theme/icons";
import { FoldIcon, StateIcon } from "./Icon";

/**
 * Where a server section stands.
 * - `tree`: the run tree. A server that is down keeps its last tree on screen, locked
 *   (`inert`, `aria-disabled`).
 * - `view`: a whole-window view (archives, loadout, uplink, quickhacks). A server that is
 *   down shows its error in place of the content, so there is nothing to lock.
 */
export type ServerSectionVariant = "tree" | "view";

/** The link's state, as the mark at the left of the name shows it. */
export type ServerLink = "ok" | "wait" | "bad";
const LINK_STATE: Record<ServerLink, StateName> = { ok: "linked", wait: "queued", bad: "lost" };

/**
 * One server's fold in a list of servers: the header row (fold arrow, link mark, name,
 * marks, count) and the body that folds under it. Where the fold state lives, and what a
 * click does besides folding (fold all with a modifier), is the caller's.
 */
export function ServerSection(p: {
  variant: ServerSectionVariant;
  name: string;
  link: ServerLink;
  /** Down: the header turns red, the body is dimmed (and locked in the tree). */
  down: boolean;
  folded: boolean;
  onFold: (e: MouseEvent) => void;
  /** The header's tooltip. */
  title: string;
  /** Between the name and the count: badges, a button. */
  marks?: JSX.Element;
  count: JSX.Element;
  children: JSX.Element;
}) {
  const tree = p.variant === "tree";
  return (
    <div class={`srv-sec ${tree ? "" : "view-sec "}${p.down ? "down" : ""}`}>
      <div class={p.down ? "row srv ui-row is-error" : "row srv ui-row"} title={p.title} onClick={(e) => p.onFold(e)}>
        <button class="car cy" aria-expanded={!p.folded} title={p.folded ? "expand" : "collapse"} onClick={(e) => { e.stopPropagation(); p.onFold(e); }}><FoldIcon open={!p.folded} /></button>
        <StateIcon state={LINK_STATE[p.link]} />
        <span class="nm">{p.name.toUpperCase()}</span>
        {p.marks}
        <span class="cnt">{p.count}</span>
      </div>
      <Reveal when={!p.folded}>
        <div class="srv-body" inert={tree ? p.down : undefined} aria-disabled={tree ? p.down : undefined}>{p.children}</div>
      </Reveal>
    </div>
  );
}
