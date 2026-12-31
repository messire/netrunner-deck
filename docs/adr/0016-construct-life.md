# ADR 0016: the life of a bot: ledger, holds, queue, migration

Status: draft, 2026-12-25 (issues #115 to #122; auto-switch #123 is in ADR 0007)

ADR 0013 made bots that run without a chat. They never end by themselves, forget why they did what they did after
200 runs, lose a call that ICE would ask about, and take one thing at a time.

## Decision

ADR 0013 stays: one engine in deck-server, one folder a bot, nothing written twice blindly, the kernel holds programs, more rights
need the user. Everything below is part of that engine and holds for every bot, whoever made it and with whatever prompt.
ADR 0007's "no task engine" stays for chats; a queue is something a *bot* may switch on. No new dependency.

Each part is a module with its own file in the bot's folder and its own share of the RPC, as `move_to` is today:
`life.rs` (`life.json`), `hold.rs` (`holds.json`), `queue.rs` (`tasks.json`), `ledger.rs`, `migrate.rs`. Files of their own, because an
older server drops unknown fields of `state.json` in silence but leaves unknown files alone.

### Contract 2

`contract: 1` is read and runs as before (one difference: what ICE asked about, and so refused, is now also kept as a hold). So does the version the migration makes of it, though it says `contract: 2`. `contract: 2` adds, all optional:

```json
"goal": "what is true when it did its work", "accept": ["how one sees that"], "effects": ["posts a review in acme/app"],
"life": { "kind": "until", "source": "github", "id": "acme/app#12", "condition": "merged and deployed",
          "deadline": "2027-01-31T18:00:00Z", "end": "archive" },
"work": { "done": ["python3", "done.py"] },
"queue": { "active": 3, "stall_s": 900, "task_max_s": 86400 }
```

* `life.kind`: `once`, `until`, `deadline`, `persistent` (the default). `deadline` may stand on `until` too: then time ends it *without success*.
* `life.end`: `stop` (stays listed), `archive` (leaves the list), `dispose` (moved to `constructs-archive/<id>`, `bot.json` last). Never a delete.
* `work.done` is a step like the others (`Step::Done`: secrets, walls, `problems`, trial).
* `effects`: in words, for a whole Claude Code, whose targets the engine cannot check; shown on the card.
* `list` and `node` say `features: ["life","ledger","holds","queue","migration"]`; clients go by it alone, a missing one is an empty list.
* Contract 2 fields in a contract 1 spec are refused. An `update` with a lower contract is refused; only `use` and `migration.undo` go back.

### Runs and who they are

* `Live.runs` holds any number of runs. Every run, whole Claude Code included, has a **run token** (random, in memory and on disk while it runs) in
  `DECK_CONSTRUCT_RUN`, together with the mark `sweep` knows. At start the server ends every process that bears a mark before it reads tasks (macOS: process group and start time, kept on disk).
* The token *identifies*, it does not protect. The ICE hook sends it with `cwd` and `session_id`; `work start` and `construct create` send it: the server records bot, task and run as the owner,
  depth counts from there, a pane made so is the bot's child, its asks are the bot's holds, and the bot's end waits for it. `construct create` from a bot always needs the user's consent, as `foreign` does. An ICE rule denies a nested
  `claude` that skips permissions inside a bot's run. ICE's lock after a deny holds for the token until the round ends.
* **Bots of before.** For a run of a contract 1 bot, and of a version the migration wrote, neither holds: it may start such a `claude`, and a denied call fails alone. What it starts in a session of its own also lives on after the round (until the server starts anew), as before.
  `versions/<n>/as-before`, an empty file, marks such a version (`store::as_before`): older servers do not look at it, copies have it, and a move carries it (`as_before` in `handover`). A version the user or an agent writes later is a new one.
* **Honest limit.** All clients of the user speak over one socket. An agent that wants to can reach it. So: no command and no relay for the user's own methods; a built-in ICE rule denies
  commands that name them, the socket, or the engine's files; on Linux the server refuses them to a peer (SO_PEERCRED) whose ancestors bear a run token or a pane id. A detached process with a cleaned environment gets past this. Every
  answer is in the ledger with its peer. This is a seat belt like ICE, not a wall.
* The last message of a whole run is parsed in one place: `[skip]`, `[failed] WHY`, `[done] {json}`, `[hold] QUESTION`, `[wait] WHAT; until ISO-TIME` (without a time: looked at again by the next check), else a result.
* A cut whole run (update, crash) is `interrupted`. We promise **one session at a time and no blind repeat**, not "never twice": the next session is told it was cut, gets the ledger, and looks at the target first; if it cannot tell, it asks.

### The end (`life.rs`)

Evidence comes from the source, twice. `work.done` gets `{life, cursor, config, now_ms}`, a whole Claude Code ends with `[done] JSON`:
`{"id": "...", "state": "done|open|cancelled|unknown", "version": "...", "proof": {...}, "children_open": n, "undelivered": n}`.

* Looked at after a successful round, at most every 10 minutes; the second look at least 5 minutes after the first, in a new session, same `id`, `state` and, from a program, `version` (Claude words that anew in every session, so a bot of his would never end). `life.json` keeps both, the time and the proof.
* Only `done`/`cancelled` with a proof and the spec's own `id` count. Error, no access, empty list, silence, another assignee: `unknown`, the bot goes on. Reopened or a new event in between: the first look is void.
* Never while events (unknown and failed ones too), tasks, holds, waits or children are open or a version waits for consent. `deadline` ends all the same, `expired`, and what was open is recorded as open.
* `once` ends after one round that did its work; `[skip]`, an empty check, a hold and a failure are none. It needs `backfill: true` or no `check`.
* Steps on disk, one idempotent step a tick, no client needed: `confirmed → draining` (no new starts; running ones are *not* stopped, they finish or reach their limit) `→ recorded` (ledger, fsynced) `→ released` (its own marked processes,
  schedule, temporary folders) `→ ended`. Order of files: ledger, `life.json`, `bot.json`; loading finishes what lies between. Nothing is released before `recorded`. Uncommitted work in a worktree of a child is kept and named.
* An ended bot has `desired: stopped`, `next_ms: null`, does not count among the 200, and is in `archive.list`. `restore` clears the looks and brings it back stopped, its rights and trial checked again.
* Outcomes: `succeeded`, `cancelled`, `expired`, `stopped_by_user`, `replaced`.

### The ledger (`ledger.rs`)

One append-only store a node, in the session's data folder beside `constructs/`: JSON lines in segments of 4 MB; a torn last line is dropped at open; the index is in memory. Record:
`{seq, op?, at_ms, kind, bot, bot_name, bot_version, task, run, worker, parent, thread, artifact, action, text, data, cost?}`; `kind`: `run`, `task`, `fact`, `hypothesis`, `attempt`, `decision`, `result`, `next`, `hold`, `end`, `postmortem`, `migration`.

* `op` names a step (`<bot>/end/recorded`); an append with a known `op` does nothing.
* It has a lock of its own and is never written while the engine's lock is held. `hold`, `end`, `result`, `next` are fsynced at once, the rest at most a second later. Empty checks are not recorded.
* Agents write with `deck-server construct note KIND TEXT [--way W --conditions C]`; bot, task and run come from the token. `attempt` needs both; the server refuses the third equal pair. A session that gives the same way another name is not caught.
* Secrets: known values of the bot's secrets and the shapes of tokens are cut before the write, in every string. Best effort: free text can still say something private; the folder is 0700.
* Growth: above `ledger_mb` (256) the oldest segments are rewritten with their open and final records only.
* Backup: 14 daily snapshots (ledger, bots without `data/` over 4 MB) with SHA-256 in `constructs-backup/`, or in the user's `backup_dir`. The default is the same disk: it covers a broken file or a failed update, not a lost disk. `ledger.verify` restores into a scratch folder and compares.
* `registry.json` beside it, written apart from the ledger: components, paths, configurations, names of secrets, how to restore. No account or key is needed for the store itself.
* Hand-over: result and `next` are in the ledger before a run's processes and temporary folders go, also on a hold; a start after a crash finishes it.
* Postmortem: an own job of lowest priority when the node is quiet: on an end without success, on `failed`, by command, or by `postmortem_every_days`. Claude without tools reads the ledger's extract. It needs no original session.

### Holds (`hold.rs`)

ICE answers a bot's call: allowed, **asks**, forbidden. "Asks" was refused and forgotten; now the server (1) allows it when an unused grant for exactly this call exists, else (2) keeps a hold and refuses, saying: held as H-7, do not
try another way, go on with what does not depend on it, end with `[hold H-7]`.

* Exactly: HMAC with a key of the node over the tool, the real path of `cwd`, and the fields that have effect (`command`, `run_in_background`; other tools: all but `description` and `timeout`). A call a secret had to be cut from cannot be granted: "pass the secret by variable or file".
  A file the command names may change meanwhile; the card says so. The continuation gets the exact call.
* A hold: `{id, bot, bot_version, revision, task, run, who, tool, call, cwd, digest, rule, risk, advice, consequence, thread, due, at_ms, state, seq}`. `risk` is the rule's; `advice` and `consequence` are the agent's own words, marked as such.
* The same digest again is the same hold. After a decline that digest, and the same rule on the same target, stay refused for that task. "By another tool" is caught as far as ICE's patterns see it.
* No answer: nothing happens, for ever. Answers `allow_once | decline | reply | later`, with `seq` and the bot's revision; a second one is `already_answered`. Allowing checks bot, version, rights and rule again, else `stale`.
* A grant is at most once: spent on disk before the call is let through. Spent and not known to have run: "may have run", asked again. Engine not there (update): the call is refused with "try again in a minute" and kept in a spool file.
* After an answer the task goes on once (an id on disk), also after a restart. A cancelled task withdraws its holds. Without a queue the round is the unit: the bot goes on, each round is told what is held, and after an answer exactly one extra round gets it.
* `[hold] QUESTION` is the bot's own question. `[wait]` is another state and never among decisions. A right the spec has is never asked again. Text from a source or channel is never a grant. With ICE off nothing is held; the panel says so.
* Chats are not touched: nothing here adds a question to a chat in BYPASS.

### The queue (`queue.rs`, `load.rs`)

`queue` makes the bot's events tasks (`priority`, `due`, `after`, `resource`, `claim`), each in a session of its own; an empty `check` calls no model. `trigger.every_s` is the reconciliation, 60 by default for a queue; `construct event` wakes it at once.

* At most `active` run; `held`, `waiting`, `paused` hold no slot. Order: priority, deadline, age; waiting raises priority. A freed slot is filled in the same tick.
* `claim` is node-wide: the second bot's task waits, is done with a pointer when the first succeeds, free when it fails. A `resource` has one holder.
* `starting` is on disk before a session starts. Found `starting` without a session: queued again. Found `running`: `interrupted` (above).
* Overload: nothing more starts. Linux `/proc/loadavg`, `/proc/meminfo`, `/proc/pressure/*`; macOS `getloadavg`, `vm_stat`; Windows `GlobalMemoryStatusEx`, `GetSystemTimes`. What cannot be read does not block, and `node` says so. Also the workers' and the account's limit. What a session splits up itself has no limit of the bot's, only the node's.
* `limits.timeout_s` does not end a task's session; `stall_s` without progress (stream, notes, processor time or output of its tree) starts a diagnosis: a tree that works is a long operation; one that does not is ended, recorded, tried another way. `task_max_s` becomes a hold, not a kill. No way left: a hold with what was tried.
* `check` beside a whole Claude Code is allowed with `queue` only, and is a right of its own over the check command, `config` and the package's digest: a change of any asks again. Events stand between marks as data. A stranger who can write to the source can try to steer a Claude that has all the user's tools; ICE stops only what its rules see. `authors` (allow list) is recommended and shown on the card.

* **What is limited is heavy work, not workers.** `work heavy -- CMD` waits for one of the machine's slots (one a four cores, at least one; `heavy` in `constructs.json`): files in
  the state folder, locked by the waiting process, so that the system frees them however it ends. Waiting it says so every 50 s, which the stall watch takes for work. It holds the slot and not what CMD leaves behind. The number of
  workers has no default limit any more: above 8 the node's overload decides, and the user's own number holds. Depth stays limited.
* **No waiting for a group.** `work wait --any` returns with the first that ends. The end of each worker below a run, once its result is final, is a `fact` in the ledger (op `<bot>/worker/<event>`), the task's `progress_ms` and `step`,
  and `queue.step_ms` in `list`, so that Deck asks for the tasks then and not by a clock of its own.
* **One critic, one re-check.** The session of a task is told `goal`, `accept` and `effects`; the critic goes by them, the re-check by the findings alone. This part is words: the server cannot see it.

### Confirming (`confirm.rs`, #223)

`work.verify` is allowed beside a whole Claude Code with a `queue` only (feature `confirm`): there an event has a key, so a task has one result. A round without a queue has none, and stays `said`.

* A session of the task is told a text made of bot and key, the same for every session of it, in words of Deck's own and apart from the event. The program has to give back the text *as it found it*, with the id of
  the record. An answer of Claude, an exit code or a start of the program proves nothing; `missing` too has to be said (`{"evidence": null}`).
* It is wanted only when the task goes through as done by what its session said. `confirm.json` is written before `state.json` drops the task, by key: a crash between the two makes no second one and loses none.
* A look is no round. One goes at a time on a node, in no slot of the queue, on the tick there is. Its tries are those of `retry`, 6 at most. It asks no model, changes no task and never starts one again.
* The word goes to the node (`Host::proved`), and again at each start for two days: what counts it takes it once (ADR 0019). Neither file holds content, a secret or an answer of the source.
* It looks with the version that did the work, and only while the present one grants the same rights and secrets; else `denied`. The end of a life waits 10 minutes for it, then it is `unclear`, and does not change the end.
* Not proven by it: that the work is good, nor who wrote the text. A session that is out to cheat can put it anywhere the program looks.

### Migration (`migrate.rs`)

`migration.json {version, state, bots}`. While the build's `MIGRATION` is above it, one order is worked through, by the server alone, before the first tick only the backup. Once per number, not per release; any contract 1 bot without an entry is taken, whenever it was made or moved in.

`backup → inventory → sort → prepare → try → switch → report`, resumable per bot.

* Inventory: bots, records that cannot be read (`unreadable`, never "none"), chats with `/loop`, workers and sessions, the user's own schedules of the system. Only bots are ever changed; for the rest the report says what the user may close.
* Sorting: `claude -p --permission-mode dontAsk --tools Read,Grep,Glob` with an explicit `--allowedTools` list of read-only connector tools by full name; no shell, no fetch. The guard is a second layer. It proposes class (`active|waiting|finished|permanent|duplicate|overlap|unclear`), purpose, ids and evidence; the server applies what it can prove.
* Applied: contract 2 with a life (rights equal or fewer); `finished` through the end above with its two looks; `duplicate` when source, action, targets, rights and schedule are the same (the elder by `created_ms`, then id, stays and takes over keys, events and holds). `overlap` is merged only when one bot's sources, targets, rights and schedule contain the other's; else both stay. `unclear` keeps its behaviour and is looked at daily.
* Never more rights, a delete, or a chat closed; a bot the user paused stays paused. Switching drains, checks the revision, keeps cursor, keys, events, holds.
* Undo per bot: version, spec, schedule and `desired` of before; cursor, events, keys, written ids and holds stay current. A merged duplicate gets its own cursor back with the winner's keys added.
* Across nodes: digests come with `nodes` through Deck as a hint only. The node that would end its copy asks the elder through the relay right before (`get`: active, same digest, a success since); no answer: nothing.
* `MIGRATION` is 1 since the acceptance of #122 passed; a later change of what bots are raises it.

### Going back to an older server

Stable offers an older release (ADR 0008). Before an *older* build is installed the server switches each migrated bot to its last contract 1 version with the current cursor and keys, and stops and names those without one. A binary put back by hand skips that: contract 2 bots stand still there as `broken` and go on when the new server returns; ended bots stay stopped.
An update asks the engine to drain first (no new starts, 60 s for running writes). On Windows an update is a restart: whole runs are `interrupted`, holds and grants survive.

### Moving between nodes

`leave` refuses while a bot ends, or has holds or tasks that the call's `features` (the target's) do not cover; `handover` carries life, tasks, holds and its open ledger records. Grants never travel: holds arrive to be asked anew. An old Deck sends no features and gets a readable refusal.

### Making one (#119)

`check` and `create` return `similar`: bots here with the same source, id or action; the instructions say extend first. The default request key is name, source and action, without the chat. An ended bot with that key is offered for `restore`.
Node: where the user said, else the only one that fits, else by the user's preference (`construct nodes --prefer`), online, data allowed there, least load; asked only when the data decides and is not known. An existing bot is never moved in silence. A trial never writes outside; for a whole Claude Code it runs nothing, so its first round is looked at.

### Deck (#121)

One list of decisions of every node, archive, and the migration's report in the CONSTRUCTS panel. Commands name node, bot, revision and `seq`; a node without contact is "unknown", not empty; a bot is found by node and id, never by position (#106); publishing is serialised (#110).
For released Decks: open holds count in `attention` and stand in `waiting` as "held: needs a newer Deck".

## RPC (`deck.construct.*`)

`list` adds `features`, `holds` (open), `archived` (count), `migration` (short), and per bot `life {spec, last_look, proof, ending}`, `next`, `queue {active, max, queued, held, waiting}`; every change of these moves `seq`.
`archive.list {query, before}`, `archive.restore {id, revision}`, `hold.list {state}`, `hold.answer {id, seq, revision, answer, text?, until_ms?}`, `task.list {id}`, `task.set {id, key, action: pause|resume|cancel|priority, value?}`,
`ledger.search {query, bot, task, run, kind, thread, artifact, action, from_ms, to_ms, before, after, limit}`, `ledger.bots`, `ledger.context`, `ledger.note`, `ledger.verify`, `backup.list`, `backup.now`, `backup.restore`, `postmortem {id}`, `migration.get`, `migration.undo {id}`.
The user's own, neither in the relay nor in the command line: `approve`, `hold.answer`, `migration.undo`.

## Shapes

What the text above left open, as the foundation has it. One of each answer: `src/fixtures/constructs-rpc.json`, held by a test on both sides.

* **Contract.** `node` and `list` go on saying `contract: 1`, which every node speaks, beside `contracts: [1, 2]` and `features`. A feature is named once its module works (`spec::FEATURES`); a bot whose `life`
  or `queue` this build does not do is kept and tried but not started (`unsupported`). `life.end` is `stop` when it is not said. `use` of an earlier version may go back to contract 1.
* **Rights.** A `check` beside a whole Claude Code is one right in words: folder, command, whose texts, and 12 characters of a SHA-256 over command, `config`, files and `authors`. `authors` is held by the engine: others' events are dropped,
  and refused by `event`.
* **Runs.** Id `<ms in hex>.<n>`, token 128 bits. Mark: `<folder of the bots>:<bot>:<run>:<token>;`, the same for every process of a run; a `deck.ask` has `...:ask:-:<random>;`, and what bears either is ended with the call, in whatever session it is (but for a round of a bot of before).
  `runs.json` holds whole Claude Codes only, `{open: [{bot, version, task, run, token, since_ms, pid?, born?}], cut: [{run, task, since_ms, at_ms, why}]}`: what a program did stands with its event. A session counts as cut when it ended without its last words after its first
  tool call (crash, pause, time, limit), in contract 1 too; the next one *of the same work* reads that in its system prompt, until one of them ends.
* **Files** of the parts (`life`, `holds`, `tasks`, `runs`, `postmortem`) are written when they change, before `state.json`; one that cannot be read makes the bot `broken`, never empty. `migration.json` stands beside the bots.
* **Last words.** A marker counts at the start of the message or of any line; the last one wins. `[skip]` is the whole message, `[failed]` its start, as before. `[done]` without JSON is `{"state": "unknown", "error"}`.
* **Owner.** A session of a run has the owner `bot:<id>` in the journal of ADR 0011 and is one deep; no signal goes to it. `deck.agent.list` gives `started_by_bot: {bot, version, task, run}` and leaves `started_by` empty.
  `deck.agent.admit` and `.adopt` take `run`, the token. A bot sees and closes with `work` only what it opened. Its sessions are open while they work, ask, are away, or owe a result.
  A bot a bot makes has `made_by: "bot:<id>"` and `parent {bot, version, task, run}`; when it wants nothing else, it waits for the user's yes "to run at all".
* **ICE.** `deck.guard.check` also takes `run`, `cwd`, `session_id`; `deck.guard.get` also gives `runs: [{bot, task, run, since_ms, reason}]`, locked until they end. Three rules more, all `deny`: `user-own` for everyone (a command that *sends* one of the user's methods; naming it, in a document or a `grep`, is nothing;
  a chat is refused but not locked), `nested-claude` and `bot-files` in a run only. For a bot of before, `nested-claude` does not hold and nothing locks; the hook also sends `bot`, so that this is known when the run is not.
  A session a bot opened is the user's chat once the user has written there: its questions are cards there, as in any chat, and so in what it opens from then on; a grant of the bot does not count. A message of a bot or an agent is not the user's. It stays the bot's child: the bot's end waits for it. The server's refusal on Linux is `users_own`; it also meets a Deck that was itself started inside a pane.
* **Ledger.** In `constructs-ledger/`, `000001.jsonl` and on; empty fields are left out, a text is cut at 16 KB, `data` over 64 KB is replaced by its size. `ledger.search` answers `{records, more}`, the newest first; `query`: all of its words, in any text of a record. `ledger.note {run | pane, kind, text, way?, conditions?, data?, thread?, artifact?, action?}` takes `fact`, `hypothesis`,
  `attempt`, `decision`, `result`, `next`; else `not_a_run`, `run_ended`, `same_attempt`. Cut are the values of every secret handed out since the server started. A run's result is on disk before its state says it is through.
* `hold.list` answers `{holds}` (open ones; `state`: that one, or `all`), `task.list` `{tasks: [{key, state, at_ms, what, until_ms, error}]}`, `archive.list` `{bots, more}`, `migration.get` the file and `of`, the build's number; `migration` in `list` is `{version, of, state, bots}` or null.

## Settled after the second review

Where this differs from the text above, this holds.

* **Continuation.** A session that goes on after an answer starts in the hold's `cwd` (with `--add-dir WORKSPACE` when that is another folder), so that the same call has the same digest. That folder gone: the hold is `stale`.
* **Children.** A child pane never gets the variable: the server knows its owner. A child is open while it works, asks, has a hold, is away or owes a result; idle with its result in the ledger it is not open, and `released` closes its pane and keeps the session's id. A child's ask is a hold of the bot, never a card in its own chat; after the answer the task's next session goes on.
* **Draining.** `task_max_s` raises a hold of kind `limit`; the session runs on and keeps its slot. While the bot drains, `task_max_s` counted from the later of the task's start and the start of draining ends it: `interrupted`, recorded as open.
* **`op`** is `<bot>/end/<n>/<step>`, `<bot>/run/<run>`, `<bot>/hold/<hold>/<seq>`, `<bot>/task/<key>/<attempt>/<state>`; `n` counts up with every `restore`. The module's file is the truth: what it holds and the ledger lacks is appended again at load.
* **Answers** name the hold's `seq` and the bot's `version`, not its revision, which every event raises.
* **`stop` is no end**: it changes `desired` and is a `decision` in the ledger. `start` of an ended bot is refused (`ended`). There is no outcome `stopped_by_user`. Kind `deadline` ends `succeeded` when nothing is open, else `expired`; `until` past its deadline is `expired`.
* **Evidence.** `until` needs `work.done` or a whole Claude Code. `done` counts only with `children_open` and `undelivered` both given and 0. A secret `check` has may go to `done` without a new consent. For a finished program bot without `done` the migration's read-only run gives both looks.
* **Folders.** Only bots lie in `constructs/`; its neighbours are `constructs-ledger/`, `-archive/`, `-backup/`, `-spool/`. `dispose` is one rename of the whole folder.
* **Events and tasks.** The event stays in `state.events`, on disk with the cursor; `tasks.json` holds what the queue adds, by key; an event without an entry is `queued`. `queue` needs `work.agent.workspace`; `trigger` is `interval` (60 when left out) or `cron`, and `construct event` works too.
  An event may carry `priority` 0 to 9 (9 first, 5 by default), `due` (ISO time, kept as `deadline_ms`; `due_ms` stays "not before"), `after` (keys of the same bot), `resource`, `claim`. Specs and texts carry ISO times, the RPC milliseconds.
* **Copies.** One is a folder `<UTC time>/` with the files as they are, `manifest.json` (size and SHA-256 of each) and `manifest.sha256`; an unchanged file is a hard link to the copy before, after its sum was checked. 14 daily ones and the last 5 made by hand or before a step (`backup::take`)
  are kept, and the last one that holds a bot now broken here. The user's `backup_dir` gets `constructs-<node>/`, so that nodes do not mix; when it is away there is no copy, and `backup.list` says so. `registry.json` lies in `constructs-backup/` and beside the copies. RPC: `backup.list {from?}`, `backup.now`, `ledger.verify {name?, from?}`, `backup.restore {name, id?, from?, confirm?}`.
* **The way back** works next to running bots; it does not refuse, for it never touches a bot that can be read. Only what is missing or unreadable comes back, and a bot that was deleted or moved away only by its name (`id`). What it replaces goes to `constructs-backup/replaced/`. A bot comes back stopped;
  what it takes up afterwards may have been written since the copy, so `verify` looks first, or the user is asked; unspent grants are void. From another node's copy it also needs its rights and trial anew. The ledger gets back what it lacks and loses nothing. With no server running the command does it itself and holds the folder's lock.
* **Context.** `ledger::context(engine, bot, task)`, RPC `ledger.context {id | run, task?}`: goal, facts, attempts, decisions, results and next step in at most 12 KB, between marks, as data. A session after a cut one gets it (contract 2).
* **Hand-over.** `[next] TEXT` as a line of the last words is the `next` record (contract 2). The result has the op `<bot>/run/<run>`; a session found open at the start without that record was cut.
* **Shrinking** keeps results, decisions, holds, ends, postmortems, the last `next` and all records of open work; the runs of a segment become one per bot with their sum. `ledger_mb` is a goal: open work is never dropped for it.
* **Postmortem.** `op` is `<bot>/postmortem/<cause>`; three tries a cause, each counted before Claude is asked, 20 a node and day, and each is one of the bot's `ai_per_day`. Of contract 1 bots only by command or `postmortem_every_days`. `postmortem {id, look?}` answers `{state: queued|running|nothing_new|none, new_records, error, postmortem}`. An `end` record says its outcome in `data.outcome`.
* **Settings of the node** in `<config>/constructs.json`: `ledger_mb`, `backup_dir`, `postmortem_every_days`, `prefer`.
* **Last words.** `[hold H-7]` names a hold there is and makes none. A run with an open hold of its own ends its task as `held`, whatever it says; its text is kept. In contract 1 only `[skip]`, `[failed]` and `[hold H-n]` mean something.
  As built: age counts as one step of priority every 30 minutes; interrupted tasks come first. A claim is held from the first session to the end of the task, also while it is held or waits, but not once no way is left;
  a resource only while a session runs. The tree of a session works when it used 1 % of a processor or wrote 100 bytes a minute since the last look (every 30 s; Claude Code's own process does not count). Without `check` time makes no task.
  Nothing starts from a load of 1.5 a core (Windows: 95 % busy), 8 % free memory or 40 % of the time waiting for the disk, until it is below 1.0 (80 %), above 15 % and below 20 %; `node` gives it as `load`. The eight short runs of a node do not count tasks.
* **Hold.** Ids `H-<n>` per bot. `hold.answer {id: BOT, hold, seq, version, answer, text?, until_ms?}`. `kind`: `call`, `question`, `limit`; `allow_once` is for `call` only; `limit` goes on meanwhile, what stands still because no way is left is a `question`. `state`: `open`, `later`, `allowed`, `spent`, `maybe_ran`, `declined`, `replied`, `withdrawn`, `stale`; `seq` rises with every change. `reply` allows nothing: the text goes to the next session. Errors: `already_answered`, `stale`, `not_found`.
  Neither `effects` nor the right to a whole Claude Code answers an ICE question; only a grant does.
  A hold also has `before` (the hold it asks again), `text` (the user's words) and `until_ms`; `list` has `ice` (is it on). `hold.list {state?, id?}`. `hold.note {hold, advice?, consequence?, thread?, run | pane}` is the agent's (`construct note hold H-7`).
  A decline holds for the task; without a queue for this version of the bot. An allowed call the told session did not make is `withdrawn` when that session ends. A call with a secret is refused and noted in the ledger, but no hold: nobody could allow what they cannot read.
* **Task.** `task.list` → `{tasks: [{key, title, state, priority, deadline_ms, after, resource, claim, holds, wait: {what, until_ms}, attempts, started_ms, progress_ms, sessions, result, error}]}`; `state`: `queued`, `starting`, `running`, `held`, `waiting`, `paused`, `interrupted`, `done`, `failed`, `cancelled`.
* **List.** `holds`: whole holds with `bot`. `attention` counts them too; a Deck that reads `holds` subtracts them. `next` is the text of the newest `next` record, until a later session of the same work ends without one. `ice` comes with `same` too: it is switched without a change of any bot. An ended bot has `life.ended {outcome, at_ms, reason, proof, end}` and `state: "stopped"`. `get`, `history`, `files` answer for archived ids too. Paged answers say `more`.
* **Migration.** The sorting run has `--setting-sources ""`, so that no allow rule, hook or plugin of the user holds; the allowed connector tools are a constant list in `migrate.rs`; a source that needs another is `unclear`.
  `migration.get` → `{version, of, state, bots: [{id, name, class, step, reason, evidence, before, after, open, undo}], others: [{kind, name, advice}], unreadable: [{what, why}]}`, `before`/`after` = `{contract, version, life, trigger, desired}`; `list.migration` = `{version, of, state, done, total}`.
  A `duplicate` ends only while the elder is active and its last round succeeded; across nodes only without open events, tasks and holds. Going back to an older server marks an entry `rolled_back` (taken again later), the user's undo `undone` (never again for that number). The Deck installer replaces the local deck-server too: it counts as "put back by hand".
  As built: a bot that waits for a consent or never passed a trial is `kept` until that changes; an `unclear` one is looked at daily. `until` is given only to a whole Claude Code whose own text holds the id, with source and condition from word lists of `migrate.rs`: no word of Claude or of a source gets into a spec.
  `try` runs nothing of the bot; it compares rights, files and spec, and looks whether a whole Claude Code starts. A duplicate waits up to an hour for a good round of the elder, counted from when that one is through itself, else both stay; a life the migration gave one of them is no difference. A bot is held back at most a minute at a time for the end of its round, and never while another one is looked at. On another node only bots without `workspace` and `permissions.read` count as the same: a folder there is another one.
  `update.back` is asked by the updater before a build that reads less is put in place (`bot_contract` of its manifest, none: 1); `DECK_TEST_MIGRATION` sets the number in a debug build.
* **Two stages** (`first.rs`, #228). `work.agent.first {prompt, model, unsure}` is one field, not a list: at most one call without tools before the main stage, so there is no cycle to look for and no engine for scenarios. The answer is one JSON object `{route, result}`, read strictly (a code fence around it is let through); anything else is `unsure`, never a second question.
  The event keeps `first {route, result, why, model, version, matters, data (digest), run, cost, calls, stopped, begun}`, on disk before anything follows. It holds while version and content are the same, or once the main stage has begun or the rule stopped it. `cost` and `calls` are what no run of the history has yet; the history is asked by the run's id, as a crash may come between the two files.
  A queued task that had sessions before its bot got a first stage is not asked about. `gains` does not know the field: it takes no right and gives none. An older server refuses the bot, as `AgentStep` takes no unknown field.
* **Advice** (`used.rs`, `advise.rs`, `compare.rs`, `stand_in.rs`, #229). `used.json` has names and counts of one version, at most 200, from `Sign::Used` and `Sign::Init`; a trial and a comparison add nothing. `advise {id}` is pure and
  asks no model; its `id` is a digest of the version and what is advised, so a no (`{draft, declined}`) holds until that changes, and `revision` in `from` is what `update` takes. `compare {id, draft, spec, examples}` gives the plan, with `confirm` it runs:
  examples only, `act` never, a fifth of `ai_per_day` is left alone, calls are `service` in TELEMETRY. A whole Claude Code starts by `Host::compare`: `dontAsk`, only tools that read, `disableAllHooks`, `disableSkillShellExecution`, strict servers, each
  `deck-server construct-stand-in FILE NAME`; `init` is checked against that before it works. What needs more is refused, not half compared. `compare.json` (the last one, at most 256 KB, without secrets) goes into no copy.
  `confirm` and `declined` are the user's own, as `approve` is; there is no way to apply a draft but `update` and a trial, and none back but `use`.
* **The same bot** is one function, `spec::identity`: SHA-256 over canonical JSON of `life.source`, `life.id`, `permissions.actions`, `effects`, `config`, `workspace`, prompt. The default request key is the lower-case name plus this. `similar`: same source and id, or same action, or same identity. A duplicate also has equal rights, trigger and package. `node` gives `bots: [{id, created_ms, ended, digest, marks}]`.
  `marks` are short hashes of what `similar` goes by: another node sees that two are alike, not what they say. `construct nodes DIR` asks every node for them through the relay (8 s; else as Deck told them last, and `not_checked` says so), names `similar` per node, and `choice` is the node that has the same bot (the eldest) or a similar one; `otherwise` is the choice without it.
* **Relay** also allows `archive.list`, `archive.restore`, `hold.list`, `task.list`, `task.set`, `ledger.search`, `ledger.bots`, `ledger.context`, `ledger.verify`, `backup.list`, `postmortem`, `migration.get`.
* **Instructions.** `docs/constructs.md` is the only text of the rules; MAIN's prompt, `newConstructText` and `construct help` point to it or print it. `create` with contract 2 and no `life` is refused with the choice: one-off = a worker or `once`; until a result = `until`; for a time = `deadline`; standing duty = `persistent`. It also has the section on updating: versions, backup, going back.
  As built (`place.rs`): MAIN's prompt and `newConstructText` hold no rule of their own on this, only "one worker, the wish word for word, `construct help` decides". Contract 1 keeps its old request key (chat and name).
  Without a key named by hand, a bot of contract 2 with the name of one that lives here is refused (`exists`): the same wish in other words would be a copy. `similar` also goes by the same effect, config or name. `check` also gives `unsaid`;
  `get` says `unproven` while no round of this version of a whole Claude Code did something. `construct nodes [DIR]` orders the nodes and gives `choice {node, here, why, data}`; `data` is the user's word on a node, which an agent reads, no program.
