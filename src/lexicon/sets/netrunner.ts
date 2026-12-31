/**
 * Netrunner Deck Lexicon v1, as the owner approved it (#15). Change nothing
 * here without that approval: `lexicon.test.ts` compares every word this set
 * builds with `__fixtures__/netrunner-v1.json`.
 */
import type { Vocabulary } from "../terms";

export const netrunner: Vocabulary = {
  entities: {
    run: ["RUN", "RUNS"],
    identity: ["IDENTITY", "IDENTITIES"],
    node: ["NODE", "NODES"],
    /** An agent that works in a chat or in a harness (Claude itself, a sub-agent's definition). */
    agent: ["DAEMON", "DAEMONS"],
    /** What a run started in its background: the panel beside its chat. */
    daemon: ["DAEMON", "DAEMONS"],
    /** A bot a node runs by itself (#67). */
    construct: ["CONSTRUCT", "CONSTRUCTS"],
    /** One piece of a bot's work, in its queue (#121). */
    task: ["GIG", "GIGS"],
    loadout: ["LOADOUT", "LOADOUTS"],
    link: ["LINK", "LINKS"],
    quickhack: ["QUICKHACK", "QUICKHACKS"],
    archive: ["ARCHIVE", "ARCHIVES"],
    alert: ["ALERT", "ALERTS"],
    message: ["MESSAGE", "MESSAGES"],
    request: ["REQUEST", "REQUESTS"],
    quota: ["QUOTA", "QUOTAS"],
    attachment: ["ATTACHMENT", "ATTACHMENTS"],
  },

  sections: (e) => ({
    app: "NETRUNNER DECK",
    runs: e.run.many,
    /** A whole-section name, not RUN MAP. */
    activityMatrix: "ACTIVITY MATRIX",
    identities: e.identity.many,
    nodes: e.node.many,
    loadout: e.loadout.one,
    loadoutSync: `${e.loadout.one} SYNC`,
    loadoutCatalogue: `${e.loadout.one} CATALOGUE`,
    archives: e.archive.many,
    quickhacks: e.quickhack.many,
    constructs: e.construct.many,
    tasks: e.task.many,
    uplink: "UPLINK",
    daemons: e.daemon.many,
    deckConfig: "DECK CONFIG",
    commandInterface: "COMMAND INTERFACE",
    keyVault: "KEY VAULT",
    comms: "COMMS",
    /** Sign-ins to outside services (GitHub), never the link to a node. */
    connections: "CONNECTIONS",
    alerts: e.alert.many,
    rigControl: "RIG CONTROL",
    updates: "UPDATES",
    /** Each node's checks of a run's commands before they execute (guards). */
    ice: "ICE",
    /** Each node's plugins (Herdr's plugin format). */
    cyberware: "CYBERWARE",
    persona: "PERSONA",
    /** Theme, colour mode and lexicon: how the deck looks and speaks (Kiroshi optics). Approved by the owner 2026-12-16. */
    appearance: "OPTICS",
    /** What waits for the user's word (#121). */
    decisions: "YOUR CALL",
    /** What the bots did and why, kept by their node. */
    ledger: "MEMORY",
    telemetry: "TELEMETRY",
    health: "SYSTEM HEALTH",
  }),

  verbs: {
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
  },

  states: {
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
    /** How a construct's life ended (#121). */
    succeeded: "GIG DONE", calledOff: "CALLED OFF", expired: "OUT OF TIME", replaced: "REPLACED",
  },

  phrases: {
    establishing: "ESTABLISHING", closed: "CLOSED", lost: "LOST", restored: "RESTORED",
    scanning: "SCANNING", scanningFor: "SCANNING FOR", detected: "DETECTED", rebooting: "REBOOTING",
    switching: "SWITCHING", switched: "SWITCHED", syncing: "SYNCING", mismatch: "MISMATCH",
    slotted: "SLOTTED", unslotted: "UNSLOTTED", reset: "RESET",
    accessDenied: "ACCESS DENIED", accessGranted: "ACCESS GRANTED",
    update: "UPDATE", available: "AVAILABLE", installing: "INSTALLING",
    always: "ALWAYS", pending: "PENDING", noData: "NO DATA",
    onStandby: "on standby", alertVerb: "alert", linked: "linked", unnamed: "UNIDENTIFIED",
  },

  /** Approved by the owner 2026-12-16 (docs/lexicon.md). */
  appearance: {
    name: "NETRUNNER",
    /** The visual family. */
    theme: "CHROME",
    mode: "VISION MODE",
    /** The words Deck uses. */
    lexicon: "SLANG",
    dark: "DARK", light: "LIGHT", system: "SYSTEM",
  },

  flavor: {
    /** Put a reboot off. */
    later: "LATER, CHOOM",
    /** Claude compacted the context. */
    memoryDefrag: "MEMORY DEFRAG",
    /** Decorative sign in the tab bar. */
    afterlife: "AFTERLIFE",
    /** No bot waits for the user. */
    allQuiet: "ALL QUIET, CHOOM",
    /** System Health found nothing, and everything was measured (#169). */
    healthClear: "NOTHING FOUND, CHOOM",
    /** Too much asked of a CPU, in a sentence. */
    overloaded: "redlined",
  },
};
