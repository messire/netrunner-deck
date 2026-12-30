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
  `order` (emails), `excluded` (emails). A file that is there and cannot be
  read is an error, never the default: nothing is switched, by the server or
  by Deck, and nothing is written over it until the user mends or deletes it.
  Methods
  `deck.accounts.autoswitch.get` / `.set`. Deck's Preferences → ACCOUNTS
  lists every connected server in its own section and edits each one's
  settings.
  Accounts not in `order` come after the listed ones and are equal among
  each other; so are all of them while no order is set.
* Trigger: a session's stream reports the limit (rate-limit error or
  `rate_limit_event` with the limit reached), or the periodic usage check
  (every 30 s, as Deck did; the active account's usage is cached at most
  30 s) finds the active account at >= 99.5% of 5h or 7d.
* Action: switch to the next allowed account that is not exhausted
  (existing `switch`; agents restart `claude` at idle on the new login, as
  now). After a switch that happened, the next one waits 2 minutes; a
  check that switched nothing never delays the next. The order is a
  priority: see "Back up the order" below. Connected Decks learn
  of it from the server's last decision. As built: that is a `switched`
  field in the `deck.accounts.list` reply (Deck asks every 30 s), not a
  pushed event.
* Continue: each session whose turn ended on the limit gets one
  "continue" message after the switch, once its `claude` runs on the new
  login. Never more than once per cut turn. That holds too for a turn the
  old login's limit cuts after the switch.
* No allowed account left: nothing is switched; sessions wait; the event
  says until when (earliest reset).
* Deck: the client-side auto-switch goes away for servers that switch by
  themselves. Existing local settings are sent once to each connected
  deck-server that has none yet. Account names (RENAME) stay in Deck,
  keyed by email, as now. As built: a deck-server too old to have
  `deck.accounts.autoswitch.*` keeps Deck's local settings and is switched
  by Deck as before, until it updates.

#### Back up the order (2026-12-25, #123)

At first the machine left an account only at its limit: with A > B > C and
A and B used up it stayed on C until C was used up too, however long A had
been free again. Now the order holds all the time:

* While the active account has room, AUTO-SWITCH moves only up: to the first
  account above it that is allowed (not excluded, sign-in works) and shown
  to have room. Never down or sideways, so it does not go round. At its
  limit, or when a session was refused, it takes the next allowed account
  from the top, as before.
* Only an order the user set makes one account higher than another. On a
  machine where none was set (never configured, or `order` empty) nothing
  moves while the active account has room; at the limit the list's order
  picks the next one, as before. (The first version took the list's order for
  the user's: a machine nobody had configured then left the account its user
  was on after 2 minutes.)
* Shown to have room means: the usage endpoint answered (not an error, not
  last known figures), no longer ago than an inactive account's figures are
  kept (3 minutes, and 30 s for a check), and both the 5-hour and the weekly
  window are there and below 99.5%. That the reset time has passed is no
  proof, only the reason to ask.
* Asking: figures whose reset has passed since they were read are not
  reused, so an account is asked about right at its reset, and once more
  30 s later if it still shows a full window or the answer fails; otherwise
  every 3 minutes (30 s for the active one). While the endpoint refuses
  (429, 5xx) its `Retry-After` or our growing wait goes first, at a reset
  too. The check runs every 30 s, at the next reset, at the end of the
  pause and at the server's start.
* A refusal counts against the account that chat's `claude` started on: its
  host reads it from Claude Code's files at the start and says so in its
  `running` event; for a construct the server reads it before the call. The
  machine's login may be another one by then, or changed outside Deck, or
  AUTO-SWITCH may be off. A host that does not know it blames nobody.
* A refusal is news when the host had not sent it to any server before
  (`sent_seq`, said when it connects), however soon after connecting it
  comes: at a limit a new chat is refused at its first message.
* An account a session was refused on is left alone, whatever its figures
  say: they lag behind and do not show every limit. How long depends on what
  was refused:
  * the 5-hour or the weekly window, with its reset: until figures read
    after that reset show room;
  * anything else (one model's limit, too many requests at once, no time
    said): 10 minutes, twice as long each time it refuses again after that,
    2 hours at most.

  Either ends early when figures read after the refusal showed the account
  full and then with room. When no other account is left, one whose fresh
  figures show room is tried again after that same growing wait, even before
  the reset it named; so the login does not go round quickly.
* The 2-minute pause follows every change of the login, a choice of the
  user's (Deck, or signing in with `claude`) included. Then the order counts
  again: **a lower account chosen by hand is left after 2 minutes if a
  higher one has room.** Who wants to stay on it moves it up, takes the
  higher ones out, or switches AUTO-SWITCH off.
* Times are the wall clock's. After a sleep the first check, within 30 s,
  asks anew. The clock is read after every wait, and a time up to 5 minutes
  ahead is not taken for a clock that was set back. The pause and the
  refusals are kept in `accounts/auto-switch-state.json` (emails and times,
  no tokens).
* Several servers of one user (`--session`) share that store: the state is
  read anew each time under a file lock, not kept in memory, and each server
  restarts its own agents when it sees, within 30 s, that the login changed
  elsewhere (in another server, or with `claude`). Only the server that
  switched reports it in `switched`.
* One switch at a time: checks run one after the other on the whole machine
  (`auto-switch.lock`), and every change of the login (a switch by hand, a
  sign-in, AUTO-SWITCH) takes the same lock (`accounts.lock`). Under it
  AUTO-SWITCH asks again whether the login is still the one it decided for
  and the settings and refusals still say the same; else it does nothing
  until the next check.
* Turns under way end on the login they started with, and their limit does
  not count against the new one. Every move of AUTO-SWITCH, also one back up
  the order, sends its "continue" to the turns a limit had cut: they waited
  while no account had room. A login the user changes sends none.
* Constructs have no switch of their own. Their calls run on the machine's
  login of the moment. One refused at the limit reports it as a session
  does, and is tried again in a minute if the machine moved, not at the old
  account's reset.
* `switched` says `returned: true` and the reason; Deck's notification says
  which account has room again. An older Deck does not know `returned` and
  says that the account it left reached its quota. `wait_until` is in unix ms.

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
