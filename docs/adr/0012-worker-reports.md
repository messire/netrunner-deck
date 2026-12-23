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

### Methods

| Method | Does |
| --- | --- |
| `deck.agent.reports {events}` | per event: run, title, `open` / `closed` / `offline`, restorable, pane, text, answers |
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

### MAIN does not retell a report

The worker's own words stand in MAIN's chat already, so a summary under them is
the same answer twice. `orchestra::main_prompt` lets a MAIN write only what the
report does not say; otherwise its whole message is `[deck:nothing-to-add]`,
which Deck does not show (an older Deck shows the mark).

## Consequences

- Needs the updated deck-server. Reports made before the update get their
  run while the worker's results are kept (7 days after its close).
- The rules are pure and tested: `src/reports.ts`, `src/transcript.ts`,
  `server/crates/deck-agent/src/reports.rs`. The browser stand-in has the
  scene `?orchestra=reports`.
