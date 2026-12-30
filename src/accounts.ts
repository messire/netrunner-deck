import type { AccountList } from "./api";

/**
 * The accounts Deck has read last, and the server they are of: an account is a number in its own server's list, so a list
 * is shown and acted on for that server only.
 */
export interface KeptAccounts { server: string | null; list: AccountList }

/** The only server of an older Deck has no name: `null`, or "" from its panes' ids. */
export const sameServer = (a: string | null, b: string | null) => (a ?? "") === (b ?? "");

export const accountsOf = (kept: KeptAccounts | undefined, server: string | null): AccountList | undefined =>
  kept && sameServer(kept.server, server) ? kept.list : undefined;

/** `server` answered while `shown` is on screen: an answer of another one is dropped. */
export const answered = (kept: KeptAccounts | undefined, shown: string | null, server: string | null, list: AccountList): KeptAccounts | undefined =>
  sameServer(shown, server) ? { server, list } : kept;

/** `server` could not be read: its own last list stays, unless that said that it keeps no accounts. */
export const afterFailure = (kept: KeptAccounts | undefined, server: string | null): KeptAccounts | undefined =>
  accountsOf(kept, server)?.managed !== false && kept && sameServer(kept.server, server) ? kept : undefined;
