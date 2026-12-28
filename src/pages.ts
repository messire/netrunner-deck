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

/**
 * What was not read because the server did not answer is read once it does:
 * `link` says that it answers now, or does not; `begin` and `end` go around a
 * read. `link` and `end` are true when it is time to read again. What is owed
 * belongs to its chat: another one that comes on screen reads for itself.
 */
export function createCatchUp(up = true) {
  let owes: string | null = null, reading: string | null = null, came = false;
  return {
    up: () => up,
    begin(id: string) { reading = id; came = false; },
    end(ok: boolean): boolean { owes = ok ? null : reading; reading = null; return !ok && came; },
    link(now: boolean, id: string): boolean {
      const back = now && !up;
      up = now;
      if (!back) return false;
      // (The read that is out may still fail: it was asked for before.)
      if (reading !== null) { came = true; return false; }
      return owes !== null && owes === id;
    },
  };
}

/** A read that ended because another chat came on screen: not an error. */
export const isCancelled = (e: unknown): boolean => /^(Error: )?cancelled$/.test(String(e).trim());
