# ADR 0011: orchestrators (MAIN), worker events, worktree isolation, limits

Status: accepted, 2026-12-18 (implemented; issues #42, #43, #46, #47)

ADR 0007 stays: there is no orchestration engine, queue or workflow. The
model decides how to split work. The server only (a) tells a session when a
session it started needs it, (b) can flag a chat as an orchestrator,
(c) can give a worker its own git worktree, (d) stops endless automatic
loops. Deck only shows it.

## Decision

### MAIN is a flag on a chat

Any number of chats on a server can be MAIN (`deck.agent.main
{pane_id, on}`; MAKE MAIN / UNSET MAIN in the chat's menu). The flag is
kept in the journal and survives a restart. When it changes, the server
restarts that chat's `claude` on the same conversation, so it starts with
one more prompt paragraph (`orchestra::main_prompt`): hand everything that
needs tools to workers, small questions too (a rule of thumb like "keep small
steps to yourself" made MAINs drift into doing the work; the general
paragraph's line on splitting work is left out for a MAIN), do not block in `work wait`, tell the user only what a worker's report,
which stands in its chat (ADR 0012), does not say and
what needs the user, after a compaction re-read `work list / task /
result`. A MAIN sees and closes only its own workers. Any session may write
to any worker (`work send`); a message from a session that is not the
worker's owner arrives labelled `[deck:from session X]` (or `MAIN
session`), and only the owner is woken by that worker.

### Worker events: a journal per server, delivered to the owner

The owner of a worker is the session that started it (`deck.agent.adopt`,
kept in the journal: the pane's extra env is not restored after a restart).

A worker's state change the owner should know of is an **event**:
`completed`, `blocked` (waits for the user), `failed`, `closed`. Not events:
a failed turn the server will retry itself, a turn cut by the plan limit.
Both, and a result that is held until the work is done (ADR 0012), stay with
the worker when its host is replaced or crashes (ADR 0017).
`event_id` is `<worker>/<epoch>/<seq>` (epoch: one run of the worker's
host, seq: its stream position) and `<worker>/<epoch>/closed`, so one
transition has one id whatever is restarted.

Files, next to the server's socket:

* `orchestra/journal.json`: MAIN flags, owners, events, cycle counters.
  Written whole: temp file, fsync, rename.
* `orchestra/results/<pane>.json`: the reply of every turn of a worker
  (`work result ID --turn N`).

An event goes `recorded → acked → processed`:

* **recorded**: written before anything is sent.
* **sent**: when the owner can take it (connected, idle, no open request,
  no pending retry or limit, 5 s after it connected) the server sends ONE
  line for all its recorded events: `[deck:worker-events] <worker> [key]
  turn N completed (event <id>); ...`. No details: the owner reads them
  with `work result`. The line goes in by the server's own path, not
  `deck.agent.send`: it does not reset retry counters, does not unlock ICE
  and does not count as the user writing.
* **acked** (ACK): `claude` echoed the line (`--replay-user-messages`), so
  it is in the owner's conversation and transcript. That transcript is the
  durable inbox: nothing else is stored.

  The line has a uuid from the server, `signal_id` in the journal, and keeps
  it when it is sent again; `claude` takes no uuid twice. The owner's host
  keeps the line until `claude` has taken it (ADR 0017), so to a host of the
  server's build it goes once. It is sent again, at the earliest 60 s after
  the last time, when that host says `dropped` or `unsure`, when another
  host runs the pane or the server was restarted, and to a host of another
  build as long as there is no echo. Before that the server looks for
  `(event <id>)` in the owner's transcript, so a lost echo does not make a
  duplicate.
* **processed**: the owner ended a turn after the ACK (its next `result`),
  or read the worker itself (`work wait`, `work result`, `work close`).
  This is the durable sign that the owner dealt with the event.

After a crash or restart: recorded events are sent as above; acked ones are
not sent again (they are in the conversation). An idle owner with acked,
unprocessed events gets one short reminder line per server run.

When the owner's own chat is closed for good, its events, owner links and
counters are dropped at once: there is no one left to tell. The workers'
results stay for the 7 days.

Cleanup (at start and daily): an event is dropped when it is processed AND
24 h passed since its ACK; a worker's results 7 days after it was closed,
unless one of its events is not processed yet. Turn numbers are counted in that file, not in the running server, so they stay the same over a restart.

### `--key` is per caller

`work start --key K` looks for K only among the caller's own sessions. Two
MAINs may use the same key for different work.

### Isolation: `work start --worktree`

The worker gets its own branch `work/<owner>/<key or id>` and git worktree,
made from the current commit by the server's `worktree.create`. Nothing is
merged for anyone: the owner reviews and merges, then `work clean`.
`work clean` removes only worktrees made this way and refuses while the
session is open, files are uncommitted, or commits exist on no other
branch or remote. The same key asked for in the other mode is an error
that names both modes; nothing is sent or created.

### Limits on automatic work

`<config>/orchestra.json`, `deck-server work limits [--cycles N] [--depth N]
[--workers N]`, `deck.agent.limits`:

* `cycles` (10): messages in a row from an owner to one worker without the
  user. At the limit the send is refused, that pair is paused, the user is
  told once in the owner's chat. A message from the user in the owner's
  chat resumes all its workers; in the worker's chat, that worker.
* `depth` (3): how deep workers may start workers (a session nobody
  started is 0).
* `workers` (none): workers working at the same time, when the user set a
  number. Without one, more than 8 start only while the node is not
  overloaded (ADR 0016, "The queue"). Checked before anything
  is opened (`deck.agent.admit`) and when an agent writes to an idle worker.

A refusal says what was refused and why; the model is told to pass it to
the user.

### Deck

`deck.agent.list` adds `main`, `depth`, `paused_workers`; the tree gets
`roles` (pane, main, started_by) from servers that know them. Deck pins the
MAIN chats of a server in a group on top and nests workers under the live
session that started them; a folded owner shows how many workers it has and
whether one works or waits. What a worker asks the user (permission,
question) is shown as a card in its own chat and in the chat at the top of
its chain; the answer goes to the worker either way. A worker's finished
turn raises no notification (its owner is told); its question notifies and
opens the chat at the top of the chain. Lines the server writes into a chat
(`[deck:worker-events]`, `[deck:from ...]`) are shown as notes. A server without roles (herdr, older
deck-server) looks as before.

RUNS views (#50–#52): `deck.agent.list` also says `orchestra: true` (the
server knows orchestrators, even with no chat) and per chat `failed` (its
last finished turn was an `is_error` result; cleared when a new turn starts:
a user message or the next assistant event). RUNS gets two tabs when at
least one linked server knows orchestrators: REPOSITORIES (the plain tree,
every chat at its own place, no MAIN group) and ORCHESTRATORS (per server:
a row per MAIN with "working / all" of its live chats at every level and an
INPUT + FAILED alarm; opened, an ACTIVITY MATRIX with a cell per worker, a
legend that filters, a search and the problem rows; then STANDALONE RUNS,
which fold like MAIN).
Chats whose owner is gone (or whose chain runs in a circle) get a NO OWNER
card. The pick is kept in `deck.runs.view`; without such a server the tabs
are hidden and the pick stays. Nothing is guessed from names or paths.

Claude Code (seen in 2.1.329) records the system prompt with the first request
and sends the record on every resume. deck-server switches that off in
`initialize` (`systemPromptSnapshot: false`), so an updated server or MAKE
MAIN reaches chats that were open before. Price: when the rules did change,
the next message of such a chat is read without the prompt cache once.

## Not done

* MAIN on one server driving workers on another.
* MAIN rotation at a full context.
* Handing a worker over to another owner; shared workers.
