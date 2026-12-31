/**
 * Zen (ZEN-04 #27): the words of Zen Deck. Only the terms the owner approved (docs/lexicon.md ›
 * Zen) are Zen; every other word is Standard's, so a slot without a Zen term reads as plain
 * technical English, never as an invented one. Derived labels (ADD AVATAR, RESTART TEMPLE,
 * 3 PATHS) come from the shared builders, as in every set. The product name is a lexicon word
 * only here, in the window's own label: the installer, the executable and every identifier
 * stay Netrunner Deck / deck-*.
 */
import type { Vocabulary } from "../terms";
import { standard } from "./standard";

export const zen: Vocabulary = {
  ...standard,

  entities: {
    ...standard.entities,
    run: ["PATH", "PATHS"],
    identity: ["AVATAR", "AVATARS"],
    node: ["TEMPLE", "TEMPLES"],
    agent: ["SPIRIT", "SPIRITS"],
    daemon: ["SPIRIT", "SPIRITS"],
    /** The same in both numbers. */
    construct: ["SHIKIGAMI", "SHIKIGAMI"],
    loadout: ["DISCIPLINE", "DISCIPLINES"],
    quickhack: ["TALISMAN", "TALISMANS"],
  },

  sections: (e) => ({
    ...standard.sections(e),
    app: "ZEN DECK",
    activityMatrix: "GARDEN",
    archives: "SCROLLS",
    uplink: "MESSENGER",
    deckConfig: "HARMONY",
    commandInterface: "RITUALS",
    keyVault: "SEALS",
    comms: "DIALOGUE",
    telemetry: "ABACUS",
    health: "PULSE",
    /** Standard's SERVER RESTARTS, said with this set's word for a server. */
    rigControl: `${e.node.one} RESTARTS`,
  }),

  appearance: { ...standard.appearance, name: "ZEN" },

  flavor: { ...standard.flavor, healthClear: "STILL WATER, NOTHING FOUND", overloaded: "overburdened" },

  /** Standard's whole-sentence exceptions, in Zen's words (docs/lexicon.md). */
  copy: {
    "rig.note": "Idle paths reload at once, running ones after their turn. Every path resumes where it left off.",
    /** SEALS is plural. */
    "vault.none": "NO ACTIVE CONNECTIONS. SEALS live on a temple's machine.",
    "comms.deckOnly": "attachments need a path on a deck-server",
    "comms.tooOld": "this deck-server is too old to take files; it gets them after its next update",
    "comms.abort": "■ INTERRUPT TURN",
    "menu.refreshIdentitiesHint": "avatars and usage limits",
    "config.linkColumn": "ON",
    "title.rebootPending": "discipline synced: a temple needs a restart (HARMONY › TEMPLE RESTARTS)",
  },
};
