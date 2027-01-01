import { RUN_STATE } from "./ui/states";
import { stateOf } from "./orchestra";
import type { StateName } from "./theme/icons";
import type { Agent, Account, Tree } from "./api";
import { LEXICON_IDS, lexicon, lexiconFor, type Terms } from "./lexicon";
import { wording, wordingFor, type Wording } from "./lexicon/copy";
import { LEGACY_SEARCH, runStateIn } from "./lexicon/terms";

/**
 * M3: global hotkeys and the command palette, as pure functions so they can be
 * tested without a DOM. Deck's hotkeys never reach the pane's PTY: F1, F2 and
 * Ctrl+K are claimed here; Esc is claimed only while an overlay is open, so
 * the CLI keeps Esc (interrupt) the rest of the time.
 */
export type Hotkey = "accounts" | "jump" | "palette" | "close";

export interface KeyLike { key: string; ctrlKey: boolean; altKey: boolean; metaKey: boolean; shiftKey: boolean }

/** Which Deck action a key press is, if any. `overlayOpen` lets Esc close it. */
export function hotkeyOf(e: KeyLike, overlayOpen: boolean): Hotkey | null {
  const plain = !e.ctrlKey && !e.altKey && !e.metaKey;
  if (e.key === "F1" && plain) return "accounts";
  if (e.key === "F2" && plain) return "jump";
  if ((e.key === "k" || e.key === "K") && e.ctrlKey && !e.altKey && !e.metaKey) return "palette";
  if (e.key === "Escape" && plain && overlayOpen) return "close";
  return null;
}

/**
 * F2: the next agent that waits for a human, after the current pane in server
 * order (wrapping). Null when nobody is blocked.
 */
export function nextBlockedPane(tree: Tree | undefined, currentPane: string | null): string | null {
  const blocked = (tree?.agents ?? []).filter((a) => a.agent_status === "blocked");
  if (!blocked.length) return null;
  const i = blocked.findIndex((a) => a.pane_id === currentPane);
  return blocked[(i + 1) % blocked.length].pane_id;
}

export interface Command {
  id: string;
  label: string;
  hint?: string;
  keys?: string;
  danger?: boolean;
  /** The sign before it: how the run or the identity is. */
  state?: StateName;
  /** What the command does, as data: App turns it into an API call. */
  do:
    | { kind: "select"; paneId: string }
    | { kind: "switch"; account: number }
    | { kind: "action"; action: "workspace.create" | "workspace.close" | "tab.create" | "tab.close" | "pane.close" | "pane.split"; id?: string }
    | { kind: "refresh" }
    | { kind: "archive"; id: string; group: boolean }
    | { kind: "view"; view: "deck" | "harness" | "archive" | "uplink" };
}

/** A command's words in one set. */
type Words = (t: Terms, w: Wording) => { label: string; hint?: string };

/** Pure. Words of every registered set, deduplicated: what a command is found by, whatever set is shown. */
export function searchWords(words: (t: Terms, w: Wording) => string | undefined): string {
  const all = LEXICON_IDS.flatMap((id) => (words(lexiconFor(id), wordingFor(id)) ?? "").split(/\s+/));
  return [...new Set(all.filter(Boolean))].join(" ");
}

/**
 * A command whose words come from the lexicon. `label` and `hint` are getters in the active
 * set, read where the palette shows them, so a switch reaches an open palette without new
 * entries. `keys` holds every set's label and hint, then `legacy` (hand-kept pre-v1 words):
 * Netrunner's words find it in Standard and the other way round, with no second dictionary.
 */
function worded(c: Omit<Command, "label" | "hint">, words: Words, legacy = ""): Command {
  const keys = [c.keys ?? "", searchWords((t, w) => { const x = words(t, w); return `${x.label} ${x.hint ?? ""}`; }), legacy].filter(Boolean).join(" ");
  return Object.defineProperties({ ...c, keys } as Command, {
    label: { get: () => words(lexicon, wording).label, enumerable: true },
    hint: { get: () => words(lexicon, wording).hint, enumerable: true },
  });
}

/** Every set's words for how a run is. */
const stateWords = new Map<string, string>();
function wordsOfState(status: Agent["agent_status"]): string {
  let words = stateWords.get(status);
  if (words === undefined) stateWords.set(status, (words = searchWords((t) => runStateIn(t, status))));
  return words;
}

/** Palette entries for the current tree and accounts; order: context actions, agents, accounts. */
export function commands(tree: Tree | undefined, accounts: Account[], currentPane: string | null): Command[] {
  const out: Command[] = [];
  const pane = tree?.panes.find((p) => p.pane_id === currentPane);
  const ws = pane && tree?.workspaces.find((w) => w.workspace_id === pane.workspace_id);
  const tab = pane && tree?.tabs.find((t) => t.tab_id === pane.tab_id);
  out.push({ id: "ws.new", label: "OPEN REPOSITORY", hint: "new space from a repo folder", do: { kind: "action", action: "workspace.create", id: ws?.workspace_id } });
  if (ws) {
    out.push({ id: "tab.new", label: `NEW TAB IN ${ws.label.toUpperCase()}`, hint: "tab.create", do: { kind: "action", action: "tab.create", id: ws.workspace_id } });
    if (tab) out.push({ id: "tab.close", label: `CLOSE TAB ${tab.label.toUpperCase()}`, hint: "tab.close", danger: true, do: { kind: "action", action: "tab.close", id: tab.tab_id } });
    out.push(worded({ id: "ws.archive", do: { kind: "archive", id: ws.workspace_id, group: false } },
      (_, w) => ({ label: `${w.menu.closeArchive} ${ws.label.toUpperCase()}`, hint: w.menu.keepForRestore }), LEGACY_SEARCH.archiveSpace));
    out.push({ id: "ws.close", label: `CLOSE SPACE ${ws.label.toUpperCase()}`, hint: "workspace.close", danger: true, do: { kind: "action", action: "workspace.close", id: ws.workspace_id } });
  }
  out.push(worded({ id: "view.harness", do: { kind: "view", view: "harness" } }, (t, w) => ({ label: t.actions.loadout.open, hint: w.commands.loadoutHint }), LEGACY_SEARCH.loadout));
  out.push(worded({ id: "view.uplink", do: { kind: "view", view: "uplink" } }, (t, w) => ({ label: t.actions.uplink.open, hint: w.commands.uplinkHint }), LEGACY_SEARCH.uplink));
  out.push(worded({ id: "view.archive", do: { kind: "view", view: "archive" } }, (t, w) => ({ label: t.actions.archives.open, hint: w.commands.archivesHint }), LEGACY_SEARCH.archives));
  out.push(worded({ id: "accounts.refresh", do: { kind: "refresh" } }, (t, w) => ({ label: t.actions.identities.refresh, hint: w.commands.identitiesHint }), LEGACY_SEARCH.identities));
  const nameOf = agentNames(tree);
  // Found by every set's word for a run, too.
  const runWords = searchWords((t) => t.entities.run.word);
  for (const a of tree?.agents ?? []) {
    const name = nameOf(a), who = (a.display_agent ?? a.agent ?? "").toUpperCase();
    const fixed = `${a.pane_id} ${a.workspace_id} ${who} ${runWords} ${LEGACY_SEARCH.run}`;
    // Getters: how it is, is read where it is shown, so that a chat's status makes no new entries.
    out.push({
      id: `agent:${a.pane_id}`, do: { kind: "select", paneId: a.pane_id },
      get label() { return name; },
      get state() { return RUN_STATE[stateOf(a.agent_status, false)]; },
      get hint() { return `${who} · ${runStateIn(lexicon, a.agent_status)}`; },
      get keys() { return `${fixed} ${wordsOfState(a.agent_status)}`; },
    });
  }
  for (const acc of accounts) {
    out.push(worded({ id: `account:${acc.number}`, keys: acc.email, state: acc.active ? "done" : "idle", do: { kind: "switch", account: acc.number } },
      (t, w) => ({ label: w.commands.identity(acc.alias ?? acc.email), hint: acc.active ? t.states.active : w.commands.switchHint }), LEGACY_SEARCH.identity));
  }
  return out;
}

/** Session name as the sidebar shows it: workspace (branch), plus the tab when the workspace hosts several agents. */
export const agentName = (tree: Tree | undefined, a: Agent): string => agentNames(tree)(a);

/** The same for many of them: one pass over the tree for all. */
export function agentNames(tree: Tree | undefined): (a: Agent) => string {
  const spaces = new Map(tree?.workspaces.map((w) => [w.workspace_id, w]));
  const tabs = new Map(tree?.tabs.map((x) => [x.tab_id, x.label]));
  const siblings = new Map<string, number>();
  for (const x of tree?.agents ?? []) siblings.set(x.workspace_id, (siblings.get(x.workspace_id) ?? 0) + 1);
  return (a) => {
    if (a.name) return a.name;
    const ws = spaces.get(a.workspace_id);
    const wsName = ws?.worktree?.branch ?? ws?.label ?? a.workspace_id;
    return (siblings.get(a.workspace_id) ?? 1) <= 1 ? wsName : `${wsName} · ${tabs.get(a.tab_id) ?? a.tab_id}`;
  };
}
