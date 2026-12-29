/**
 * Providers beside Claude (ADR 0018), as a node tells of them (`deck.providers.*`; Rust: `deck_agent::provider`,
 * `deck_accounts::provider_accounts`). Samples: `server/fixtures/orch`. A node that answers `unknown_method` has none of
 * it: the part is absent then, not empty.
 */

/** What is not known is never a yes. */
export type Able = { is: "yes" } | { is: "no"; why: string } | { is: "unknown" };
export type Ability = "approvals" | "interrupt" | "steer" | "resume" | "rewind" | "model" | "mode" | "images" | "usage" | "limits" | "bound" | "kit";
/** `refused`: a key, or overage that is on. Work starts by itself only on the first two. */
export type Billing = "confirmed" | "local" | "unknown" | "refused";
/** Three words: what is not known is not used up. */
export type Limit = { is: "has_room" } | { is: "used_up"; until_ms: number | null } | { is: "not_known" };
export interface ProviderModel { id: string; title: string; /** Tokens. */ context: number | null; images: boolean; /** Taken when none is named. */ usual: boolean }

export interface Provider {
  id: string; title: string; enabled: boolean; installed: boolean;
  version: string | null; min_version: string | null; support: Able; signed_in: Able;
  billing: Billing; billing_why: string | null;
  models: ProviderModel[]; /** One that is missing: not known. */ can: Partial<Record<Ability, Able>>;
  /** When it was looked at; null: not yet. */ at_ms: number | null;
}
/** `list` and `set`. */
export interface ProviderList { providers: Provider[] }
/** `set`: what is not named stays; an empty `program`: none of the user's. */
export interface ProviderSet { provider: string; enabled?: boolean; program?: string; auto_switch?: boolean }

export interface ProviderAccount {
  /** `<provider>:<uuid>`; `title` is its e-mail or name. */
  id: string; provider: string; title: string; plan: string | null; active: boolean; signed_in: boolean;
  billing: Billing; billing_why: string | null; limit: Limit;
  windows: { name: string; /** 0 to 100. */ used: number | null; until_ms: number | null }[];
  at_ms: number | null;
}
/** `accounts` and `signout {account}`. */
export interface ProviderAccounts { accounts: ProviderAccount[] }
/** `signin.start {provider, account?}`, `signin.status {job}`; `signin.cancel {job}` answers `{ok}`. */
export interface SignIn {
  job: string; provider: string; state: "starting" | "open" | "done" | "failed" | "expired";
  /** The user opens `url`, and types `code` where one is shown. */
  url: string | null; code: string | null; until_ms: number | null; account: string | null; why: string | null;
}
