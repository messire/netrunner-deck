/**
 * What becomes of the messages the user sends to headless chats: the one owner
 * of every pane's queue (`src/pending.ts`) and of all changes in it. A chat
 * says what to send and shows what stands there.
 *
 * Every action names its pane and session as they were when the user acted: it
 * goes on, and ends, in that chat, whatever is on screen by then. The end of an
 * attempt counts for that attempt only: it is known by the message's uuid, and
 * one with the same uuid begins only when the last one has ended. What nobody
 * confirmed may have arrived, so nothing is ever sent again but at the user's word.
 */
import { agentStatus, type AgentLive, type Echo } from "./agent";
import { createConfirming, type Fate } from "./confirm";
import { wording } from "./lexicon/copy";
import { NotConfirmed } from "./node";
import { createPendings, newUuid, requestOf, seenAt, sending, settle, taken, type Holder, type Pending, type SentFile } from "./pending";
import { reasonOf } from "./reports";
import type { ChatItem } from "./transcript";

export interface DeliveryIo {
  /** Rejects with `NotConfirmed` when it may have been done all the same. */
  command: (pane: string, method: "interrupt" | "send" | "rewind", params?: Record<string, unknown>) => Promise<unknown>;
  /** The chat's live state, on screen or not. */
  agent: (pane: string) => AgentLive | undefined;
  /** The process (epoch) of the pane's server. */
  server: (pane: string) => string | undefined;
  fate: (pane: string, uuid: string) => Promise<Fate | null>;
}

/** The chat the user acts in. */
export interface Place { pane: string; session: string }
/** `items`: the chat as it stands: none of its messages is this one. */
export type Outgoing = Pick<Pending, "text" | "images" | "edit" | "reply"> & { attached: SentFile[]; items: ChatItem[] };

/** So long an edit waits for the interrupted turn to end. */
export const IDLE_MS = 10_000;
/** So often a chat at rest is looked at for messages nobody says anything of. */
export const LOOK_MS = 5_000;

/** It waits for the user's word: only then it is sent again, taken back or dropped. */
const ended = (m: Pending) => m.state === "failed" || m.state === "unsure";

/** Pure. Whether the message can go again; `moved`: it answers or replaces something of another session. */
export function retryOf(m: Pending | undefined, session: string): "sent" | "moved" | "gone" {
  if (!m || !ended(m)) return "gone";
  return m.session && m.session !== session ? "moved" : "sent";
}

/**
 * Pure. The first message an edit is taking the place of: it and all after it
 * are not shown. `was`: the one before; it stays when its edit has left the
 * queue, until the chat has the new branch. An edit that failed gives it back.
 */
export function cutOf(list: Pending[], items: ChatItem[], was: string | null): string | null {
  const keys = new Set(list.flatMap((m) => (m.edit && !ended(m) ? [m.edit.key] : [])));
  if (was && !list.some((m) => m.edit?.key === was)) keys.add(was);
  return keys.size ? items.find((it) => keys.has(it.key))?.key ?? null : null;
}

export function createDelivery(io: DeliveryIo) {
  const book = createPendings();
  /** Who has what is given to the chat now. */
  const holder = (pane: string): Holder => ({ server: io.server(pane) || undefined, host: io.agent(pane)?.epoch || undefined });
  const idle = (pane: string) => { const a = io.agent(pane); return !!a && agentStatus(a) === "idle"; };
  /** The conversation goes back for an edit: the turn is over, and it is still the same one. */
  const readyToEdit = async (pane: string, session?: string) => {
    const known = !!io.agent(pane)?.sessionId;
    if (!idle(pane)) await io.command(pane, "interrupt");
    for (const until = Date.now() + IDLE_MS; !idle(pane) && Date.now() < until;) await new Promise((r) => setTimeout(r, 150));
    if (!idle(pane)) throw new Error(wording.comms.editStuck);
    // (Going back to the start fits any conversation. An older server may not say which one it is.)
    const now = io.agent(pane)?.sessionId;
    if (now ? now !== session : known) throw new Error(wording.comms.replyMoved);
  };
  /** One attempt; `m` is in the queue already. */
  const deliver = async (pane: string, m: Pending) => {
    const end = (f: (x: Pending) => Pending) => book.change(pane, (l) => (l.some((x) => x.id === m.id && x.uuid === m.uuid) ? l.map((x) => (x.id === m.id ? f(x) : x)) : l));
    const { method, params } = requestOf(m);
    let given = false;
    try {
      if (m.edit) await readyToEdit(pane, m.session);
      given = true;
      const before = holder(pane);
      await io.command(pane, method, params);
      const after = holder(pane);
      const to = { server: before.server ?? after.server, host: before.host ?? after.host };
      end((x) => (x.state === "sending" ? { ...x, state: "queued", given: to } : x));
    } catch (e) {
      // (What the chat already said of it stands, but not against a refusal: the echo may have been of another client's same words.)
      if (given && e instanceof NotConfirmed) end((x) => (x.state === "sending" ? { ...x, state: "unsure" } : x));
      else end((x) => ({ ...x, state: "failed", error: reasonOf(e) }));
    }
  };
  return {
    of: book.of,
    /** Shown at once; resolves when the attempt has ended, however. */
    send(at: Place, { items, ...m }: Outgoing): Promise<void> {
      const now = Date.now();
      const next = sending({ ...m, id: newUuid(), files: m.attached.map((a) => a.name), at: now, seen: seenAt(items, now), state: "sending", ...(m.edit || m.reply ? { session: at.session } : {}) });
      book.change(at.pane, (l) => [...l, next]);
      return deliver(at.pane, next);
    },
    /** At the user's word, as it stands in the queue now. */
    retry(at: Place, id: string): "sent" | "moved" | "gone" {
      const m = book.of(at.pane).find((x) => x.id === id), can = retryOf(m, at.session);
      if (!m || can !== "sent") return can;
      const next = sending(m);
      book.change(at.pane, (l) => l.map((x) => (x === m ? next : x)));
      void deliver(at.pane, next);
      return can;
    },
    /** Out of the queue, to be written anew or dropped; not while it may still go in. */
    takeBack(pane: string, id: string): Pending | undefined {
      const m = book.of(pane).find((x) => x.id === id && ended(x));
      if (m) book.change(pane, (l) => l.filter((x) => x !== m));
      return m;
    },
    /** The agent said these messages again. */
    heard(pane: string, echoes: Echo[]) {
      const { host } = holder(pane);
      // (It gave back a uuid of ours: it knows messages by them.)
      if (host && echoes.some((e) => e.uuid && book.of(pane).some((m) => m.uuid === e.uuid))) book.named(pane, host);
      if (echoes.length) book.change(pane, (l) => echoes.reduce((all, e) => taken(all, e, book.names(pane)), l));
    },
    /** The transcript as it was read; `has`: it has the message of this uuid, shown or not. */
    read(pane: string, items: ChatItem[], has: (uuid: string) => boolean) {
      book.change(pane, (l) => settle(l, items, has, book.names(pane)));
    },
    /** Messages were handed over, and are not in the chat yet. */
    waits: (pane: string): boolean => book.of(pane).some((m) => m.state === "queued" || m.state === "taken"),
    /** The chat is at rest: from now on its node is asked what became of those that wait (`src/confirm.ts`), while `ready`. Returns what ends it. */
    confirm(pane: string, ready: () => boolean): () => void {
      const asking = createConfirming({ list: book.of, change: book.change, holder, ask: io.fate, names: book.named });
      asking.rests(pane);
      const looks = setInterval(() => { if (ready()) void asking.look(LOOK_MS); }, LOOK_MS);
      return () => { clearInterval(looks); asking.rests(""); };
    },
  };
}
