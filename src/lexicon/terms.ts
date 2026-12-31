/**
 * How Deck's canonical words are built. A lexicon set (`sets/`) gives only
 * the base words: entities, section names, verbs, states, a few participles
 * and its approved exceptions. Everything else (actions, messages, empty
 * states, counted words) is derived here the same way for every set.
 * Rules, exceptions and what may be added: docs/lexicon.md. Sentences built
 * from these words live in `copy.ts`.
 */

export type EntityKey =
  | "run" | "identity" | "node" | "agent" | "daemon" | "construct" | "task" | "loadout" | "link" | "quickhack" | "archive" | "alert" | "message" | "request" | "quota" | "attachment";

export type SectionKey =
  | "app" | "runs" | "activityMatrix" | "identities" | "nodes" | "loadout" | "loadoutSync" | "loadoutCatalogue" | "archives" | "quickhacks" | "constructs" | "tasks"
  | "uplink" | "daemons" | "deckConfig" | "commandInterface" | "keyVault" | "comms" | "connections" | "alerts" | "rigControl" | "updates"
  | "ice" | "cyberware" | "persona" | "appearance"
  /** In the bots' panel: what waits for the user's word, and what the bots noted. */
  | "decisions" | "ledger"
  /** What the model calls of the nodes cost. */
  | "telemetry"
  /** Inside it: where Deck is slow (#169). */
  | "health";

export type VerbKey =
  | "new" | "add" | "init" | "execute" | "resume" | "abort" | "terminate" | "establish" | "close" | "switch" | "scan" | "rescan" | "refresh"
  | "sync" | "slot" | "unslot" | "archive" | "restore" | "reboot" | "remove" | "delete" | "copy" | "move" | "rename" | "update" | "open"
  | "allow" | "deny" | "confirm" | "cancel";

export type StateKey =
  | "initializing" | "executing" | "standby" | "inputRequired" | "active" | "inactive" | "complete" | "failed" | "aborted" | "terminated"
  | "flatlined" | "archived" | "online" | "offline" | "synced" | "depleted" | "unknown"
  /** How a bot's life ended. */
  | "succeeded" | "calledOff" | "expired" | "replaced";

/**
 * Participles and small words that join an entity in a message
 * (`NODE` + `REBOOTING`). Shared English stays the same in every set; a set
 * changes one only where its verb changes (REBOOT → RESTART: REBOOTING → RESTARTING).
 * Never build a word form from a verb (`${verb}NING`, `${verb}d`): English
 * does not inflect that regularly; every form a sentence needs is listed here
 * or is a state.
 */
export type PhraseKey =
  | "establishing" | "closed" | "lost" | "restored" | "scanning" | "scanningFor" | "detected" | "rebooting" | "switching" | "switched" | "syncing"
  | "mismatch" | "slotted" | "unslotted" | "reset" | "accessDenied" | "accessGranted" | "update" | "available" | "installing"
  | "always" | "pending" | "noData"
  /** Prose: a run that waits for work ("wait until it is on standby"). */
  | "onStandby"
  /** Prose verb for an alert ("alert when a run requires input"). */
  | "alertVerb"
  /** Prose: a node Deck has a link to ("on every linked node"). */
  | "linked"
  /** An archived entry without a name. */
  | "unnamed";

export type FlavorKey = "later" | "memoryDefrag" | "afterlife" | "allQuiet" | "healthClear" | "overloaded";

export type AppearanceKey = "name" | "theme" | "mode" | "lexicon" | "dark" | "light" | "system";

/**
 * Words Deck used before Lexicon v1: they still find a command in every set
 * (never shown). The only hand-kept search words: each set's own labels and
 * hints find a command because `actions.ts` derives its keys from every
 * registered set (`searchWords`). Not part of a set.
 */
export const LEGACY_SEARCH = {
  run: "session agent open",
  identity: "account switch",
  identities: "accounts refresh",
  loadout: "harness config claude.md skills agents",
  uplink: "uplink pull updates git",
  archives: "history archive sessions",
  archiveSpace: "archive close store",
} as const;

/** The base words of one lexicon set. Every key is required: a set is complete or it does not build. */
export interface Vocabulary {
  /** One upper-case label and its plural. The word inside a sentence is the same, lower-cased. */
  entities: { readonly [K in EntityKey]: readonly [one: string, many: string] };
  /** Approved names of screens and panels; they win over names derived from an entity. */
  sections: (e: Entities) => { readonly [K in SectionKey]: string };
  verbs: { readonly [K in VerbKey]: string };
  states: { readonly [K in StateKey]: string };
  phrases: { readonly [K in PhraseKey]: string };
  /**
   * Approved one-off wording. Adding to it needs the owner's OK. A set
   * without such a phrase gives a plain one, or "" for a purely decorative
   * sign (the surface then shows nothing).
   */
  flavor: { readonly [K in FlavorKey]: string };
  /**
   * The labels of the appearance settings (DECK CONFIG › its appearance
   * section): its three choices and the colour modes. `name` is this set's own
   * name, shown as a lexicon choice in whichever set is active.
   */
  appearance: { readonly [K in AppearanceKey]: string };
  /**
   * Whole sentences of `wording` this set replaces, by path (`rig.note`), where
   * the shared sentence is not grammatical in its words. Each is listed in
   * docs/lexicon.md; a path that is not a sentence fails the build of the set.
   */
  copy?: Readonly<Record<string, string>>;
}

const entity = (one: string, many: string) => ({
  one, many,
  /** The same word inside a sentence. */
  word: one.toLowerCase(),
  words: many.toLowerCase(),
});
export type Entity = ReturnType<typeof entity>;
export type Entities = { readonly [K in EntityKey]: Entity };

/** Names that are never translated into the lexicon (see docs/lexicon.md). The same in every set. */
export const protectedTerms = [
  "REPOSITORY", "WORKTREE", "BRANCH", "COMMIT", "PULL", "PUSH", "CLONE", "FETCH", "MERGE", "DIFF", "SHELL", "TERMINAL", "TAB", "PANE",
  "MODEL", "TOKEN", "CONTEXT", "PERMISSION MODE", "MCP", "SKILL", "HOOK", "RULE", "SSH", "API", "CLI", "GIT", "GITHUB",
  "CLAUDE", "CODEX", "GEMINI", "COPILOT", "HERDR",
] as const;

/** Pure. Every term of one set, derived from its base words. */
export function buildTerms(v: Vocabulary) {
  const entities = Object.fromEntries(Object.entries(v.entities).map(([k, [one, many]]) => [k, entity(one, many)])) as Entities;
  const sections = v.sections(entities);
  const { verbs, states, phrases: x } = v;

  const derive = <const K extends VerbKey>(noun: string, keys: readonly K[]) =>
    Object.fromEntries(keys.map((k) => [k, `${verbs[k]} ${noun}`])) as { readonly [P in K]: string };

  /** Complete action labels, only for operations Deck has. */
  const actions = {
    run: derive(entities.run.one, ["new", "init", "resume", "abort", "close", "archive", "restore", "rename", "delete"]),
    runs: derive(entities.run.many, ["delete"]),
    identity: derive(entities.identity.one, ["add", "switch", "remove", "rename"]),
    identities: derive(entities.identity.many, ["refresh"]),
    node: derive(entities.node.one, ["add", "remove", "rename", "reboot", "terminate"]),
    nodes: derive(entities.node.many, ["scan", "rescan", "reboot"]),
    link: derive(entities.link.one, ["establish", "close", "restore"]),
    loadout: derive(entities.loadout.one, ["sync", "scan", "copy", "update", "open"]),
    daemon: derive(entities.daemon.one, ["init", "terminate"]),
    construct: derive(entities.construct.one, ["new", "resume", "rename", "move", "delete"]),
    quickhack: derive(entities.quickhack.one, ["slot", "unslot", "execute"]),
    archives: derive(entities.archive.many, ["open"]),
    uplink: derive(sections.uplink, ["open"]),
    attachment: derive(entities.attachment.one, ["add", "remove"]),
    request: { allow: verbs.allow, alwaysAllow: `${x.always} ${verbs.allow}`, deny: verbs.deny },
  } as const;

  const linkStates = {
    establishing: `${x.establishing} ${entities.link.one}`,
    active: `${entities.link.one} ${states.active}`,
    /** Closed on purpose; `lost` is a failure. */
    closed: `${entities.link.one} ${x.closed}`,
    lost: `${entities.link.one} ${x.lost}`,
    restored: `${entities.link.one} ${x.restored}`,
  } as const;

  const { run, identity, node, loadout, daemon, quickhack, quota } = entities;

  const messages = {
    run: {
      initializing: `${run.one} ${states.initializing}`, executing: `${run.one} ${states.executing}`,
      complete: `${run.one} ${states.complete}`, aborted: `${run.one} ${states.aborted}`, archived: `${run.one} ${states.archived}`,
    },
    node: {
      scanning: `${x.scanningFor} ${node.many}`, detected: `${node.one} ${x.detected}`, offline: `${node.one} ${states.offline}`,
      rebooting: `${node.one} ${x.rebooting}`, flatlined: `${node.one} ${states.flatlined}`,
    },
    link: linkStates,
    identity: {
      switching: `${x.switching} ${identity.one}`, switched: `${identity.one} ${x.switched}`, switchFailed: `${identity.one} ${verbs.switch} ${states.failed}`,
    },
    loadout: {
      syncing: `${loadout.one} ${x.syncing}`, synced: `${loadout.one} ${states.synced}`, mismatch: `${loadout.one} ${x.mismatch}`, syncFailed: `${loadout.one} ${verbs.sync} ${states.failed}`,
    },
    daemon: {
      initializing: `${daemon.one} ${states.initializing}`, executing: `${daemon.one} ${states.executing}`, complete: `${daemon.one} ${states.complete}`,
      terminated: `${daemon.one} ${states.terminated}`, flatlined: `${daemon.one} ${states.flatlined}`,
    },
    quickhack: {
      slotted: `${quickhack.one} ${x.slotted}`, unslotted: `${quickhack.one} ${x.unslotted}`, executing: `${quickhack.one} ${states.executing}`,
      complete: `${quickhack.one} ${states.complete}`, failed: `${quickhack.one} ${states.failed}`,
    },
    quota: { depleted: `${quota.one} ${states.depleted}`, reset: `${quota.one} ${x.reset}` },
    request: { inputRequired: states.inputRequired, denied: x.accessDenied, granted: x.accessGranted },
    update: { available: `${x.update} ${x.available}`, installing: `${x.update} ${x.installing}`, complete: `${x.update} ${states.complete}`, failed: `${x.update} ${states.failed}` },
  } as const;

  /** Only where it is true: an unknown or unreachable list is not an empty one. */
  const empty = {
    runs: `NO ${run.many}`,
    activeRuns: `NO ${states.active} ${run.many}`,
    archivedRuns: `NO ${states.archived} ${run.many}`,
    identities: `NO ${identity.many}`,
    activeIdentity: `NO ${states.active} ${identity.one}`,
    nodes: `NO ${node.many} ${x.detected}`,
    activeLinks: `NO ${states.active} ${entities.link.many}`,
    daemons: `NO ${daemon.many}`,
    quickhacks: `NO ${quickhack.many} ${x.slotted}`,
    constructs: `NO ${entities.construct.many}`,
    messages: `NO ${entities.message.many}`,
    requests: `NO ${x.pending} ${entities.request.many}`,
    alerts: `NO ${entities.alert.many}`,
    data: x.noData,
  } as const;

  return {
    entities, sections, verbs, actions, states, linkStates, messages, empty,
    flavor: v.flavor,
    appearance: v.appearance,
    /** The pre-v1 search words, the same in every set (`LEGACY_SEARCH`). */
    searchAliases: LEGACY_SEARCH, protectedTerms,
    /** Set-only prose words (participles for sentences); not labels of their own. */
    phrases: x,
  } as const;
}

export type Terms = ReturnType<typeof buildTerms>;

/** Pure. `3 runs`, `1 identity`: a counted entity inside a sentence. */
export const countIn = (t: Terms, n: number, key: EntityKey) => `${n} ${nounIn(t, n, key)}`;

/** Pure. The entity's word for that many, without the number. */
export const nounIn = (t: Terms, n: number, key: EntityKey) => (n === 1 ? t.entities[key].word : t.entities[key].words);

/** Pure. `3 branches`: a counted word that is not an entity. The same in every set. */
export const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

/** Reported run statuses (api `AgentStatus`) and how each set's states show them. */
const RUN_STATES: Record<string, StateKey> = { working: "executing", blocked: "inputRequired", idle: "standby", done: "complete", unknown: "unknown" };
/** Pure. How a run's reported status is shown. A status Deck does not know keeps its own name. */
export const runStateIn = (t: Terms, status: string): string => (Object.hasOwn(RUN_STATES, status) ? t.states[RUN_STATES[status]] : status.toUpperCase());

const DAEMON_STATES: Record<string, StateKey> = { running: "executing", done: "complete", failed: "failed", stopped: "terminated" };
/** Pure. How a daemon's state is shown. */
export const daemonStateIn = (t: Terms, state: string): string => (Object.hasOwn(DAEMON_STATES, state) ? t.states[DAEMON_STATES[state]] : state.toUpperCase());
