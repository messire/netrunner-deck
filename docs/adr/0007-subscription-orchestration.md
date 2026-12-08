# ADR 0007: Orchestration through the stock agent, within the subscription

Status: accepted, 2026-12-08 (OR-01 implemented on branch `agent-runtime`)

## Decision

Deck's orchestration never calls a model itself. The only thing that
talks to a model is the stock, unmodified Claude Code CLI, signed in with
the user's own subscription (`/login`). The orchestrator drives *agent
sessions*, not model calls; the model loop, the agent's tools and its
context stay inside the agent.

An orchestrated session is an ordinary deck-server chat pane: the same
host (`deck-server agent`), the same stream, epoch/seq replay, permission
requests and history. The orchestrator adds no second process or stream
for a session; it reads and writes through the server's agent registry.

Automation runs only when the session's billing is **confirmed**
subscription. Anything unconfirmed blocks it, with the reason shown.

## Contracts

`server/crates/deck-runtime/src/agent` (see the crate's README):

* `AgentSession`: `start_turn(turn, text, billing)`, `cancel`, `respond`,
  `resume`, `status`, `capabilities`, `facts`, `next_event`. `start_turn`
  refuses unless billing allows automation, the agent supports it, the
  session is idle and no turn of ours runs. Events: negotiated, turn
  started/finished (completed, failed, interrupted, limit reached, lost),
  progress, permission requested/closed, foreign (manual) turn, billing
  signal, process exited, host changed. A turn whose process ended or
  whose host changed is *lost* and never sent again by itself.
* `Capabilities`: unknown until the agent answers `initialize`; then
  start turn, interrupt, resume, permission prompts, set model, set
  permission mode, rate-limit events, turn usage are known; remaining
  limit only once a `rate_limit_event` carried utilization.
* `BillingState {mode, reasons, plan, identity, extra_usage,
  resets_at_ms, agent_version}`; `mode` is `subscription`,
  `limit_reached`, `unknown` or `refused` (`refused` outranks
  `limit_reached`, which outranks `unknown`). Inputs: the agent's
  environment and settings files (user, `.claude.json`, project and
  local up to the repository root, managed), `claude auth status`, and
  the session's own stream (`initialize` account, `system/init`
  `apiKeySource`, `rate_limit_event`, rate-limit errors, paid-usage
  fields). `identity` is `acct-` + 16 hex of SHA-256 of the account's
  address: the address itself is never stored, shown or journaled.
* `ledger`: per account, durable: the user's confirmation that usage
  credits are off, and every billing signal any session of the account
  reported (usage credits on, paid usage, the limit and its reset,
  allowed again). deck-server feeds it from every event of every
  headless session as it arrives, so a signal holds after the stream's
  buffer dropped it, after a restart, and for the account's other
  sessions. Credits on or paid usage refuse until the user confirms
  again; a limit holds until its reset time, a session's "allowed", or
  the user's word when no reset time was given. Replayed old events can
  only make it stricter.
* `runner`: the gate and the journal of orchestrated turns (`refused`,
  `started` intent, `finished`); the text sent is never journaled, only
  its length. A `started` left open by a stopped orchestrator is closed
  as lost when the journal opens again. A turn is interrupted on
  request, at its deadline, and at once when the agent reports usage
  credits on or paid usage mid-turn.

deck-server (`server/src/api/orch.rs`), answered before Herdr's typed
parse like `deck.agent.*`:

* `deck.orch.billing {pane_id}` → `{billing, capabilities}`.
* `deck.orch.confirm_credits_off {identity, off}`: the user's statement,
  per account, that usage credits are off; `deck.orch.clear_limit
  {identity}` (both in the ledger, `orchestrator/ledger`).
* `deck.orch.turn {pane_id, text, turn?, identity?, timeout_s?}` →
  `{turn, billing}`, `deck.orch.cancel {pane_id}`, `deck.orch.turns
  {limit?}` (journal under `orchestrator/turns`). A turn is bound to
  `identity`, else to the account of the pane's previous orchestrated
  turn; it is sent only to a connected host (never queued for the next
  process); the verdict also refuses a session whose account differs
  from the current login, and is unknown while the session's folder (its
  project settings) is not known: the host now reports it in its
  `running` event.

Deck: Tauri `orch_call`, `api.orchCall` / `api.orchBilling`, and the
chat's ORCH panel (billing mode, reasons, plan, account hash, usage
credits, capabilities; the "usage credits are off" confirmation).

## Why these rules (the agent's documentation, read 2026-12-08)

* Credentials outrank the subscription login: cloud-provider switches
  (`CLAUDE_CODE_USE_BEDROCK/VERTEX/FOUNDRY`), `ANTHROPIC_AUTH_TOKEN`,
  `ANTHROPIC_API_KEY` (always used in `-p` mode when present),
  `apiKeyHelper`, `CLAUDE_CODE_OAUTH_TOKEN`, federation profiles; a
  settings file's `env` block sets them regardless of how the agent is
  started; `ANTHROPIC_BASE_URL` sends requests elsewhere. Any of these
  in the agent's environment or settings refuses automation; a
  `CLAUDE_CODE_OAUTH_TOKEN` (subscription, but not the interactive
  login) counts as unknown.
* A successful login or a missing API key proves nothing alone: the
  check needs `authMethod: claude.ai`, a first-party provider, a
  subscription plan, an unexpired login, the session's `apiKeySource`
  `none`, and the account the session reports.
* Usage credits (pay-as-you-go past the plan's limits) are switched in
  the account's settings only; the CLI has no flag to forbid them. So
  the user confirms per account that they are off; a session that
  reports `overageEnabled`, a credits error or a fallback credit is
  refused anyway.
* `--bare` never uses the subscription login: never used.
* The terms allow the unmodified CLI signed in by the user with their
  own subscription; a third-party product may not offer claude.ai login
  or route requests on users' behalf. Deck runs the user's own CLI on
  the user's machine and never touches tokens or credentials.
* The minimum agent version is 2.1.295 (the stream-json control
  protocol and events this relies on); older agents are unknown.

## Limits

* The shape of a quota-exhausted result is not documented; the tests use
  fixtures modelled on the documented `rate_limit_event` and rate-limit
  error. The real behaviour at the limit is not verified.
* The server path is checked end to end by `server/scripts/orch_e2e.py`
  (a real deck-server and pane host, the fake agent as `claude`; CI on
  Linux and Windows).
* The opt-in real smoke (a harmless orchestrated turn on a confirmed
  subscription with usage credits off) needs the user's confirmation and
  is not done. Mandatory CI never runs a real agent.
* The agent's environment is taken as deck-server's own (panes inherit
  it); a login shell or launcher adding variables only for the agent is
  not seen.
* The agent's answer (`Completed.text`) is journaled; the text sent is
  not.
* An interrupt the agent ignores is recorded lost after a grace period;
  the process is not killed (the account stays refused if a paid signal
  caused it).
* Existing sessions are unchanged: nothing is automated unless asked for
  through `deck.orch.turn`.
