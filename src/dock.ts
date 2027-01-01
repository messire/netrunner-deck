import { createSignal } from "solid-js";

/**
 * The right side of the window (#74): one strip with two tabs, QUICKHACKS and
 * CONSTRUCTS, and at most one panel open beside it. Which panel is open and
 * which are pinned belongs to this Deck (`deck.dock`), apart from the slots
 * themselves (quickhacks.json). The DAEMONS panel of a chat gives way to an
 * open CONSTRUCTS unless it is pinned.
 */
/** `tasks` (#142) is there only while some node has them. */
export type DockTab = "quickhacks" | "constructs" | "tasks";
export const DOCK_TABS: readonly DockTab[] = ["quickhacks", "constructs", "tasks"];
export interface Dock { open: DockTab | null; pinned: Record<DockTab, boolean> }

export const DOCK_KEY = "deck.dock";
/** The strip that is always there (px). */
export const STRIP = 30;
/** The least a chat may keep beside the panels; with less the panel lies over it. */
export const CHAT_MIN = 420;

/** Pure. What was saved; a Deck that has saved nothing yet opens QUICKHACKS as it stood before the strip (`collapsed` of quickhacks.json). */
export function dockOf(saved: string | null, collapsed: boolean): Dock {
  try {
    const x = JSON.parse(saved ?? "null") as Partial<Dock> | null;
    if (x && typeof x === "object") {
      return {
        open: DOCK_TABS.includes(x.open as DockTab) ? x.open as DockTab : null,
        pinned: { quickhacks: x.pinned?.quickhacks === true, constructs: x.pinned?.constructs === true, tasks: x.pinned?.tasks === true },
      };
    }
  } catch { /* not ours: as if nothing was saved */ }
  return { open: collapsed ? null : "quickhacks", pinned: { quickhacks: true, constructs: false, tasks: false } };
}

/** Pure. A panel whose tab is not there now is closed; what was saved stays, it opens again with its tab. */
export const shownDock = (d: Dock, tabs: readonly DockTab[]): Dock => (d.open && !tabs.includes(d.open) ? { ...d, open: null } : d);
/** Pure. A click on a tab: opens its panel in place of the other, or closes it. */
export const toggleTab = (d: Dock, tab: DockTab): Dock => ({ ...d, open: d.open === tab ? null : tab });
export const togglePin = (d: Dock, tab: DockTab): Dock => ({ ...d, pinned: { ...d.pinned, [tab]: !d.pinned[tab] } });
/** Pure. A press outside the panel closes it, unless it is pinned; one that lies over the chat always gives way. */
export const pressedOutside = (d: Dock, over: boolean): Dock => (d.open && (over || !d.pinned[d.open]) ? { ...d, open: null } : d);
/** Pure. The panel has no room beside the chat: it lies over it. */
export const liesOver = (window: number, side: number, panel: number, daemons: number) => window - side - STRIP - panel - daemons < CHAT_MIN;

// ---- DAEMONS beside a chat ----------------------------------------------------

export interface Daemons {
  /** The user's choice for a run, by pane; a run without one follows `usual`. */
  shown: Record<string, boolean>;
  usual: boolean;
  pinned: boolean;
  /** Runs where the user showed or hid the panel while CONSTRUCTS is open: their choice holds. */
  touched: string[];
}
export const DAEMONS_KEY = "deck.chat.daemons";
/** What earlier Decks kept: one choice for every chat. */
const OLD_KEY = "deck.chat.agentsPanel";
const KEEP_RUNS = 100;

export function daemonsOf(saved: string | null, old: string | null): Daemons {
  const usual = old !== "0";
  try {
    const x = JSON.parse(saved ?? "null") as Partial<Daemons> | null;
    if (x && typeof x === "object") {
      const shown = Object.fromEntries(Object.entries(x.shown ?? {}).filter(([, v]) => typeof v === "boolean"));
      return { shown, usual, pinned: x.pinned === true, touched: [] };
    }
  } catch { /* as if nothing was saved */ }
  return { shown: {}, usual, pinned: false, touched: [] };
}

const wanted = (d: Daemons, pane: string) => d.shown[pane] ?? d.usual;
/** Pure. Is DAEMONS on screen in this run? Gives way to CONSTRUCTS, never the other way: a closed one stays closed. */
export const daemonsShown = (d: Daemons, pane: string, constructs: boolean) =>
  wanted(d, pane) && (!constructs || d.pinned || d.touched.includes(pane));
/** Pure. The user shows or hides it in one run. */
export function setDaemons(d: Daemons, pane: string, on: boolean, constructs: boolean): Daemons {
  const { [pane]: _, ...rest } = d.shown;
  const shown = Object.fromEntries([...Object.entries(rest), [pane, on] as const].slice(-KEEP_RUNS));
  return { ...d, shown, touched: constructs ? [...new Set([...d.touched, pane])] : d.touched };
}
/** Pure. CONSTRUCTS closed: each run is back to what it was, or to what the user made of it meanwhile. */
export const constructsClosed = (d: Daemons): Daemons => (d.touched.length ? { ...d, touched: [] } : d);

// ---- the one of this window ------------------------------------------------------

const read = (key: string) => { try { return localStorage.getItem(key); } catch { return null; } };
const write = (key: string, v: unknown) => { try { localStorage.setItem(key, JSON.stringify(v)); } catch { /* storage unavailable */ } };

const [dockRaw, setDockRaw] = createSignal<Dock>(dockOf(read(DOCK_KEY), true));
const [daemonsRaw, setDaemonsRaw] = createSignal<Daemons>(daemonsOf(read(DAEMONS_KEY), read(OLD_KEY)));
/** Px the DAEMONS panel of the shown chat takes now (0: not on screen). */
export const [daemonsWidth, setDaemonsWidth] = createSignal(0);
const [withTasks, setWithTasks] = createSignal(false);
/** Some node has tasks, or none has. */
export const showTasksTab = setWithTasks;
export const dockTabs = (): readonly DockTab[] => (withTasks() ? DOCK_TABS : DOCK_TABS.filter((t) => t !== "tasks"));
export const dock = () => shownDock(dockRaw(), dockTabs());
export const daemons = daemonsRaw;

export function setDock(next: Dock) {
  if (next === dockRaw()) return;
  const left = dockRaw().open === "constructs" && next.open !== "constructs";
  setDockRaw(next);
  write(DOCK_KEY, next);
  if (left) setDaemonsRaw(constructsClosed(daemonsRaw()));
}
/** First start with the strip: QUICKHACKS stands as it stood. */
export function adoptDock(collapsed: boolean) { if (read(DOCK_KEY) === null) setDock(dockOf(null, collapsed)); }

const constructsOpen = () => dockRaw().open === "constructs";
export const daemonsOpen = (pane: string) => daemonsShown(daemonsRaw(), pane, constructsOpen());
const keep = (d: Daemons) => { setDaemonsRaw(d); write(DAEMONS_KEY, { shown: d.shown, pinned: d.pinned }); };
export const showDaemons = (pane: string, on: boolean) => keep(setDaemons(daemonsRaw(), pane, on, constructsOpen()));
export const pinDaemons = () => keep({ ...daemonsRaw(), pinned: !daemonsRaw().pinned });
