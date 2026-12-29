/**
 * How a read of a transcript joins what the chat shows of it
 * (docs/adr/0017-node-sync.md, history by pages). Pure.
 */
import type { TranscriptChunk } from "./api";

/** The bytes of the transcript on screen: `end` is 0 before the first read. */
export interface Span { start: number; end: number }

/**
 * `append`: the lines follow what is shown. `replace`: they stand alone, as
 * the first page, another file under the same id, or lines after a gap,
 * which are the newest; what is between comes by scrolling back. `none`:
 * nothing new.
 */
export type Join = "append" | "replace" | "none";

export function joinOf(shown: Span, chunk: Pick<TranscriptChunk, "start" | "end" | "reset">): Join {
  if (!shown.end || chunk.reset || chunk.start > shown.end) return "replace";
  return chunk.end > shown.end ? "append" : "none";
}

/** Whether to read on from where this chunk ended: Deck's own copy is shown first, and then what is new. */
export const readsOn = (shown: Span, chunk: Pick<TranscriptChunk, "end" | "more" | "reset" | "stale">): boolean =>
  !!chunk.stale || (!!shown.end && !!chunk.more && !chunk.reset && chunk.end > shown.end);

/** How a read ended; `left`: another chat came on screen meanwhile. */
export type ReadEnd = "ok" | "failed" | "left";

/**
 * When the chat on screen is read: one read at a time, and what asks for one
 * while it runs is answered by one that begins after it. A read that failed
 * is owed: it is made again when the link is back (`link`), and with growing
 * pauses while the link is up, as nothing else may ask for it any more. What
 * is owed belongs to its chat: another one that comes on screen reads for itself.
 */
export function createReads(io: {
  /** The chat that can be read now, "" when none. */
  on: () => string;
  read: (id: string) => Promise<ReadEnd>;
  later?: (work: () => void, ms: number) => unknown;
}, up = true) {
  const later = io.later ?? setTimeout;
  let running: Promise<void> | null = null, last = "", owes = "", over = false;
  /** Asked for while a read ran; the link came back while it ran. */
  let again = false, came = false;
  /** An answer that was named while a read ran, which may have been too early for it. */
  let named: (() => boolean) | null = null;
  let tries = 0, turn = 0;

  function pull(): Promise<void> {
    if (running) { again = true; return running; }
    const id = io.on();
    if (!id || over) return Promise.resolve();
    if (id !== last) { last = id; tries = 0; }
    again = false; came = false; named = null; turn++;
    running = io.read(id).catch((): ReadEnd => "failed").then((end) => {
      running = null;
      if (over) return;
      owes = end === "failed" ? id : "";
      if (end === "ok") tries = 0;
      if (again || end === "left" || io.on() !== id || (end === "failed" ? came : named && !named())) { void pull(); return; }
      if (end === "failed" && up) retry(id);
    });
    return running;
  }
  function retry(id: string) {
    const mine = turn;
    later(() => { if (mine === turn && up && !over && io.on() === id) void pull(); }, Math.min(1000 * 2 ** tries++, 30_000));
  }
  return {
    pull,
    up: () => up,
    /** Nothing is being read or owed. */
    done: () => !running && !owes,
    /** The server answers now, or does not. */
    link(now: boolean) {
      const back = now && !up;
      up = now;
      if (!back) return;
      tries = 0;
      // (The read that is out may still fail: it was asked for before.)
      if (running) came = true; else if (owes && owes === io.on()) void pull();
    },
    /** The node's record names a newer last answer; `has`: the chat shows it. One it does not have is always read for. */
    names(has: () => boolean) {
      if (running) named = has; else if (io.on() && !has()) void pull();
    },
    stop() { over = true; },
  };
}

/** The last answer that the node's record names, once this chat's transcript was read: what `createReads().names` is told. */
export const newestOf = (record: { session: string | null; last_reply?: { id: string } | null } | undefined, session: string, loaded: boolean): string =>
  (loaded && session && record?.session === session ? record.last_reply?.id ?? "" : "");

/**
 * What stands in a chat without messages: that it is `new` only when that is
 * known. `read`: its history was read; `known`: something was heard of the
 * chat at all, so that having no session means it has not begun.
 */
export function blankOf(c: { session: string; read: boolean; known: boolean; held: "offline" | "stale" | "away" | null }): "new" | "loading" | "offline" | "linking" | null {
  if (c.session && c.read) return "new";
  if (c.held === "offline") return "offline";
  if (c.held === "stale") return "linking";
  if (c.session) return "loading";
  return c.known ? "new" : null;
}

/** A read that ended because another chat came on screen: not an error. */
export const isCancelled = (e: unknown): boolean => /^(Error: )?cancelled$/.test(String(e).trim());
