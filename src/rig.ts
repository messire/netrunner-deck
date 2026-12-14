/**
 * RIG CONTROL: a deck-server's own state (`deck.server.info`) and its reboot
 * (`deck.server.restart`). Sessions read the harness when their `claude`
 * starts, so after a sync the server says a reboot is pending until it has
 * started again; Deck only shows that.
 */
import { wording } from "./lexicon/copy";
import type { NodeUpdate } from "./updates";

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

export type RigPhase = { state: "rebooting" } | { state: "restored" } | { state: "failed"; error: string };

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
 * is the reboot itself; the server's own error ends it.
 */
export async function rebootRig(call: (method: string) => Promise<RigInfo>, wait: (ms: number) => Promise<void>, tries = 80, method = "deck.server.restart"): Promise<RigInfo> {
  const { started_ms: before } = await call(method);
  for (let i = 0; i < tries; i++) {
    await wait(1500);
    const now = await call("deck.server.info").catch(() => null);
    if (!now) continue;
    if (now.started_ms && now.started_ms !== before) return now;
    const error = method === "deck.server.restart" ? now.restart_error : now.update?.error;
    if (error) throw new Error(error);
  }
  throw new Error(wording.rig.noAnswer);
}
