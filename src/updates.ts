/**
 * UPDATES: Deck and each deck-server look for releases of one channel and say
 * what they found; nothing installs until the user asks. Stable (default) has
 * finished releases, Preview also the early ones. Going back to Stable offers
 * its release even when it is older. The channel is chosen once, in Deck, and
 * handed to every linked deck-server, which checks and installs by itself
 * (`deck.server.update.*`).
 */
import { wording } from "./lexicon/copy";
import type { RigInfo } from "./rig";

export type Channel = "stable" | "preview";
/** A release to install; `older`: it goes back to it. */
export interface Offer { version: string; older: boolean }
/** Bots that a release cannot read: they stand still there. `error`: why they could not be made ready for it at all. */
export interface BotsLeft { stopped: string[]; error?: string | null }
/**
 * Why Deck did not begin a server's update, and the panes with something unfinished
 * (`server/crates/deck-accounts/src/update_guard.rs`). `stops`: an older server that would lose
 * it. `older`: the release to go back to would. `unknown`: it did not say.
 */
export interface Postponed { why: "stops" | "older" | "unknown"; turns: string[]; holds: string[]; away: string[]; error?: string | null }
/** The `update` part of `deck.server.info`. */
export interface NodeUpdate {
  channel: Channel;
  /** Why it never updates: a local build, or switched off there. */
  off?: string | null;
  /** The release the running build belongs to, when it knows. */
  release?: string | null;
  /** `stopped`: the bots that would stand still on it, by name; an older deck-server says none. */
  available?: (Offer & { commit: string; stopped?: string[] }) | null;
  /** What became of the bots for the release that is being installed. */
  bots?: BotsLeft | null;
  checked_ms?: number | null;
  installing?: boolean;
  error?: string | null;
}

const KEY = "deck.updateChannel";
export function loadChannel(): Channel {
  try { return localStorage.getItem(KEY) === "preview" ? "preview" : "stable"; } catch { return "stable"; }
}
export function saveChannel(c: Channel) {
  try { localStorage.setItem(KEY, c); } catch { /* storage unavailable */ }
}

/** Deck's own update, as the last check left it. */
export interface DeckUpdate { offer: Offer | null; checked: boolean; installing: boolean; error: string | null }

/** Pure. A failed check, in words: a channel may have no release yet. */
export const checkError = (e: string) => (/\b404\b|valid release JSON/i.test(e) ? wording.updates.noRelease : wording.updates.checkFailed);

/** Pure. The release a deck-server can install now. */
export const nodeOffer = (i: RigInfo | undefined): Offer | null => (i?.update && !i.update.off ? i.update.available ?? null : null);

/** Pure. The running build: its release when known, and the commit. */
export const nodeBuild = (i: RigInfo | undefined) =>
  [i?.update?.release && `v${i.update.release}`, i?.commit?.slice(0, 7)].filter(Boolean).join(" · ");

/** Pure. What a deck-server without an offer says about itself. */
export function nodeNote(online: boolean, i: RigInfo | undefined): string {
  if (!online) return wording.rig.blockOffline;
  if (!i) return wording.rig.blockReading;
  if (!i.update) return i.updates ? wording.updates.oldNode : wording.updates.localBuild;
  if (i.update.off) return /local build/.test(i.update.off) ? wording.updates.localBuild : wording.updates.off;
  if (i.update.error) return checkError(i.update.error);
  return i.update.checked_ms ? wording.updates.current : wording.updates.checking;
}

/** Pure. Whether this server still has to be told Deck's channel. */
export const needsChannel = (i: RigInfo | undefined, channel: Channel) => !!i?.update && !i.update.off && !i.update.installing && i.update.channel !== channel;

/** Pure. What a release does to the bots of a server, before (`offered`) or after it came; null when nothing is lost. */
export function botsNote(b: BotsLeft | null | undefined): string | null {
  if (b?.error) return wording.updates.botsClosed(b.error);
  return b?.stopped.length ? wording.updates.botsStop(b.stopped.join(", ")) : null;
}
/** Pure. The same for what a server is offered now. */
export const offerNote = (i: RigInfo | undefined): string | null =>
  (nodeOffer(i) ? botsNote({ stopped: i?.update?.available?.stopped ?? [] }) : null);

/** Pure. A postponed update, line by line: why, what is open (`name`: of the pane's chat), what to do. */
export function postponedLines(by: Postponed, name: (pane: string) => string): string[] {
  const w = wording.updates.postponed;
  const open = (say: (names: string) => string, panes: string[]) => (panes.length ? [say(panes.map(name).join(", "))] : []);
  const steps = { stops: [w.letEnd, w.quiet, w.byHand], older: [w.letEnd, w.again], unknown: [w.again, ...(by.away.length ? [w.closeAway] : [])] }[by.why];
  return [w[by.why], ...open(w.turns, by.turns), ...open(w.holds, by.holds), ...open(w.away, by.away), ...(by.error ? [by.error] : []), ...steps.map((s, i) => `${i + 1}. ${s}`)];
}
