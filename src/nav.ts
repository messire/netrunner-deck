import type { Pane, Tree } from "./api";
import { serverOf } from "./servers";
import { labelOf, sessionOf, type TreeIndex } from "./tree";

/**
 * Moving between sessions: which one is on screen, the way back to the one
 * before it, and the bookmarked ones. Pure, covered by `nav.test.ts`.
 */

/** How many sessions BACK remembers. */
const TRAIL_MAX = 30;

/** The trail (oldest first, each session once) after the view went `from` → `to`. */
export function visit(trail: readonly string[], from: string | null, to: string | null): string[] {
  const rest = trail.filter((id) => id !== from && id !== to);
  return from && from !== to ? [...rest, from].slice(-TRAIL_MAX) : rest;
}

/** Where BACK goes: the last session seen before this one that is still open. */
export function backTo(trail: readonly string[], open: readonly { pane_id: string }[], current: string | null): string | null {
  for (let i = trail.length - 1; i >= 0; i--) if (trail[i] !== current && open.some((p) => p.pane_id === trail[i])) return trail[i];
  return null;
}

/**
 * The session on screen. The one the user picked, while it is open; without
 * it the view stays where it is, or goes to the one seen before. The focus of
 * the server, which moves by itself, decides only when nothing was seen yet.
 */
export function shownPane(t: Tree | undefined, picked: string | null, shown: string | null, trail: readonly string[]): string | null {
  if (!t) return null;
  const open = (id: string | null) => !!id && t.panes.some((p) => p.pane_id === id);
  if (open(picked)) return picked;
  if (open(shown)) return shown;
  const before = backTo(trail, t.panes, null);
  if (before) return before;
  const ws = t.workspaces.find((w) => w.focused) ?? t.workspaces[0];
  return (t.panes.find((p) => p.workspace_id === ws?.workspace_id && p.focused) ?? t.panes[0])?.pane_id ?? null;
}

/** The scroll offset that brings a tab into a strip `view` wide: its nearest edge, its start when it is wider. The offset as it is when nothing is hidden (rounding aside). */
export function revealAt(left: number, width: number, at: number, view: number): number {
  const to = left < at || width > view ? left : Math.max(at, left + width - view);
  return Math.abs(to - at) <= 1 ? at : to;
}

/** A session's name as the sidebar shows it. */
export function paneName(ix: TreeIndex, id: string): string {
  const pane = ix.panes.get(id);
  return pane ? labelOf(ix, pane) : "";
}

/** A bookmarked session. Its Claude session finds it again when it was closed and restored in another pane. */
export interface Bookmark {
  pane: string;
  session: string | null;
  /** Its name when it was last there. */
  name?: string;
  /** Since when it is known to be closed (ms). */
  closed?: number;
}

/** So long the bookmark of a closed session is kept: restored by then, it is back. */
export const CLOSED_KEEP_MS = 30 * 86_400_000;

const KEY = "deck.bookmarks";

/** The open pane of a bookmark. */
function paneOf(b: Bookmark, ix: TreeIndex): Pane | undefined {
  const own = ix.panes.get(b.pane);
  if (!b.session || (own && sessionOf(own) === b.session)) return own;
  return ix.sessions.get(b.session) ?? own;
}

/**
 * Bookmarks follow their sessions to where these are now. One that is not open
 * is kept for CLOSED_KEEP_MS from when that was first seen; `sure` says whether
 * a server's tree is what is there now (one that is offline closes nothing and drops nothing).
 * The same list when nothing changed.
 */
export function follow(list: Bookmark[], ix: TreeIndex, sure: (server: string) => boolean = () => false, at = Date.now()): Bookmark[] {
  let moved = false;
  const seen = new Set<string>();
  const next = list.flatMap((b) => {
    const p = paneOf(b, ix);
    const closed = p ? undefined : b.closed ?? (sure(serverOf(b.pane)) ? at : undefined);
    const now: Bookmark = p ? { pane: p.pane_id, session: sessionOf(p) ?? b.session, name: labelOf(ix, p) } : { ...b, closed };
    if (seen.has(now.pane) || (closed !== undefined && at - closed > CLOSED_KEEP_MS && sure(serverOf(b.pane)))) { moved = true; return []; }
    seen.add(now.pane);
    if (now.pane === b.pane && now.session === b.session && now.name === b.name && now.closed === b.closed) return [b];
    moved = true;
    return [now];
  });
  return moved ? next : list;
}

export const isMarked = (list: readonly Bookmark[], pane: string | null): boolean => list.some((b) => b.pane === pane);

export function toggleMark(list: Bookmark[], pane: string, ix: TreeIndex): Bookmark[] {
  if (isMarked(list, pane)) return list.filter((b) => b.pane !== pane);
  const p = ix.panes.get(pane);
  return [...list, p ? { pane, session: sessionOf(p), name: labelOf(ix, p) } : { pane, session: null }];
}

export function loadMarks(storage: Pick<Storage, "getItem"> | undefined): Bookmark[] {
  try {
    const v = JSON.parse(storage?.getItem(KEY) ?? "[]");
    return Array.isArray(v) ? v.filter((b) => typeof b?.pane === "string").map((b) => ({
      pane: b.pane, session: typeof b.session === "string" ? b.session : null,
      ...(typeof b.name === "string" ? { name: b.name } : {}), ...(Number.isFinite(b.closed) ? { closed: b.closed } : {}),
    })) : [];
  } catch { return []; }
}
export function saveMarks(storage: Pick<Storage, "setItem"> | undefined, list: Bookmark[]): void {
  try { storage?.setItem(KEY, JSON.stringify(list)); } catch { /* storage unavailable */ }
}
