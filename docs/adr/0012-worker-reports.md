# ADR 0012: worker reports the user can answer, close and restore

Status: accepted, 2026-12-22 (implemented; issues #58, #59, #63)

ADR 0011 gives a MAIN one line per worker event. The user reads MAIN and wants
to act on what is said there: answer that worker, look at it, close it, bring
it back, and see at a glance which task a message is about. Titles repeat,
tabs move and several workers report at once, so the target must never be
guessed.

## Decision

### The link is the event id, resolved by the server

A signal line names each event (`(event <worker>/<epoch>/<seq>)`). Deck shows
one report per event and sends that id back, nothing else. The server keeps
event id → Claude session id → the pane that has this session now
(`deck_agent::reports`). A pane id is not enough: it can be gone, or run
another conversation. Text, titles, the open tab and the order of messages
are never used to find a target. An event the server does not know has no
actions and a plain `CLAUDE` header.

Reports made by a server from before this record are linked when a chat that
shows them is opened: the journal and the kept results give the event's words
and time, and the conversation whose transcript has exactly those words at that
time said them. None, or more than one: the report stays plain. Such a run is
called what its tab is called, else by its key or task.

Kept in `orchestra/`: `runs.json` (title, owner, closed or not, where it
stood, its events) and `reports/<session>.json` (the worker's last words per
event and what the user answered). It outlives the event journal, because the
owner's transcript keeps its reports for good; the oldest closed runs go
after 500.

### Work handed on is an event too

The user wants to act on a run while it works, not only after its first
report. So the message an owner gives its worker (`work start`, `work send`)
is noted when it is delivered: an event `<worker>/<epoch>/handed-<ms>` of the
run, with the owner's Claude session id and the time. It is no signal, the
owner is told nothing. Reply, close and restore take it like any other event.

Deck asks for the hand-overs of the conversation it shows (`owner_session`)
and puts their actions under the first message shown after them in the same
turn of the user (`handedIn`). Here time does find the place in the chat, but
never the target: which run it is comes from the server. Both times are of one
machine. No such message in that turn: no actions until the report. A message
about several runs has a named row for each.

### Methods

| Method | Does |
| --- | --- |
| `deck.agent.reports {events, owner_session?}` | per event: run, title, `open` / `closed` / `offline`, restorable, pane, text, answers; with `owner_session` also that conversation's hand-overs |
| `deck.agent.reply {event, text, images?, quote?, reply_id?}` | the user's answer to that run only |
| `deck.agent.run_close {event, stop?}` | closes that run; a working one answers `working` until `stop` is given |
| `deck.agent.run_restore {event, owner?}` | the same conversation in a tab again |
| `deck.agent.title`, `deck.agent.titles` | the task's name, and the names of an owner's open workers |

**Reply.** The target is looked up and the message handed over under one lock.
A closed run, a tab with another conversation, a host that is away: refused
with the reason, and Deck keeps the draft and its binding. `reply_id` makes a
retry after a lost answer safe: it is delivered once. The worker gets
`[deck:reply-to turn N (event …)]`, the quoted message and the user's words;
MAIN's conversation gets nothing: Deck shows the answer in its chat as the
user's message, at its time (`repliesUnder`).

A message of the chat itself (#145) is answered without an event: it is an
ordinary message to the same session, sent and confirmed like every other. Its
text begins with `[deck:reply-to message by=user|assistant at=TIME]` and the
whole message quoted (`quoteHead`), which `replyOf` reads back. The answer is
bound to the session the message stands in and goes to no other.

**Close.** Only that run's tab (its pane, when the tab has more). A run with
open workers of its own is refused; the group and the worktree stay. The owner
is not woken for a run that was done.

**Restore.** One at a time per run; a run that is there is returned as it is,
so a second click opens no second tab. It returns with its title, owner, model
and permission mode, in the space of its folder.

### A task's name is given once

`work start --title T` is required from an agent: 1–3 words by meaning, in the
language of the request. A name an open worker of the same owner has is
refused once with a hint to use what sets the task apart in the request;
`--same-title` accepts it when nothing does. No numbers or ids are added:
two tasks may share a name, the link does not depend on it. The name is the
tab's label; a rename by the user wins and shows everywhere, in old reports too.

### Which of MAIN's own messages carry a name

A message of a turn that was begun by reports of one run is about that run and
gets its title and actions. A turn begun by several runs, or by the user, is
MAIN's own: plain header, and each report above it has its own actions.

### A MAIN's chat holds the short part only

People do not read long texts, and asking the model to be brief did not hold:
its own habits and other rules on reports won. So Deck decides what is shown
(`src/brief.ts`), and the prompts help it along:

- **Short part and DETAILS.** `orchestra::worker_prompt` (a chat another
  session started) and `main_prompt` ask for one to three sentences and put
  the rest below a line `[deck:details]`. Without that line Deck cuts the
  short part itself: the first words that are not a heading, whole sentences
  up to 280 characters, one sentence when the message only tells that work was
  handed on, and the question the message ends on. DETAILS shows all of it.
- **One task, two messages:** that it was handed on, and its result. Of the
  reports a run made since it was last asked something (`work start`,
  `work send`, the user's answer from MAIN) only the latest is shown, and a
  close after a result is not. Of a turn that hands work on, only the
  message after it is shown. The steps that deal with workers
  (`deck-server work …`) are not shown unless they failed.
- **Nothing twice.** What a MAIN writes in a turn that reports began goes into
  the DETAILS of the report it follows. Only a message that starts with
  `[deck:note]`, in a turn begun by the reports of several runs, stands on its own. A question it ends on is shown under the
  report when the report asks none. When the run said nothing, the MAIN's
  words are the report.

Other chats show whole messages, without the marks. The text a server keeps
and `work result` prints has them.

### An owner gets one result per task, not one per turn

A worker's turn ends whenever it stops to wait: each built-in subagent that
finishes begins and ends one more turn. Told of every turn, the owner got
"part 4 is ready, waiting for the rest" over and over. Asking the model not to
was not enough, so the server decides (`orchestra::verdict`, `State::settled`):

- A turn that ended well is **held** while the worker's built-in subagents or
  sessions it started are at work, or while events of those sessions wait for
  it. Its next good turn takes the held one's place. Background shells and
  teammates are not waited for: they may never end. Subagents that gave no
  sign of life for 30 minutes are not waited for either; the owner then gets
  what there is, and the result later.
- With the result the worker is **settled**. What it does after that, the user
  asked of it in its own chat: the owner hears nothing, also not that it was
  closed. `work send` of the owner and the user's REPLY from the owner's chat
  ask for a result again; a message in the worker's own chat does not. While
  the worker is busy with something of the user's own, the owner's result is
  that of the turn that took the owner's message in.
- `blocked` and `failed` are told at once while a result is owed.

`settled` is in the journal. The host keeps the start of each running subagent
in its buffer, so a restarted server knows of them.

`work wait` counts a worker with subagents at work as working.
`meter::runtime_prompt` asks for one session per independent part, which the
user sees, instead of subagents hidden in one session.

### MAIN does not retell a report

The worker's own words stand in MAIN's chat already, so a summary under them is
the same answer twice. `orchestra::main_prompt` lets a MAIN write only what the
report does not say, marked `[deck:note]`; otherwise its whole message is `[deck:nothing-to-add]`,
which Deck does not show (an older Deck shows the mark).

## Consequences

- Needs the updated deck-server. Reports made before the update get their
  run while the worker's results are kept (7 days after its close).
- The rules are pure and tested: `src/reports.ts`, `src/transcript.ts`,
  `server/crates/deck-agent/src/reports.rs`. The browser stand-in has the
  scene `?orchestra=reports`.
