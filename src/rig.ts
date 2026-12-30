/**
 * RIG CONTROL: a deck-server's own state (`deck.server.info`) and its reboot
 * (`deck.server.restart`). Sessions read the harness when their `claude`
 * starts, so after a sync the server says a reboot is pending until it has
 * started again; Deck only shows that.
 */
import { wording } from "./lexicon/copy";
import type { BotsLeft, NodeUpdate, Postponed } from "./updates";

export interface RigInfo {
  version: string;
  commit?: string | null;
  updates: boolean;
  os?: string;
  started_ms?: number | null;
  can_restart?: boolean;
  restart_pending?: boolean;
  restart_error?: string | null;
  /** Its release channel and what that offers; absent from a deck-server older than this Deck. */
  update?: NodeUpdate;
}

export type RigPhase = { state: "rebooting" } | { state: "restored"; bots?: BotsLeft | null } | { state: "failed"; error: string } | { state: "postponed"; by: Postponed };

/** The update was not begun: the server would lose something by it, or nobody can tell (`update_guard.rs`). Nothing changed there. */
export class UpdatePostponed extends Error {
  constructor(readonly by: Postponed) { super("postponed"); }
}

/** Pure. The harness on that machine is newer than what its sessions run. */
export const needsReboot = (i: RigInfo | undefined) => !!i?.can_restart && !!i.restart_pending;

/** Pure. Why a server cannot be rebooted from here; null when it can. */
export function rebootBlock(kind: string, online: boolean, info: RigInfo | undefined): string | null {
  if (kind !== "deck-server") return wording.rig.blockHerdr;
  if (!online) return wording.rig.blockOffline;
  if (!info) return wording.rig.blockReading;
  return info.can_restart ? null : wording.rig.blockOld;
}

/** Pure. What a reboot does to running sessions. A Windows server cannot hand live sessions over. */
export const rebootNote = (os: string | undefined) => (os === "windows"
  ? wording.rig.noteWindows
  : wording.rig.note);

/**
 * Asks the server to reboot (or to install its update, which ends with a
 * reboot) and waits until another start answers. A gap in the link meanwhile
 * is the reboot itself; the server's own error ends it. `bots`: what the
 * server that went said of them.
 */
export async function rebootRig(call: (method: string) => Promise<RigInfo>, wait: (ms: number) => Promise<void>, tries = 80, method = "deck.server.restart"): Promise<RigInfo & { bots?: BotsLeft | null }> {
  const first: RigInfo & { postponed?: Postponed } = await call(method);
  if (first.postponed) throw new UpdatePostponed(first.postponed);
  const before = first.started_ms;
  let bots: BotsLeft | null = null;
  for (let i = 0; i < tries; i++) {
    await wait(1500);
    const now = await call("deck.server.info").catch(() => null);
    if (!now) continue;
    if (now.started_ms && now.started_ms !== before) return { ...now, bots };
    bots = now.update?.bots ?? bots;
    const error = method === "deck.server.restart" ? now.restart_error : now.update?.error;
    if (error) throw new Error(error);
  }
  throw new Error(wording.rig.noAnswer);
}

/**
 * The same for its update. Ten minutes: the download may take five, on the way
 * back running rounds of bots get a minute twice, and the handover a minute.
 */
export const installOnRig = (call: (method: string) => Promise<RigInfo>, wait: (ms: number) => Promise<void>) =>
  rebootRig(call, wait, 400, "deck.server.update.install");
