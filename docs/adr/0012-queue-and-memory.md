# ADR 0012: The server's queue and Deck's memory

Status: accepted, 2026-12-09 (OR-06 on branch `agent-runtime`)

## Queue

The queue is opt-in. A task the user starts by hand starts at once if the
limits below allow it, and is refused otherwise (the user may queue it). A
task the user puts in the queue (`deck.orch.queue.enqueue`) is started by
Deck when the limits allow, in order of priority and wait.

* Order. Each waiting job scores `priority × aging_ms + its age`. A low
  priority job therefore overtakes any newer high priority job once it has
  waited `aging_ms` per step of priority (10 minutes by default), so no job
  waits forever.
* Limits. One running turn per session (always). Per workspace folder
  (1 by default: concurrent edits of one folder are not isolated), per
  subscription account (2) and per server (3). Tasks the user started by
  hand and workflow roles count against the same limits; a workflow role
  that has no room stays queued and its driver starts it when there is.
* Dependencies. A job may wait for other jobs; it starts only after each
  of them ended `done`, and is skipped (with the reason) when one did not.
* Subscription. The queue reads the billing state of each job's session
  before every start. A reached limit holds every job of that account; a
  mode that is not the subscription, an unknown mode or another account
  holds that session's jobs. A held job keeps its place; nothing is moved
  to another account. A started job whose task stops on the limit goes
  back to waiting and is started again (its next turn) only when the same
  account is ready again.
* Durability. The queue is a journal. A start is written as an intent,
  then the task is started, then its outcome. After a restart an open
  intent is settled from the task engine's own record (a task that left
  `queued` was started) and is never started twice. A started job whose
  task is back in `queued` (the send never reached the session) waits
  again.
* Back-pressure. At most 100 unfinished jobs; one job per task. A start the
  engine refuses (the session is busy with the user's own turn, say) is
  not tried again for 15 s, doubling up to 5 minutes; such a try does not
  change the job's version, so the user's cancel is not refused for it.
* Billing is read only for the sessions of jobs that could start now, once
  per session per pass (each read runs the agent's `auth status`). A
  session found held is not read again for 15 s, doubling up to 5 minutes.
  A start that did not reach the session (the engine put the task back in
  `queued`) rests the same way.
* One gate. A start by the queue and a start of a workflow's role are
  decided and made one at a time, so both see each other's starts against
  the workspace and account limits.
* Cancel. Cancelling a job cancels its task and its tool calls; jobs that
  depend on it are skipped. A failed job ends only its dependents.

## Memory

Deck's memory is short records the user keeps, separate from any agent's
context. Nothing from it is sent to an agent unless a task's agent asks
through the `deck_memory_search` tool, which the user grants per task.

* Scopes. Account (every folder of the subscription account), project (one
  workspace folder) and task. A search sees the account's records, the
  task's folder and the task itself: never another account's, folder's or
  task's records.
* Trust. Only the user writes rules and facts. An agent writes notes
  (`deck_memory_note`), always unverified, naming the task that wrote
  them. A search returns verified records first and marks each one, and
  says that unverified notes are hints. The user may confirm a note (it
  becomes a fact or a rule), revise any record by version, or delete it. An agent
  cannot revise, confirm or delete.
* Provenance. Every record has its id, scope, kind, origin, version and
  times, and an optional expiry after which a search no longer returns it.
* Bounds. 2000 bytes per record, 8 tags, 2000 records per account (of them
  at most 50 notes of one task's agent); a
  search returns at most 20 records and 8000 bytes, with the number left
  out. Matching is plain word matching: no model, no embedding service.
* Secrets. Text or tags that look like a credential are refused.
* Storage. The journal keeps each record's digest and length, not its text;
  the text is one file per record. A delete erases that file. A text file
  changed outside Deck no longer matches its digest and is never returned.
  The call journal keeps only the length of a query or a note.

## Limits

* The queue's workspace limit is the only isolation between parallel tasks
  in one folder; different folders are not isolated from each other at the
  OS level (ADR 0010 says what checks may run).
* The account limit is Deck's own cap. The service decides the real limit;
  the queue only stops starting turns once the service reported it.
* Deck's local API trusts the OS user. An agent's shell runs as that user
  and could call it directly (add a rule, change the queue) rather than
  through the note-only tool: the trust split between the user's records
  and an agent's notes holds against what the agent is given, not against
  an agent that deliberately goes around Deck. Use a separate OS account or
  OS isolation where that matters.
* Records stay readable in the server's data folder to anyone with access
  to the user's files; they are not encrypted.
