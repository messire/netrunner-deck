import { createSignal } from "solid-js";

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
 * AUTO-SWITCH (Preferences → ACCOUNTS): when the active account of a machine
 * reaches its limit, Deck switches that machine to the next account, in the
 * user's order, skipping the ones they took out of auto-switching.
 * Also kept on this computer only, by email.
 */
export interface AutoSwitch {
  on: boolean;
  /** Emails in the order to switch to; accounts not listed come after, as the server lists them. */
  order: string[];
  /** Emails auto-switch never switches to. */
  off: string[];
}
const AUTO_KEY = "deck.accountAutoSwitch";

function loadAuto(): AutoSwitch {
  try {
    const v = JSON.parse(localStorage.getItem(AUTO_KEY) ?? "{}") as Partial<AutoSwitch>;
    return { on: v.on ?? true, order: Array.isArray(v.order) ? v.order : [], off: Array.isArray(v.off) ? v.off : [] };
  } catch { return { on: true, order: [], off: [] }; }
}

export const [autoSwitch, setAutoSwitchRaw] = createSignal<AutoSwitch>(loadAuto());
export function setAutoSwitch(a: AutoSwitch): void {
  setAutoSwitchRaw(a);
  try { localStorage.setItem(AUTO_KEY, JSON.stringify(a)); } catch { /* storage unavailable */ }
}

interface AccountLike { number: number; email: string; active: boolean; usage?: { fiveHour?: { pct: number }; sevenDay?: { pct: number } }; lastGoodUsage?: { fiveHour?: { pct: number }; sevenDay?: { pct: number } }; usageStatus?: string }

/** The account has used up its 5-hour or weekly limit. */
export function exhausted(a: AccountLike): boolean {
  const u = a.usage ?? a.lastGoodUsage ?? {};
  return Math.max(u.fiveHour?.pct ?? 0, u.sevenDay?.pct ?? 0) >= 99.5;
}

/** The accounts sorted in the user's auto-switch order. */
export function ordered<T extends { email: string }>(accounts: T[], order: string[]): T[] {
  const at = (e: string) => { const i = order.indexOf(e.toLowerCase()); return i < 0 ? order.length : i; };
  return accounts.map((a, i) => ({ a, i })).sort((x, y) => at(x.a.email) - at(y.a.email) || x.i - y.i).map((x) => x.a);
}

/** The account to switch to now, or null: the active one still has room, or no other one does. */
export function nextAccount(accounts: AccountLike[], s: AutoSwitch): number | null {
  if (!s.on) return null;
  const active = accounts.find((a) => a.active);
  if (!active || !exhausted(active)) return null;
  const pick = ordered(accounts, s.order).find((a) => !a.active && !s.off.includes(a.email.toLowerCase()) && !exhausted(a) && !/relogin|expired/i.test(a.usageStatus ?? ""));
  return pick ? pick.number : null;
}
