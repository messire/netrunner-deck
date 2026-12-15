/**
 * Netrunner Deck Lexicon v1: the one place Deck's canonical words are spelled.
 * Rules, exceptions and what may be added: docs/lexicon.md. Sentences built
 * from these words live in `copy.ts`.
 */

const entity = <O extends string, M extends string>(one: O, many: M) => ({
  one, many,
  /** The same word inside a sentence. */
  word: one.toLowerCase() as Lowercase<O>,
  words: many.toLowerCase() as Lowercase<M>,
});

export const entities = {
  run: entity("RUN", "RUNS"),
  identity: entity("IDENTITY", "IDENTITIES"),
  node: entity("NODE", "NODES"),
  daemon: entity("DAEMON", "DAEMONS"),
  loadout: entity("LOADOUT", "LOADOUTS"),
  link: entity("LINK", "LINKS"),
  quickhack: entity("QUICKHACK", "QUICKHACKS"),
  archive: entity("ARCHIVE", "ARCHIVES"),
  alert: entity("ALERT", "ALERTS"),
  message: entity("MESSAGE", "MESSAGES"),
  request: entity("REQUEST", "REQUESTS"),
  quota: entity("QUOTA", "QUOTAS"),
  attachment: entity("ATTACHMENT", "ATTACHMENTS"),
} as const;
export type EntityKey = keyof typeof entities;

/** Approved names of screens and panels. They win over names derived from an entity. */
export const sections = {
  app: "NETRUNNER DECK",
  runs: entities.run.many,
  activityMatrix: "ACTIVITY MATRIX",
  identities: entities.identity.many,
  nodes: entities.node.many,
  loadout: entities.loadout.one,
  loadoutSync: `${entities.loadout.one} SYNC`,
  loadoutCatalogue: `${entities.loadout.one} CATALOGUE`,
  archives: entities.archive.many,
  quickhacks: entities.quickhack.many,
  uplink: "UPLINK",
  daemons: entities.daemon.many,
  deckConfig: "DECK CONFIG",
  commandInterface: "COMMAND INTERFACE",
  keyVault: "KEY VAULT",
  comms: "COMMS",
  /** Sign-ins to outside services (GitHub), never the link to a node. */
  connections: "CONNECTIONS",
  alerts: entities.alert.many,
  rigControl: "RIG CONTROL",
  updates: "UPDATES",
  /** Each node's checks of a run's commands before they execute (guards). */
  ice: "ICE",
  /** Each node's plugins (Herdr's plugin format). */
  cyberware: "CYBERWARE",
} as const;

export const verbs = {
  new: "NEW", add: "ADD", init: "INIT", execute: "EXECUTE", resume: "RESUME",
  /** Interrupt work in progress. */
  abort: "ABORT",
  /** End a process by force. */
  terminate: "TERMINATE",
  establish: "ESTABLISH", close: "CLOSE", switch: "SWITCH",
  /** Look for things; `refresh` only re-reads what is shown. */
  scan: "SCAN", rescan: "RESCAN", refresh: "REFRESH",
  sync: "SYNC", slot: "SLOT", unslot: "UNSLOT", archive: "ARCHIVE", restore: "RESTORE", reboot: "REBOOT",
  /** Take off a list, nothing is destroyed; `delete` destroys data. */
  remove: "REMOVE", delete: "DELETE",
  copy: "COPY", move: "MOVE", rename: "RENAME", update: "UPDATE", open: "OPEN",
  allow: "ALLOW", deny: "DENY", confirm: "CONFIRM", cancel: "CANCEL",
} as const;
export type VerbKey = keyof typeof verbs;

const derive = <const K extends VerbKey, N extends string>(noun: N, keys: readonly K[]) =>
  Object.fromEntries(keys.map((k) => [k, `${verbs[k]} ${noun}`])) as { readonly [P in K]: `${(typeof verbs)[P]} ${N}` };

/** Complete action labels, only for operations Deck has. */
export const actions = {
  run: derive(entities.run.one, ["new", "init", "resume", "abort", "close", "archive", "restore", "rename", "delete"]),
  runs: derive(entities.run.many, ["delete"]),
  identity: derive(entities.identity.one, ["add", "switch", "remove", "rename"]),
  identities: derive(entities.identity.many, ["refresh"]),
  node: derive(entities.node.one, ["add", "remove", "rename", "reboot", "terminate"]),
  nodes: derive(entities.node.many, ["scan", "rescan", "reboot"]),
  link: derive(entities.link.one, ["establish", "close", "restore"]),
  loadout: derive(entities.loadout.one, ["sync", "scan", "copy", "update", "open"]),
  daemon: derive(entities.daemon.one, ["init", "terminate"]),
  quickhack: derive(entities.quickhack.one, ["slot", "unslot", "execute"]),
  archives: derive(entities.archive.many, ["open"]),
  uplink: derive(sections.uplink, ["open"]),
  attachment: derive(entities.attachment.one, ["add", "remove"]),
  request: { allow: verbs.allow, alwaysAllow: `ALWAYS ${verbs.allow}`, deny: verbs.deny },
} as const;

export const states = {
  initializing: "INITIALIZING",
  executing: "EXECUTING",
  /** Nothing is asked of the user. */
  standby: "STANDBY",
  inputRequired: "INPUT REQUIRED",
  active: "ACTIVE", inactive: "INACTIVE",
  complete: "COMPLETE", failed: "FAILED", aborted: "ABORTED", terminated: "TERMINATED",
  /** Critical failure of a process or a node. */
  flatlined: "FLATLINED",
  archived: "ARCHIVED",
  /** Whether a node answers. */
  online: "ONLINE", offline: "OFFLINE",
  synced: "SYNCED", depleted: "DEPLETED",
  /** Not a state anyone reported: shown as it is. */
  unknown: "UNKNOWN",
} as const;

export const linkStates = {
  establishing: `ESTABLISHING ${entities.link.one}`,
  active: `${entities.link.one} ${states.active}`,
  /** Closed on purpose; `lost` is a failure. */
  closed: `${entities.link.one} CLOSED`,
  lost: `${entities.link.one} LOST`,
  restored: `${entities.link.one} RESTORED`,
} as const;

const { run, identity, node, loadout, daemon, quickhack, quota } = entities;

export const messages = {
  run: {
    initializing: `${run.one} ${states.initializing}`, executing: `${run.one} ${states.executing}`,
    complete: `${run.one} ${states.complete}`, aborted: `${run.one} ${states.aborted}`, archived: `${run.one} ${states.archived}`,
  },
  node: {
    scanning: `SCANNING FOR ${node.many}`, detected: `${node.one} DETECTED`, offline: `${node.one} ${states.offline}`,
    rebooting: `${node.one} REBOOTING`, flatlined: `${node.one} ${states.flatlined}`,
  },
  link: linkStates,
  identity: {
    switching: `SWITCHING ${identity.one}`, switched: `${identity.one} SWITCHED`, switchFailed: `${identity.one} SWITCH ${states.failed}`,
  },
  loadout: {
    syncing: `${loadout.one} SYNCING`, synced: `${loadout.one} ${states.synced}`, mismatch: `${loadout.one} MISMATCH`, syncFailed: `${loadout.one} SYNC ${states.failed}`,
  },
  daemon: {
    initializing: `${daemon.one} ${states.initializing}`, executing: `${daemon.one} ${states.executing}`, complete: `${daemon.one} ${states.complete}`,
    terminated: `${daemon.one} ${states.terminated}`, flatlined: `${daemon.one} ${states.flatlined}`,
  },
  quickhack: {
    slotted: `${quickhack.one} SLOTTED`, unslotted: `${quickhack.one} UNSLOTTED`, executing: `${quickhack.one} ${states.executing}`,
    complete: `${quickhack.one} ${states.complete}`, failed: `${quickhack.one} ${states.failed}`,
  },
  quota: { depleted: `${quota.one} ${states.depleted}`, reset: `${quota.one} RESET` },
  request: { inputRequired: states.inputRequired, denied: "ACCESS DENIED", granted: "ACCESS GRANTED" },
  update: { available: "UPDATE AVAILABLE", installing: "UPDATE INSTALLING", complete: `UPDATE ${states.complete}`, failed: `UPDATE ${states.failed}` },
} as const;

/** Only where it is true: an unknown or unreachable list is not an empty one. */
export const empty = {
  runs: `NO ${run.many}`,
  activeRuns: `NO ${states.active} ${run.many}`,
  archivedRuns: `NO ${states.archived} ${run.many}`,
  identities: `NO ${identity.many}`,
  activeIdentity: `NO ${states.active} ${identity.one}`,
  nodes: `NO ${node.many} DETECTED`,
  activeLinks: `NO ${states.active} ${entities.link.many}`,
  daemons: `NO ${daemon.many}`,
  quickhacks: `NO ${quickhack.many} SLOTTED`,
  messages: `NO ${entities.message.many}`,
  requests: `NO PENDING ${entities.request.many}`,
  alerts: `NO ${entities.alert.many}`,
  data: "NO DATA",
} as const;

/** Approved one-off wording. Adding to it needs the owner's OK. */
export const flavor = {
  /** Put a reboot off. */
  later: "LATER, CHOOM",
  /** Claude compacted the context. */
  memoryDefrag: "MEMORY DEFRAG",
  /** Decorative sign in the tab bar. */
  afterlife: "AFTERLIFE",
} as const;

/** Old words that still find a command in the COMMAND INTERFACE. Never shown. */
export const searchAliases = {
  run: "session agent open",
  identity: "account switch",
  identities: "accounts refresh",
  loadout: "harness config claude.md skills agents",
  uplink: "uplink pull updates git",
  archives: "history archive sessions",
  archiveSpace: "archive close store",
} as const;

/** Names that are never translated into the lexicon (see docs/lexicon.md). */
export const protectedTerms = [
  "REPOSITORY", "WORKTREE", "BRANCH", "COMMIT", "PULL", "PUSH", "CLONE", "FETCH", "MERGE", "DIFF", "SHELL", "TERMINAL", "TAB", "PANE",
  "MODEL", "TOKEN", "CONTEXT", "PERMISSION MODE", "MCP", "SKILL", "HOOK", "RULE", "SSH", "API", "CLI", "GIT", "GITHUB",
  "CLAUDE", "CODEX", "GEMINI", "COPILOT", "HERDR",
] as const;
