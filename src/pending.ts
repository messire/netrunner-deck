/**
 * Messages the user sent that the transcript does not show yet. Deck shows
 * each at once, dimmed, with where it is: on its way to the server, waiting
 * in the session's queue while the agent works, taken by the agent, or not
 * delivered. It goes away when the transcript has it (then the real message
 * stands in its place). Pure: ChatView keeps the list per pane.
 */
import type { ChatItem } from "./transcript";

export type PendingState = "sending" | "queued" | "taken" | "failed";

export interface Pending {
  id: string;
  /** The text as the user wrote it (without the attachment list). */
  text: string;
  images: string[];
  files: string[];
  /** When it was sent (ms). */
  at: number;
  state: PendingState;
  error?: string;
}

const norm = (s: string) => s.replace(/\s+/g, " ").trim();

/** A transcript turn of the user that is this message (sent no earlier than a little before it). */
export function shows(it: ChatItem, m: Pending): boolean {
  if (it.kind !== "user") return false;
  if (it.ts && it.ts < m.at - 5_000) return false;
  const a = norm(it.text), b = norm(m.text);
  if (!b) return it.images.length === m.images.length && it.files.length === m.files.length;
  return a === b || a.includes(b);
}

/**
 * The list without what the transcript now shows. A message counts as shown
 * once a user turn after the last one already matched carries its text, so
 * the same text sent twice waits for its own copy.
 */
export function settle(list: Pending[], items: ChatItem[]): Pending[] {
  if (!list.length) return list;
  const used = new Set<number>();
  const out = list.filter((m) => {
    for (let i = items.length - 1; i >= 0; i--) {
      const it = items[i];
      if (it.kind !== "user") continue;
      if (it.ts && it.ts < m.at - 5_000) break;
      if (!used.has(i) && shows(it, m)) { used.add(i); return false; }
    }
    return true;
  });
  return out.length === list.length ? list : out;
}

/** The agent echoed a user message (it took it): mark the oldest waiting copy of that text. */
export function taken(list: Pending[], text: string): Pending[] {
  const t = norm(text);
  const i = list.findIndex((m) => (m.state === "queued" || m.state === "sending") && t.includes(norm(m.text)));
  if (i < 0) return list;
  const out = [...list];
  out[i] = { ...out[i], state: "taken" };
  return out;
}

export function setState(list: Pending[], id: string, state: PendingState, error?: string): Pending[] {
  return list.map((m) => (m.id === id ? { ...m, state, error } : m));
}
