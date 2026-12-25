import type { Pane, Tree } from "./api";
import { sessionLabel } from "./tree";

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

/** A session's name as the sidebar shows it: its tab's when it is the tab's only pane. */
export function paneName(t: Tree | undefined, id: string | null): string {
  const pane = t?.panes.find((p) => p.pane_id === id);
  if (!t || !pane) return "";
  const tab = t.tabs.find((x) => x.tab_id === pane.tab_id);
  if (tab && t.panes.filter((p) => p.tab_id === pane.tab_id).length === 1) return tab.label;
  return sessionLabel(pane, t.agents.find((a) => a.pane_id === id) ?? null);
}

/** A bookmarked session. Its Claude session finds it again when it was closed and restored in another pane. */
export interface Bookmark { pane: string; session: string | null }

const KEY = "deck.bookmarks";
const sessionOf = (p: Pane): string | null => (p.agent_session?.kind === "id" && p.agent_session.value ? p.agent_session.value : null);

/** The open pane of a bookmark. */
export function paneOf(b: Bookmark, panes: readonly Pane[]): Pane | undefined {
  const own = panes.find((p) => p.pane_id === b.pane);
  if (!b.session || (own && sessionOf(own) === b.session)) return own;
  return panes.find((p) => sessionOf(p) === b.session) ?? own;
}

/** Bookmarks follow their sessions to where these are now; one that is not open is kept as it is. The same list when nothing moved. */
export function follow(list: Bookmark[], panes: readonly Pane[]): Bookmark[] {
  let moved = false;
  const seen = new Set<string>();
  const next = list.flatMap((b) => {
    const p = paneOf(b, panes);
    const now = p ? { pane: p.pane_id, session: sessionOf(p) ?? b.session } : b;
    if (seen.has(now.pane)) { moved = true; return []; }
    seen.add(now.pane);
    if (now.pane === b.pane && now.session === b.session) return [b];
    moved = true;
    return [now];
  });
  return moved ? next : list;
}

export const isMarked = (list: readonly Bookmark[], pane: string | null): boolean => list.some((b) => b.pane === pane);

export function toggleMark(list: Bookmark[], pane: string, panes: readonly Pane[]): Bookmark[] {
  if (isMarked(list, pane)) return list.filter((b) => b.pane !== pane);
  const p = panes.find((x) => x.pane_id === pane);
  return [...list, { pane, session: p ? sessionOf(p) : null }];
}

export function loadMarks(storage: Pick<Storage, "getItem"> | undefined): Bookmark[] {
  try {
    const v = JSON.parse(storage?.getItem(KEY) ?? "[]");
    return Array.isArray(v) ? v.filter((b) => typeof b?.pane === "string").map((b) => ({ pane: b.pane, session: typeof b.session === "string" ? b.session : null })) : [];
  } catch { return []; }
}
export function saveMarks(storage: Pick<Storage, "setItem"> | undefined, list: Bookmark[]): void {
  try { storage?.setItem(KEY, JSON.stringify(list)); } catch { /* storage unavailable */ }
}
