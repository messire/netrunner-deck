/**
 * Standard: the same contract in ordinary technical words, for people who do
 * not want the Cyberpunk lexicon. Each word keeps the strict meaning of the
 * Netrunner term it stands for (#15, "Existing concept"); the Netrunner-only
 * exceptions get a plain phrase, or nothing where they were only decoration.
 * Words beyond #15, approved by the owner 2026-12-16: docs/lexicon.md.
 */
import type { Vocabulary } from "../terms";

export const standard: Vocabulary = {
  entities: {
    run: ["SESSION", "SESSIONS"],
    identity: ["ACCOUNT", "ACCOUNTS"],
    node: ["SERVER", "SERVERS"],
    agent: ["AGENT", "AGENTS"],
    daemon: ["BACKGROUND TASK", "BACKGROUND TASKS"],
    construct: ["BOT", "BOTS"],
    task: ["TASK", "TASKS"],
    loadout: ["HARNESS", "HARNESSES"],
    /** The network connection to a server; sign-ins to outside services are the SIGN-INS section. */
    link: ["CONNECTION", "CONNECTIONS"],
    quickhack: ["QUICK ACTION", "QUICK ACTIONS"],
    archive: ["ARCHIVE", "ARCHIVES"],
    alert: ["NOTIFICATION", "NOTIFICATIONS"],
    message: ["MESSAGE", "MESSAGES"],
    request: ["REQUEST", "REQUESTS"],
    quota: ["USAGE LIMIT", "USAGE LIMITS"],
    attachment: ["ATTACHMENT", "ATTACHMENTS"],
  },

  sections: (e) => ({
    /** The product's name, not a term. */
    app: "NETRUNNER DECK",
    runs: e.run.many,
    activityMatrix: `${e.run.one} MAP`,
    identities: e.identity.many,
    nodes: e.node.many,
    loadout: e.loadout.one,
    loadoutSync: `${e.loadout.one} SYNC`,
    loadoutCatalogue: `${e.loadout.one} CATALOGUE`,
    archives: e.archive.one,
    quickhacks: e.quickhack.many,
    constructs: e.construct.many,
    tasks: e.task.many,
    uplink: "PULL LOG",
    daemons: e.daemon.many,
    deckConfig: "PREFERENCES",
    commandInterface: "COMMAND PALETTE",
    keyVault: "SECRETS",
    comms: "CHAT",
    /** Sign-ins to outside services (GitHub): not CONNECTIONS, which is the plural of the network link. */
    connections: "SIGN-INS",
    alerts: e.alert.many,
    rigControl: "SERVER RESTARTS",
    updates: "UPDATES",
    /** "COMMAND GUARDS" wraps in the PREFERENCES list. */
    ice: "GUARDS",
    cyberware: "PLUGINS",
    persona: "PERSONA",
    appearance: "APPEARANCE",
    decisions: "DECISIONS",
    ledger: "RECORDS",
    telemetry: "STATISTICS",
    health: "SYSTEM HEALTH",
  }),

  verbs: {
    new: "NEW", add: "ADD", init: "START",
    /** Only on quick-action buttons and the palette's key help, never in a command's label (search). */
    execute: "RUN",
    resume: "RESUME",
    abort: "INTERRUPT",
    terminate: "STOP",
    /** OPEN a connection; a view is SHOWn (`open`), so the two never share a word. */
    establish: "OPEN", close: "CLOSE", switch: "SWITCH",
    scan: "SCAN", rescan: "RESCAN", refresh: "REFRESH",
    sync: "SYNC", slot: "PIN", unslot: "UNPIN", archive: "ARCHIVE", restore: "RESTORE", reboot: "RESTART",
    remove: "REMOVE", delete: "DELETE",
    copy: "COPY", move: "MOVE", rename: "RENAME", update: "UPDATE",
    /** A view (SHOW ARCHIVES): OPEN is the connection's. */
    open: "SHOW",
    allow: "ALLOW", deny: "DENY", confirm: "CONFIRM", cancel: "CANCEL",
  },

  states: {
    initializing: "STARTING",
    executing: "RUNNING",
    standby: "IDLE",
    inputRequired: "INPUT REQUIRED",
    active: "ACTIVE", inactive: "INACTIVE",
    complete: "COMPLETE", failed: "FAILED", aborted: "INTERRUPTED", terminated: "STOPPED",
    flatlined: "CRASHED",
    archived: "ARCHIVED",
    online: "ONLINE", offline: "OFFLINE",
    /** Alone and after USAGE LIMIT (USAGE LIMIT EXHAUSTED). */
    synced: "SYNCED", depleted: "EXHAUSTED",
    unknown: "UNKNOWN",
    succeeded: "DONE", calledOff: "CANCELLED", expired: "EXPIRED", replaced: "REPLACED",
  },

  phrases: {
    establishing: "OPENING", closed: "CLOSED", lost: "LOST", restored: "RESTORED",
    scanning: "SCANNING", scanningFor: "SCANNING FOR", detected: "FOUND", rebooting: "RESTARTING",
    switching: "SWITCHING", switched: "SWITCHED", syncing: "SYNCING", mismatch: "MISMATCH",
    slotted: "PINNED", unslotted: "UNPINNED", reset: "RESET",
    accessDenied: "ACCESS DENIED", accessGranted: "ACCESS GRANTED",
    update: "UPDATE", available: "AVAILABLE", installing: "INSTALLING",
    always: "ALWAYS", pending: "PENDING", noData: "NO DATA",
    onStandby: "idle", alertVerb: "notify", linked: "connected", unnamed: "UNNAMED",
  },

  appearance: {
    name: "STANDARD",
    theme: "THEME",
    mode: "COLOR MODE",
    lexicon: "TERMINOLOGY",
    dark: "DARK", light: "LIGHT", system: "SYSTEM",
  },

  flavor: {
    later: "LATER",
    memoryDefrag: "CONTEXT COMPACTION",
    /** Only decoration: Standard shows no sign. */
    afterlife: "",
    allQuiet: "NOTHING TO DECIDE",
    healthClear: "NOTHING FOUND",
    overloaded: "overloaded",
  },

  /** Sentences that the shared wording cannot say in these words (docs/lexicon.md). */
  copy: {
    /** "Sessions idle reload" is not English. */
    "rig.note": "Idle sessions reload at once, running ones after their turn. Every session resumes where it left off.",
    /** SECRETS is plural: "The SECRETS lives" is not English. */
    "vault.none": "NO ACTIVE CONNECTIONS. SECRETS live on a server's machine.",
    /** "a deck-server server" says the same word twice. */
    "comms.deckOnly": "attachments need a session on a deck-server",
    /** "this server's deck-server" says it twice. */
    "comms.tooOld": "this deck-server is too old to take files; it gets them after its next update",
    /** The button stops the current turn, not the session (INTERRUPT SESSION would say the opposite). */
    "comms.abort": "■ INTERRUPT TURN",
    /** Every account has its own limits: plural. */
    "menu.refreshIdentitiesHint": "accounts and usage limits",
    /** CONNECTION is wider than the switch column it heads (56 px); the column holds on/off switches. */
    "config.linkColumn": "ON",
    /** "a restart (SERVER RESTARTS)" says it twice; the path says where to go. */
    "title.rebootPending": "harness synced: a server needs a restart (PREFERENCES › SERVER RESTARTS)",
  },
};
