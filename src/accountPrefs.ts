import { createSignal } from "solid-js";
import { unknownMethod } from "./ice";
import { wording } from "./lexicon/copy";

/**
 * Names the user gave to Claude accounts in Deck (RENAME in an account's
 * menu). Kept on this computer only, keyed by the account's email, so the
 * same account carries its name on every server it is signed in to.
 */
const KEY = "deck.accountNames";

function load(): Record<string, string> {
  try { return JSON.parse(localStorage.getItem(KEY) ?? "{}") as Record<string, string>; } catch { return {}; }
}

const [names, setNames] = createSignal<Record<string, string>>(load());

/** The name the user gave to the account with this email, if any. */
export function accountName(email: string): string | undefined {
  const n = names()[email.toLowerCase()];
  return n && n.trim() ? n : undefined;
}

/** Gives the account a name; an empty name brings back the default one. */
export function setAccountName(email: string, name: string): void {
  const next = { ...names() };
  const key = email.toLowerCase();
  if (name.trim()) next[key] = name.trim(); else delete next[key];
  setNames(next);
  try { localStorage.setItem(KEY, JSON.stringify(next)); } catch { /* storage unavailable */ }
}

/** The email of the account whose name is being edited in the ACCOUNTS panel. */
export const [renamingAccount, setRenamingAccount] = createSignal<string | null>(null);

/**
 * AUTO-SWITCH (Preferences → ACCOUNTS) lives on each deck-server (ADR 0007):
 * the server switches its machine's account at the limit, with or without
 * Deck. These are its settings (`deck.accounts.autoswitch.*`).
 */
export interface AutoSwitch {
  enabled: boolean;
  /** Emails in the order to switch to; accounts not listed come after, as the server lists them. */
  order: string[];
  /** Emails auto-switch never switches to. */
  excluded: string[];
  /** False: the server was never configured (Deck sends its older local settings once). */
  configured?: boolean;
}

/** Deck's older, local auto-switch settings (before ADR 0007), if any. */
const LEGACY_KEY = "deck.accountAutoSwitch";
const MIGRATED_KEY = "deck.accountAutoSwitchSent";

export function legacyAutoSwitch(): AutoSwitch | null {
  try {
    const raw = localStorage.getItem(LEGACY_KEY);
    if (!raw) return null;
    const v = JSON.parse(raw) as { on?: boolean; order?: unknown; off?: unknown };
    const list = (x: unknown) => (Array.isArray(x) ? x.filter((e): e is string => typeof e === "string") : []);
    return { enabled: v.on ?? true, order: list(v.order), excluded: list(v.off) };
  } catch { return null; }
}

function migrated(): string[] {
  try { const v = JSON.parse(localStorage.getItem(MIGRATED_KEY) ?? "[]"); return Array.isArray(v) ? v : []; } catch { return []; }
}

/**
 * What to send to a server once: Deck's local settings, when the server has
 * none yet and they were not sent to it before. Null: nothing to send.
 */
export function migrationFor(serverKey: string, server: AutoSwitch): AutoSwitch | null {
  if (server.configured !== false || migrated().includes(serverKey)) return null;
  return legacyAutoSwitch();
}

export function markMigrated(serverKey: string): void {
  try { localStorage.setItem(MIGRATED_KEY, JSON.stringify([...new Set([...migrated(), serverKey])])); } catch { /* storage unavailable */ }
}

/**
 * Settings for a deck-server too old to keep its own (no
 * `deck.accounts.autoswitch.*`): kept on this computer, as before ADR 0007,
 * and Deck switches such servers itself until they update. Then they are
 * sent to the server once ([`migrationFor`]) and Deck stops.
 */
export const [localAutoSwitch, setLocalAutoSwitchRaw] = createSignal<AutoSwitch>(legacyAutoSwitch() ?? { enabled: true, order: [], excluded: [] });
export function setLocalAutoSwitch(a: AutoSwitch): void {
  setLocalAutoSwitchRaw(a);
  try { localStorage.setItem(LEGACY_KEY, JSON.stringify({ on: a.enabled, order: a.order, off: a.excluded })); } catch { /* storage unavailable */ }
}

/**
 * A server's settings; null: it is too old to keep any. Any other refusal
 * stays an error: a server that cannot read its settings switches nothing,
 * and Deck must not do it in its place.
 */
export const settingsOf = (asked: Promise<AutoSwitch>): Promise<AutoSwitch | null> =>
  asked.catch((e) => { if (unknownMethod(String(e))) return null; throw e; });

interface AccountLike { number: number; email: string; active: boolean; usage?: { fiveHour?: { pct: number }; sevenDay?: { pct: number } }; lastGoodUsage?: { fiveHour?: { pct: number }; sevenDay?: { pct: number } }; usageStatus?: string }

/** The account has used up its 5-hour or weekly limit. */
export function exhausted(a: AccountLike): boolean {
  const u = a.usage ?? a.lastGoodUsage ?? {};
  return Math.max(u.fiveHour?.pct ?? 0, u.sevenDay?.pct ?? 0) >= 99.5;
}

/** For an older server Deck switches itself: the account to switch to now, or null. */
export function nextAccount(accounts: AccountLike[], s: AutoSwitch): number | null {
  if (!s.enabled) return null;
  const active = accounts.find((a) => a.active);
  if (!active || !exhausted(active)) return null;
  const pick = ordered(accounts, s.order).find((a) => !a.active && !s.excluded.includes(a.email.toLowerCase()) && !exhausted(a) && !/relogin|expired/i.test(a.usageStatus ?? ""));
  return pick ? pick.number : null;
}

/**
 * Who keeps a server's auto-switch settings: the server itself, Deck (an
 * older deck-server), or nobody (Herdr, or accounts not managed there).
 */
export type AccountsMode = "server" | "local" | "unmanaged";
export function accountsMode(deckServer: boolean, managed: boolean, server: AutoSwitch | null): AccountsMode {
  if (!deckServer || !managed) return "unmanaged";
  return server ? "server" : "local";
}

/**
 * The last order each server confirmed, kept on this computer: IDENTITIES stands in it
 * after a start while the server's settings cannot be read.
 */
const ORDERS_KEY = "deck.accountOrders";
export function loadOrders(): Record<string, string[]> {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(ORDERS_KEY) ?? "{}");
    return v && typeof v === "object" ? Object.fromEntries(Object.entries(v).filter(([, o]) => Array.isArray(o) && o.every((e) => typeof e === "string"))) as Record<string, string[]> : {};
  } catch { return {}; }
}
export function saveOrders(orders: Record<string, string[]>): void {
  try { localStorage.setItem(ORDERS_KEY, JSON.stringify(orders)); } catch { /* storage unavailable */ }
}

/** The accounts sorted in the user's auto-switch order. */
export function ordered<T extends { email: string }>(accounts: T[], order: string[]): T[] {
  const at = (e: string) => { const i = order.indexOf(e.toLowerCase()); return i < 0 ? order.length : i; };
  return accounts.map((a, i) => ({ a, i })).sort((x, y) => at(x.a.email) - at(y.a.email) || x.i - y.i).map((x) => x.a);
}

/**
 * A server's last auto-switch decision (`switched` in `deck.accounts.list`).
 * `returned`: back to an account higher in the order that has room again
 * (not said by an older deck-server, which never does that). `wait_until`:
 * unix ms; an older deck-server sends an RFC 3339 time.
 */
export interface Switched { at_ms: number; from: string | null; to: string | null; reason: string; returned?: boolean; continued: number; wait_until: number | string | null }

/** The notification text for a decision, or null when it was already shown. */
export function switchNotice(serverName: string, s: Switched | undefined, seenAt: number | undefined, name: (email: string) => string): string | null {
  if (!s || !s.at_ms || s.at_ms === seenAt) return null;
  const from = s.from ? name(s.from) : "—";
  if (!s.to) return wording.alerts.quotaDepleted(serverName, from, s.wait_until ? new Date(s.wait_until).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }) : null);
  if (s.returned) return wording.alerts.quotaRestored(serverName, from, name(s.to));
  return wording.alerts.quotaSwitched(serverName, from, name(s.to), s.continued);
}
