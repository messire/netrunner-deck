# ADR 0016: the life of a bot: ledger, holds, queue, migration

Status: draft, 2026-12-25 (issues #115 to #122; auto-switch #123 is in ADR 0007)

ADR 0013 made bots that run without a chat. They never end by themselves, forget why they did
what they did after 200 runs, lose a call that ICE would ask about, and take one thing at a time.

## Decision

ADR 0013 stays: one engine in deck-server, one folder a bot, nothing twice, the kernel holds programs,
more rights need the user. Everything below is part of that engine and holds for every bot, whoever
made it and with whatever prompt. ADR 0007's "no task engine" stays for chats; a queue is something a *bot* may switch on.

### Contract 2

`contract: 1` is still read and runs exactly as before. `contract: 2` adds, all optional:

```json
"goal": "what is true when it did its work", "accept": ["how one sees that"],
"life": { "kind": "until", "source": "github", "id": "acme/app#12", "condition": "merged and deployed",
          "deadline": "2027-01-31T18:00:00Z", "end": "archive" },
"work": { "done": ["python3", "done.py"] },
"queue": { "active": 3, "reconcile_s": 60, "stall_s": 900 }
```

* `life.kind`: `once` (one successful round of its work ends it), `until` (its condition holds), `deadline` (the time came),
  `persistent` (never by itself). Absent = `persistent`. `deadline` may also stand on `until`: then the time ends it *without success*.
* `life.end`: `stop` (stays listed, stopped), `archive` (leaves the active list), `dispose` (archive, and the package
  and data folder are packed away). Never a delete: `delete --confirm` stays the user's alone.
* A node's `node` and `list` say `contract: 2` and `features: ["life","ledger","holds","queue","migration"]`. Deck and
  agents offer only what `features` names. A field of contract 2 in a contract 1 spec is refused.

### The end (`life.rs`)

`until` needs evidence, from the source, twice:

* with programs: `work.done` gets `{life, cursor, config, now_ms}` and prints `{"state": "done|open|cancelled|unknown",
  "version": "...", "proof": {...}, "children_open": n, "undelivered": n}`;
* a whole Claude Code ends its round with `[done] {the same JSON}`.

Only `done` or `cancelled` with a `proof`, an `id` that is the spec's, no open child, no undelivered message counts, and only when
a **second**, later look of its own (a new session) says the same `version`. Anything else (error, no access, empty list, silence, another
assignee, an open hold) is `unknown`: the bot goes on. A task that reopened before the end clears the first look; after the end `restore` brings the bot back.
Outcomes: `succeeded`, `cancelled`, `expired`, `stopped_by_user`, `replaced`.

The end is a state machine on disk (`state.ending`), one idempotent step a tick, no client needed:
`claimed → confirmed → draining` (no new starts; a write finishes, children deliver) `→ recorded` (outcome, open obligations and
artifacts are in the ledger, fsynced) `→ released` (its own process trees, by their marks; its schedule) `→ ended`. A step that cannot be written is tried again and nothing
is released before `recorded`. Files outside the bot's own folder are never touched; uncommitted work found in a folder a run made is kept and named.
`meta.ended = {at_ms, outcome, reason, proof, end}`; such bots are in `list.archive`, not in `list.bots`.

### The ledger (`ledger.rs`)

One append-only store a node, `ledger/` beside `constructs/`: JSON lines in segments (`000001.jsonl`, 4 MB), each record fsynced, a torn last line dropped
at open. No database: no new dependency, readable without Deck, and an index in memory is enough for one node. Records:

`{seq, at_ms, kind, bot, bot_name, bot_version, task, run, worker, parent, thread, artifact, action, text, data}`; `kind`: `bot`, `run`, `task`, `event`, `fact`,
`hypothesis`, `attempt`, `decision`, `blocked`, `result`, `external`, `hold`, `answer`, `handover`, `next`, `end`, `postmortem`, `migration`.

* **Secrets never enter**: known values of the bot's secrets and the usual shapes of tokens are cut out before the write, in every string.
* **Growth**: sealed segments are compressed away oldest first above `ledger_mb` (256) only when nothing open refers to them; then their `task`, `result`, `end`, `hold` records are kept in a summary segment.
* **Backup**: every sealed segment and a daily snapshot of `bot.json`/`state.json`/specs go to `<config>/bots-backup/` with SHA-256; `ledger.verify` restores into a scratch folder and compares.
* **Registry**: `<config>/bots-registry.json`, written apart from the ledger: components, paths, configurations, names of secrets (never values), and how to restore.
* **Hand-over**: a run's end = result + `next` step in the ledger, then its processes and temporary folders go, also on a hold. If the server died in between, the next start finishes it.
* **Postmortem**: a queued job of its own, lowest priority, when the node is quiet: on an end that was no success, on `failed`, by command. Claude without tools reads the ledger's extract.

### Holds (`hold.rs`)

ICE has three answers for a bot's run: allowed, **asks**, forbidden. Until now "asks" was refused and forgotten. Now the guard hook tells the server
which run asks (an unguessable run token in the environment, inherited by every child), and the server

1. allows it when an unused grant for *exactly* this call exists: the grant is spent in that moment, on disk first;
2. else keeps a hold and refuses the call, saying: held as H-7, do not try another way, go on with what does not depend on it, end with `[hold H-7]`.

A hold: `{id, bot, bot_version, task, run, node, who, tool, input (secrets cut), digest, rule, risk, advice, at_ms, state, seq}`. `digest` = SHA-256 over tool and canonical input (uncut).
The same digest asked again is the same hold. A forbidden or declined digest or rule stays refused for that task by any tool ICE's rules see. No answer = nothing happens, for ever.
Answers (`deck.construct.hold.answer {id, seq, answer: allow_once|decline|reply|later, text?}`): only from Deck, never by an agent or the relay; `seq` must be the current one;
a second answer is `already_answered`. Allowing checks again that the bot, its version, its rights and the rule are what they were, else the hold is `stale`.
After an answer the task continues once (its continuation is a record with an id), also after a restart. A cancelled task withdraws its holds.
A bot asks a question of its own the same way: `[hold] QUESTION` as the last message. Waiting for something outside (`[wait] WHAT, until WHEN`) is a different state and never listed among decisions.
What is already granted by the spec's rights is never asked again. Text that came from a source or channel is never a grant.

### The queue (`queue.rs`, `load.rs`)

`queue` makes the bot's events tasks: each has `priority`, `due`, `after` (keys), `resource`, `claim` (the task's global id). A task runs in a session of its own (`work.agent`, whole Claude Code allowed), so an empty `check` calls no model.
At most `active` run at once; `held`, `waiting` and `paused` tasks hold no slot. Order: priority, then deadline, then age, where waiting raises priority.
A claim is node-wide: two bots with the same `claim` do not both run it. One `resource` has one holder. `starting` is on disk before a session starts; after a restart a task without a living session is queued again with its ledger, never twice.
The node starts nothing more when it is overloaded (load over the CPUs, less than 10% or 1 GB of memory free, workers' limit, account limit). What a session splits up itself is not limited by the bot.
`stall_s` without progress (stream events, ledger notes, processor time or output of its process tree) starts a diagnosis: a tree that works is a long operation and goes on; one that does not is ended, recorded, and tried
another way. The same way under the same conditions at most twice; when a session says it knows no other way, the task is a hold with what was tried.

`check` beside a whole Claude Code is allowed only with `queue`; "Claude Code with every tool, on what SOURCE says" is a right of its own that the user allows on the card.

### Migration (`migrate.rs`)

`migration.json {version, state, bots: {...}}` beside the ledger. When the server's `MIGRATION` number is above it, one order is kept and worked through without any client, once per number, not per release:

`backup → inventory → sort → prepare → try → switch → report`, resumable per bot. Inventory = bots, broken records (never "none"), chats with `/loop`. Sorting is done by a built-in read-only Claude run
(the guard refuses every tool that is not known to read, whatever ICE is set to), which gives per bot a class (`active|waiting|finished|permanent|duplicate|overlap|unclear`), its purpose, ids and evidence. The server applies it only as far as it can prove it:
contract 2 with a life, `finished` through the end above with its two looks, `duplicate` only when source, action, targets, rights and schedule are the same. Everything else keeps its behaviour and is looked at again later.
Never more rights, never a delete, never a chat closed; a bot the user paused stays paused. Handing over uses the drain of the end and keeps cursor, keys of what is done, open events and holds.
Rollback per bot: `migration.undo {id}` puts the version, state and schedule of the backup back, keeping keys done since. Other nodes: Deck passes each node's digest of its bots with `nodes`; a duplicate across nodes is ended only on the node that is not the elder's, and only while the elder is known to run.

### Deck

One list of decisions of every node, an archive, and the migration's report, in the CONSTRUCTS panel, from `list`: `holds`, `archive`, `migration`, and per bot `life`, `ending`, `next`, `queue`.

## RPC (`deck.construct.*`)

`list` adds `features`, `holds: Hold[]` (open), `archive: Ended[]` (newest 50), `migration` (short); per bot `life`, `ending`, `next`, `queue: {active, max, queued, held, waiting}`.
`archive.list {query, before}`, `archive.restore {id, revision}`, `hold.list {state}`, `hold.answer`, `task.list {id}`, `task.set {id, key, action: pause|resume|cancel|priority}`,
`ledger.search {query, bot, task, kind, from_ms, to_ms, before, limit}`, `ledger.verify`, `postmortem {id}`, `migration.get`, `migration.undo {id}`, `migration.run` (looks again at what was unclear).
`hold.answer`, `approve`, `migration.undo` are the user's: not in the relay and not in the command line.
