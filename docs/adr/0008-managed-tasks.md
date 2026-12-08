# ADR 0008: Managed tasks over a session, with a durable journal and recovery

Status: accepted, 2026-12-08 (OR-02 implemented on branch `agent-runtime`)

## Decision

A *task* is a user's goal run as orchestrated turns in one existing
headless session (a deck-server chat pane). The server owns it: its id,
the session (pane) it runs in, the subscription account it is bound to
(hashed, `acct-…`), the billing configuration it was checked against,
the goal, local limits and an explicit state. The client only shows it
and sends the user's commands. Tasks are opt-in: the user creates one in
the ORCH panel; no existing session changes by itself.

The engine is `deck_runtime::task::Engine`, over a `Host` (deck-server:
the pane's existing host through the agent registry and the OR-01
billing verdict). It adds no process or stream of its own.

## States

`queued`, `running`, `waiting_permission`, `waiting_subscription`,
`cancelling`, `done` (with the answer and the user's review:
`unreviewed`, `accepted`, `rejected`), `failed`, `cancelled`
(`confirmed`), `uncertain`, `recovering`. Transitions are checked against
one table (`task::allowed`); an unknown outcome never becomes `done`.

Kept apart: the task's state, its turns' outcomes (OR-01 `TurnOutcome`),
the session's status, the host's connection, and billing. A finished
answer is not a met goal: `done` waits for the user's review.

## Commands

`deck.orch.task.create {pane_id, goal, workspace?, max_turns?,
max_duration_s?, turn_timeout_s?}`, `start`, `cancel`, `recover {action:
retry|abandon}`, `review {accepted}` (each with `task_id` and the
`version` it acts on: a stale version is refused as `conflict`), `get`,
`list {pane_id?}` (with `halted`).

* One operation per session: a task's turn reserves the pane against
  `deck.orch.turn` and other tasks (`Host::begin`/`end`); a manual turn in
  the chat makes the session busy and the start is refused.
* Before every turn: local limits (turns sent, wall time from the first
  start), then billing bound to the task's account. Anything but
  `subscription` moves the task to `waiting_subscription` with the
  reasons; nothing is sent and no paid source is tried. The user starts it
  again later ("try again"); it continues with a fixed "continue" message.
* A turn longer than `turn_timeout` (capped by what is left of the task's
  time, also after a reattach) is interrupted and the task fails. A paid
  source reported during the turn, or with its result, interrupts it or
  fails the task (the answer stays in the session); only a change during
  the turn counts, not one replayed from earlier turns.
* A send the session refuses before anything leaves (busy because of a
  manual message, link down) returns the task to `queued`; a later start
  continues it (`continue` message) if it had turns before.
* Cancel: before a turn, immediate; during one, the agent is interrupted
  and the task is `cancelled {confirmed: true}` when the agent confirms,
  `uncertain` when it does not end the turn within the grace period.
  Cancelling an `uncertain` task gives `cancelled {confirmed: false}`.
  A cancel accepted between the send and the follower's start is applied
  when the follower starts.
* Permission requests: the task waits while any is open
  (`waiting_permission` with their ids) and runs again when all are
  answered.

## Durability and recovery

`<config>/orchestrator/tasks`: a `deck_runtime::store` journal (the
truth) and a `tasks` snapshot (checkpoint, rebuilt from the journal when
behind). Exclusive ownership through the store's OS lock.

* Intent before action: the task's `running` state and then the turn's
  intent are durable before the message is sent; the turn's end after.
* Observed events are kept for display only: not journaled and not a new
  task version (they reach the snapshot with the next write and may be
  lost in a crash), so a chatty turn neither grows the journal nor makes
  the user's commands stale.
* Any failed write halts the engine: it accepts nothing until reopened
  (deck-server reopens it on the next call and replays the journal).
* After a restart, every task with a turn in flight is reconciled with
  its session: the session's buffered stream is read with the turn
  adopted as ours (the stream's backlog keeps the turn's own message next
  to its result, `deck_agent::Backlog`, so a turn that ended meanwhile is
  matched). A reconnecting host says up to which event it replays its
  buffer (`deck.agent.host {replay_to}`), and the server reports it
  connected only once that event is in, so this read sees the whole
  buffer, not the part that came first. Ended → its outcome is recorded; still running →
  followed again; never seen taken by the agent, or the agent host was
  replaced → `uncertain`. A turn whose intent was never written was
  never sent → `queued`. A session that is not reachable yet (its host
  has not reconnected) leaves the task `recovering`; it is tried again on
  each call and the user may abandon it; an abandon made while a
  reconciliation runs wins (it checks the task is still recovering before
  it records anything or reserves the pane).
* A shut-down engine follows and reconciles nothing more; a turn it sent
  meanwhile stays open in the journal for the next owner.
* Nothing whose outcome is unknown is sent again by itself; `recover
  retry` is the user's explicit choice (the work may run twice).
  Exactly-once is not promised for a turn whose end nobody saw.

## Limits

* Observed events are the orchestrator's partial view (tool names,
  permission requests, billing signals, manual messages), the last 50 per
  task, not the agent's full history (that stays in the session).
* Where a server restart also ends the pane's agent (Windows: the server
  owns the panes' consoles), a turn in flight is lost and the task becomes
  `uncertain`; where the pane outlives the server (Unix), it is followed to
  its end. Both are covered by `server/scripts/orch_e2e.py`.
* A permission request is answered by the user in the chat; the task
  only shows that it waits.
* The goal is stored in the task journal (it is the user's task text);
  the account is stored only as its hash.

## Verification

`crates/deck-runtime/tests/task.rs` (fake agent and scripted streams):
happy path with review, concurrent starts, a second task and a reserved
pane, manual turn, duplicate/replayed events, disconnect with explicit
retry, restart mid-turn (reattach), unreachable session after restart
(waits, abandon), crash between state and intent, uncertain journal
write, failed snapshot, cancel, timeout, subscription and local limits,
transition table. `scripts/orch_e2e.py` drives the real server and pane
host with the fake agent, including a server restart mid-task.
