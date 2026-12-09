# ADR 0007: Self-organizing agents: means, a meter, accounts on the server

Status: accepted, 2026-12-09; implemented on branch `self-org` (server and
Deck). Where the implementation differs from the first text, the text below
says so ("As built").
Supersedes the direction of branch `agent-runtime` (kept as an archive,
not merged): no server-side task engine, workflows, queue or memory.

## Context

The `agent-runtime` branch built an orchestrator that decides for the
model: task state machines, executor/critic/judge workflows, a priority
queue, its own memory. Freehand (microsoft/FreeHand) shows the opposite
works better with frontier models: give the model means, a meter and its
own context, describe the runtime in a few words, and let it organize the
work itself. Deck cannot replace Claude Code (subscription only, no paid
API), but it can give each Claude Code session the same three things.

## Decision

Deck adds no orchestration logic. It gives every deck-server agent:

1. **Means**: a command in its shell to open other sessions on its own
   server, give them work, see their state and take their result.
2. **A meter**: its server's accounts and their limits, and its own
   context use.
3. **Accounts that keep working**: deck-server itself switches the
   machine's account when the active one hits its limit, and continues
   the turn the limit cut.

How to split a task, how many sessions to open, when to wait: the agent
decides. Workers are ordinary chats: they show in Deck's tree, the user can
open, read, answer and stop them like any other session.

### 1. `deck-server work` (the agent's means)

`deck-server` is already first on every pane's `PATH`. New subcommands,
speaking to the server the pane belongs to (the pane's own socket, the
same API Deck uses; no second channel). Output is short plain text;
`--json` gives one JSON object.

| command | does |
|---|---|
| `work start [--cwd DIR] [--title T] [--model M] TASK` | opens a new tab (an agent pane) in the workspace of DIR (default: the caller's cwd), sends TASK as its first message, prints the new session's id. `-` reads TASK from stdin. |
| `work list` | the sessions this caller started (and, with `--all`, every session of the server): id, title, state (`working`, `idle`, `blocked: needs the user`, `exited`), last activity. |
| `work wait ID... [--timeout S]` | blocks until each named session is no longer `working`, then prints their states. Exit code 0 when all are idle, 2 on timeout, 3 when one is blocked on the user. |
| `work result ID` | the session's last assistant reply (text). As built: kept by the server from the session's stream, so it is there for sessions this server process saw finish. |
| `work send ID TEXT` | another message to that session (delivered when it is next idle). |
| `work stop ID` | interrupts its turn. Closing the tab stays the user's. |
| `work meter` | this server's accounts: active one, 5h and 7d use with reset times, which are excluded from auto-switch; plus the caller's context size and window. |

The caller's pane id comes from the pane environment (as Herdr's own CLI
does). A worker records who started it (`started_by` pane id), so `work
list` and Deck's tree can show the relation; nothing else depends on it.
As built: `work list` uses it; Deck's tree does not show it yet.

Permission requests of a worker are not answered by the agent that
started it: they go to the user like in any chat (`blocked` in the tree,
notification). `work wait` reports them.

Scope of v1: sessions on the caller's own server only. Workers on another
server would need server-to-server links, which ADR 0002 does not have;
not invented here.

### 2. The runtime description

Every agent `claude` gets one short descriptive paragraph through
`--append-system-prompt` (about 100 words): it runs inside Netrunner Deck
on server X; `deck-server work` exists and what each subcommand does;
`deck-server work meter` shows its limits. No rules, no workflow, no "you
should". The user's own harness (CLAUDE.md, skills, agents, commands) is
untouched and keeps loading as now.

### 3. The meter

* `work meter` (above), from `deck-accounts` usage (already cached 180 s)
  and the session's own stream (`rate_limit_event`, `result.usage`,
  context window from `system/init`/model).
* In Deck's chat, a dim line under each finished turn: duration, context
  used / window, and the active account's 5h % (from the same data the
  stream already carries). No new server method beyond what the agent
  stream sends. As built: the 5h % is shown on the last turn only (it is
  the account's use now, not at that turn).

### 4. Account switching lives on deck-server

Deck is only a terminal to its servers; each server has its own
accounts. Today the auto-switch decision runs in Deck (App.tsx
`runAutoSwitch`, settings in Deck's localStorage) and only while Deck is
open. It moves into deck-server:

* Settings per server, next to the accounts store
  (`<config>/accounts/auto-switch.json`): `enabled` (default true),
  `order` (emails), `excluded` (emails). Methods
  `deck.accounts.autoswitch.get` / `.set`. Deck's Preferences → ACCOUNTS
  lists every connected server in its own section and edits each one's
  settings.
* Trigger: a session's stream reports the limit (rate-limit error or
  `rate_limit_event` with the limit reached), or the periodic usage check
  (every 30 s, as Deck did; the active account's usage is cached at most
  30 s) finds the active account at >= 99.5% of 5h or 7d.
* Action: switch to the next allowed account that is not exhausted
  (existing `switch`; agents restart `claude` at idle on the new login, as
  now). After a switch that happened, the next one waits 2 minutes; a
  check that switched nothing never delays the next. Connected Decks learn
  of it from the server's last decision. As built: that is a `switched`
  field in the `deck.accounts.list` reply (Deck asks every 30 s), not a
  pushed event.
* Continue: each session whose turn ended on the limit gets one
  "continue" message after the switch, once its `claude` runs on the new
  login. Never more than once per cut turn.
* No allowed account left: nothing is switched; sessions wait; the event
  says until when (earliest reset).
* Deck: the client-side auto-switch goes away for servers that switch by
  themselves. Existing local settings are sent once to each connected
  deck-server that has none yet. Account names (RENAME) stay in Deck,
  keyed by email, as now. As built: a deck-server too old to have
  `deck.accounts.autoswitch.*` keeps Deck's local settings and is switched
  by Deck as before, until it updates.

### Subscription only

The host starts `claude` without `ANTHROPIC_API_KEY`,
`ANTHROPIC_AUTH_TOKEN` and other provider variables in its environment,
so an agent can never fall back to paid API use. `work start` refuses
when the machine has no signed-in subscription account.

## Not in this ADR

Per-turn undo (shadow git snapshots), workers on other servers, the agent
editing its own history. Each can follow separately.

## Consequences

* Small: a CLI over existing methods, one settings file, one background
  check, one chat line. No task engine, queue or journal.
* Behaviour depends on the model's judgment. With weaker models it may
  open too many sessions; the meter and the user's view of every worker
  are the checks.
* The appended paragraph is the only text Deck adds to what the model
  sees; changing it is a product decision, not a refactor.
