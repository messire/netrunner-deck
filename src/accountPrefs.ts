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

/** The accounts sorted in the user's auto-switch order. */
export function ordered<T extends { email: string }>(accounts: T[], order: string[]): T[] {
  const at = (e: string) => { const i = order.indexOf(e.toLowerCase()); return i < 0 ? order.length : i; };
  return accounts.map((a, i) => ({ a, i })).sort((x, y) => at(x.a.email) - at(y.a.email) || x.i - y.i).map((x) => x.a);
}

/** A server's last auto-switch decision (`switched` in `deck.accounts.list`). */
export interface Switched { at_ms: number; from: string | null; to: string | null; reason: string; continued: number; wait_until: string | null }

/** The notification text for a decision, or null when it was already shown. */
export function switchNotice(serverName: string, s: Switched | undefined, seenAt: number | undefined, name: (email: string) => string): string | null {
  if (!s || !s.at_ms || s.at_ms === seenAt) return null;
  const from = s.from ? name(s.from) : "—";
  if (!s.to) return `${serverName}: ${from} reached its limit and no other account has room${s.wait_until ? ` · until ${new Date(s.wait_until).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}` : ""}`;
  return `${serverName}: ${from} reached its limit → ${name(s.to)}${s.continued ? ` · ${s.continued} session${s.continued > 1 ? "s" : ""} will continue` : ""}`;
}
