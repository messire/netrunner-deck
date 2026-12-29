/**
 * What becomes of a message that was handed over and of which the chat says
 * nothing. While the agent is at rest its node is asked, by the message's uuid:
 * it knows what the host and `claude` said of it, and whether the conversation
 * has it. Only when the node does not know either is the message `unsure`,
 * after a while that begins anew with another host or server.
 */
import { agentStatus, type AgentLive } from "./agent";
import type { Holder, Pending } from "./pending";

/**
 * `given`: the host has it, nothing was heard since; `begun`: `claude` is at
 * it; `taken`: it said it again; `passed`: it is done with it, and it is not in
 * the conversation (a hook blocked it, or it was interrupted there); `dropped`:
 * no `claude` will get it. `written`: the conversation has it.
 */
export interface Fate { state: "given" | "begun" | "taken" | "passed" | "dropped" | "unknown"; written: boolean }

/** The first question. */
export const ASK_MS = 10_000;
/** So long nobody knows of a message whose host or server was replaced: it may be gone with them ... */
export const REPLACED_MS = 30_000;
/** ... or of one whose host is still there. */
export const SILENT_MS = 120_000;

/** The agent is at rest and all of its transcript that the chat needs is read: a message still waiting is not just on its way. */
export const restsOf = (c: { agent: AgentLive | null | undefined; answers: boolean; loaded: boolean; failed: boolean }): boolean =>
  !!c.agent && ((agentStatus(c.agent) === "idle" && !c.agent.onto) || !c.agent.connected) && c.answers && c.loaded && !c.failed;

/**
 * Pure. The list with what the node said of `m`; `null`: it is of an older
 * build and cannot say. `over`: it was waited for long enough.
 */
export function judged(list: Pending[], m: Pick<Pending, "id" | "uuid">, fate: Fate | null, over: boolean): Pending[] {
  const at = list.findIndex((x) => x.id === m.id && x.uuid === m.uuid && (x.state === "queued" || x.state === "taken"));
  if (at < 0) return list;
  const to = (o: Partial<Pending>) => list.map((x, i) => (i === at ? { ...x, ...o } : x));
  const was = list[at].state;
  if (fate?.written) return list.filter((_, i) => i !== at);
  // (Of those that waited together the others were said again, before a hook blocked them all.)
  if (was === "taken" && fate?.state !== "passed") return list;
  switch (fate?.state) {
    case "taken": return to({ state: "taken" });
    case "begun": return list;
    case "dropped": return to({ state: "failed" });
    case "passed": return to({ state: "unsure", silent: true, spent: true });
    // An older one may have given it another uuid; one that does not know it may have had it before it
    // was started again, and it went in with others: only the chat shows whether it arrived.
    default: return over ? to({ state: "unsure", silent: true, ...(fate?.state === "given" ? {} : { hint: true as const }) }) : list;
  }
}

export function createConfirming(io: {
  list: (pane: string) => Pending[];
  change: (pane: string, f: (l: Pending[]) => Pending[]) => void;
  holder: (pane: string) => Holder;
  ask: (pane: string, uuid: string) => Promise<Fate | null>;
  /** This host knows messages by their uuid. */
  names?: (pane: string, host: string) => void;
}) {
  interface Wait { ms: number; next: number; of: Holder; asking: boolean }
  const other = (a?: string, b?: string) => !!a && !!b && a !== b;
  let waits = new Map<string, Wait>(), pane = "";
  return {
    /** The chat of `on` is at rest from now on; "": it is not. */
    rests(on: string) { pane = on; waits = new Map(); },
    /** `ms` more have passed. */
    async look(ms: number): Promise<void> {
      const on = pane, mine = waits;
      if (!on) return;
      const now = io.holder(on), list = io.list(on);
      for (const id of [...mine.keys()]) if (!list.some((m) => m.id === id)) mine.delete(id);
      await Promise.all(list.map(async (m) => {
        if (m.state !== "queued" && !(m.state === "taken" && m.uuid)) { mine.delete(m.id); return; }
        let w = mine.get(m.id);
        if (!w || other(w.of.server, now.server) || other(w.of.host, now.host)) mine.set(m.id, w = { ms: 0, next: ASK_MS, of: now, asking: false });
        w.of = { server: now.server ?? w.of.server, host: now.host ?? w.of.host };
        w.ms += ms;
        if (w.asking || w.ms < w.next) return;
        const limit = other(m.given?.server, now.server) || other(m.given?.host, now.host) ? REPLACED_MS : SILENT_MS;
        const over = w.ms >= limit;
        w.asking = true;
        // (Not asked for a message without one: it was sent by a Deck of before.)
        const fate = m.uuid ? await io.ask(on, m.uuid).catch(() => undefined) : null;
        w.asking = false;
        // The link broke: that says nothing of the message. Asked again with the next look.
        if (fate === undefined) return;
        w.next = over ? w.ms * 2 : Math.min(w.ms * 2, limit);
        if (fate && now.host) io.names?.(on, now.host);
        // Meanwhile the agent works again, or has another host: it is counted anew.
        io.change(on, (l) => judged(l, m, fate, over && waits === mine && mine.get(m.id) === w));
      }));
    },
  };
}
