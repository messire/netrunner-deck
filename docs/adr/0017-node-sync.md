# ADR 0017: one stream per node, a compact state, two lanes

Status: accepted, 2026-12-28, not yet implemented (issues #147 to #152). Amends ADR 0002 (one bridge per machine) and ADR 0003 (a stream per pane).

## What went wrong

Measured on a live node with 127 chats (preview.16, SSH over a VPN, 190 ms RTT, about 1% loss, about 100 KB/s):

* Deck opened `deck.agent.subscribe` for every headless pane at each start, without a cursor (it lives in the watch and dies with the process). The
  server replayed every pane's `Backlog`: 55.8 MB, of it 43 MB `system/commands_changed` (kept until the next `result`, never replaced by the newer
  one, and not read by Deck at all) and 10 MB `initialize` answers (the same lists of commands and models once per pane).
* All of it went through one SSH process, one TCP stream, one mutex around stdout, line by line whatever its size. `ping` and `deck.transcript.read`
  waited behind it past their 15 s. A call that timed out kept its slot, and its answer still travelled.
* Restarting Deck started the 56 MB again.
* `transcript_cache` holds one global lock over the network read, and asks for up to 4 MB in one line when its copy is behind.
* Beside that, Deck asks every 15 s for the whole tree and `deck.agent.list` and every 10 s for the mtimes of every transcript: small at 100 chats,
  more than the whole channel at some thousands.

## Kinds of data

| Kind | Examples | Rule |
|---|---|---|
| State | status, session, model, mode, open requests (HOLD), last answer's id, last error, host, tree | only the newest counts; replaced, never queued |
| Deltas | text being written, thinking, sub-agent progress | only for the chat on screen; may be replaced by a snapshot |
| History | transcript: every answer and every decision, by id | the durable source; pages on demand, newest first |
| Directories | slash commands, models | by content hash, fetched once when needed |
| Telemetry | meters, last activity | with the chat on screen, or on demand |

**There is no journal of facts.** "An answer was given" is state too: the record names the newest answer by an id that is also in the transcript. A
client compares it with the id it told the user last. What lies between the two (several answers while Deck was closed) is read from the transcript by
`deck.agent.replies`. So nothing depends on how long a buffer lasts. A request is state while it is open, and its record carries it; when it is closed,
its outcome is in the transcript (the tool's result).

## The node stream (`deck.agent.node`)

One long request per Deck and server:

    {"protocol":1, "epoch":E?, "cursor":N?, "digest":["<bucket hash>", … 256]?}

Head: `{protocol, node_id, epoch, ops, mode: "delta"|"reconcile"|"snapshot", features:[…]}`. The method has the `deck.agent.` prefix on purpose: an older
deck-server answers `unknown_method` for those and `invalid_request` for any other name. Both, and `invalid_request` with "unknown variant" (a stock
Herdr), mean "not here".

* `node_id`: random, kept beside the server's socket (as the orchestra journal is: one machine may run several named sessions, whose pane ids repeat).
* `epoch`: random per server process. A cursor means something only within it.
* **One counter, `rev`, for the node.** Every change of a record takes the next one. A record keeps only its newest `rev`; there is no queue of states.
  This is not any pane's `seq`. An event that changes nothing in the record (each token of an answer) takes none.

Then batches of at most 32 KB (one larger record goes alone), `deck.node.live` when Deck has everything up to that `rev`, and a heartbeat every 15 s:

    {"event":"deck.node.batch","data":{"to":R, "items":[{"rev","kind":"agent|pane|tab|workspace|focus","id","h","set":{…}} | {"rev","kind","id","gone":true}], "more":true?}}

`more` says that the change of the tree goes on in the next batch: Deck applies the tree after the last one. `rev` is compared only within one epoch.

*Delta* (same epoch, cursor not below the floor of removals): records with `rev` > cursor, in `rev` order; `to` is committed with each batch. A cursor R
means: Deck has every record with `rev` ≤ R, or it was replaced by one with a higher `rev`, which will still come.

*Reconcile* (another epoch or an old cursor, with a digest). `h` is made by the server and opaque to Deck: 2 hex digits that say the bucket (from the
id) and 14 over kind, id and content (two records that say the same must not cancel each other out). A bucket's hash is the XOR of its records' `h`; so an older Deck that does not know a new field still agrees. The server
notes R0 and sends, for the buckets that differ, the records in this order: agents with an open request, then the tree, then the other agents; with each
bucket's full list of ids, made when it is sent, at the end of its kind (`{"bucket","kind","ids":[…]}`). Then what changed after R0, then `live`. A
request that opens meanwhile does not wait for the end: its record goes between two batches. **`epoch` and cursor are
committed only at `live`.** When the link breaks before, the records received stay (each is right by itself, and the next digest counts them) and the
next connection reconciles the rest. *Snapshot*: the same without a digest, all buckets.

*What a missing record means.* Deck drops a record on `gone`, or when a reconcile's list of ids does not name it — except an agent whose pane is still
there: after a server's restart its host has yet to come back (it retries every second), so the record stays, marked `away`, its requests cannot be
answered, and nothing is told of it. If the pane's `agent_session` is another session by now, the record goes. A server that has just started waits with the agents'
part until the hosts of its panes are back, at most 5 s: else every bucket would differ and everything be sent again. The requests that
are known and the tree do not wait.

*Before `live`*, in every mode, the publisher (below) has made one full pass that began after this subscription: nobody may have been subscribed while panes
came and went.

*No race.* A subscriber is only a position in `rev`. Its thread takes the node lock, copies `Arc`s of the next records up to one batch, releases,
serialises, writes, moves on, and waits on a condition variable when there is nothing. The set is ordered by `rev`, so a step costs what it sends and not
the number of agents. A slow client holds no queue: it gets newer states and skips the ones in between.

*Locks.* registry → orchestra store → node. Under the node lock is a map only; nothing is serialised, hashed or written under it or the registry.

*Writing.* `deck.agent.node` and `deck.agent.chat` have no write deadline (every other connection keeps its 5 s): a peer that reads slowly is what flow control makes on purpose.
Whether the peer is there is known from its closing and the heartbeat; the only thing it can hold is its own thread.

### The agent record

    {pane, session, connected, status, model, mode, host:{state,detail}, auth:{id}?, main, started_by, started_by_bot, failed,
     asks:[…], notes:[{kind,text}…≤3], dirs:{commands,models}, last_reply:{id,at}?, failed_turn:{id}?}

Everything in it survives a restart of the server and a replay by the host, so an equal chat gives an equal `h` (`last_reply.at` is not part of `h`). There is no `epoch`, `seq`, counter or
clock of our own in it. How each is kept:

* `status` … `asks` are folded by `Tracker` (one set of rules on the server; `src/agent.ts` keeps the live chat's), checked against the same fixtures.
* `last_reply.id` is the `message.id` of the newest assistant message of the main conversation with text and no tool call; one function decides it for the
  live events and for the transcript. A turn without one leaves it as it was. The host puts it on the `result` it passes on (`deck_reply:{id,at}`), and
  `Backlog` keeps the newest `result`. With an older host, or after a session was resumed in a new one, the server reads the end of the transcript once,
  outside every lock, a few at a time. A record without `last_reply` means "not known yet".
* `failed_turn.id`: the `uuid` of the `result` of a turn that failed; gone with the next turn.
* `notes`: only those `Backlog` keeps: the newest error is pinned until the next turn starts. Lines of `stderr` are part of the live chat.
* `auth.id`: host epoch and seq of the event that said the login is refused. A finished sign-in marks that id as dealt with, another id brings the card back.
* An ask carries its input up to 16 KB; a longer one says `more: true`, and `deck.agent.ask {pane_id, request_id}` gives the whole.

An ask is in the record exactly while it is open. A closed one cannot come back: the record with it was replaced, and a host's replay is applied by `seq`.
Deck answers only an ask of a **live** record whose input it has. The reply to `respond` has the `rev` of the record without the ask; Deck hides the card until it gets there.

Pane ids are reused: a record belongs to `(pane, session)` and a new host replaces it whole. `gone` is kept for the newest 4096 closed panes; then the
floor rises and older cursors reconcile.

### The tree

The app thread owns it. A publisher thread, which works only while somebody is subscribed, gives the node map what differs. An event about one pane (its
status, title, agent) updates that pane's record alone; one about the layout (created, closed, moved, renamed) asks for a full pass, at most once a second.
A full pass also runs every 15 s to be safe, and less often when it is slow: it takes at most a hundredth of the app thread's time (the pass
before `live` and the one after a layout event are not held back by this).

Records have the fields of `workspace.list`, `tab.list` and `pane.list`; the pane's also those that only `agent.list` has and Deck reads (`name` and what
`tree.ts` uses), and tabs and panes have `pos`, their place in the reply: the order is not in any other field. `revision`, `scroll`, `state_change_seq` and
`completion_seq` change by themselves and are left out. What is focused (workspace, tab, each tab's pane) is one small record, `kind:"focus"`, outside the digest
and always sent before `live`.

On such a node Deck's 15 s poll of the tree and `deck.agent.list` ends, and `events.subscribe` asks only for `pane.output_changed` and focus. Stock Herdr
and older servers keep the poll: they have nothing else. Online/offline is the state of the two lanes and the heartbeat.

Deck shows a tree only whole: a reconcile's tree is applied at once when its part ends. The defaults for new chats (`chatDefaults.ts`) look only at panes
that come within one server epoch and after `live`; a snapshot, a reconcile or the stored copy never makes a pane "new".

### Notifications

Deck keeps `told` per session: the ids of the last answer, of the last failed turn and of the open asks the user was told of, stored after the webview has said that it told them
(a crash in between tells again, never less). An answer is told when its id is another one **and** its `at` is later than the told one's. `told` is a small
file of its own with its own version: it stays when the copy is dropped. Only a node without that file is new, and tells nothing old; a
session that a known node's file does not name is new and is told. A Deck that does not
own the copy reads `told` and does not write it. After an absence there is one notification for all.
Whose business it is comes from the record, as today: a worker's finished turn is its owner's, its question goes to the lead chat, a closed pane is
nobody's. Main, orchestration, Slack and constructs work on the server from the registry and do not depend on any of this.

## The chat on screen (`deck.agent.chat`)

One more stream, for the pane shown: `{pane_id, epoch?, after_seq?}` → a snapshot with its host `epoch` and `seq`, then the events after it that the chat
draws, stripped to what it draws (no tool inputs, pictures, thinking text or directories). Its queue is bounded (256 KB); on overflow it is dropped and a
new snapshot sent. History comes from the transcript: Deck opens the stream first, then reads the page; what the page already has is dropped by message id,
so nothing falls between them.

Where each field of today's `AgentLive` comes from:

| Field | Source | Used by |
|---|---|---|
| connected, busy, asks, sessionId, model, permissionMode, host, authRequired | record | sidebar, crew asks, notifications, chat |
| models | record → directory | chat's picker, PREFERENCES (all chats) |
| commands | record → directory, fetched when the chat opens | chat |
| streaming, thinking, tasks, echo, meter (context window, 5-hour use), all notes | chat stream | chat |
| epoch, seq | chat stream | resume of that stream only |
| linkError | Deck: the lane's state | chat, sidebar |

`deck.agent.dir {hash}` gives a directory. The record has only the hash, so no directory ever stands before a record in the stream.

`deck.agent.subscribe` stays for older Decks and for plugins (docs/plugins.md). Its replay gets small because `Backlog` (host and server) now keeps only
the newest `commands_changed`, as it does `init`.

## Pages of history (`deck.transcript.page`)

`{session_id, before?|after?, max}` → whole lines with their own offsets, at most `max` (256 KB) on the wire. A string over 32 KB (pasted picture, tool
output) is replaced by `{deck_elided:{offset, bytes, kind}}`; `deck.transcript.part` gives it when it is looked at. The first page is P1, older ones P3.
The cache locks per session and never over a network read, and keeps lines with offsets. `deck.agent.replies {sessions:[{session, after}]}` lists the
answers after an id: `{id, at}` each, no text; when the id is not found (rewound, another session), only the newest.

## Two lanes

ADR 0002's "one bridge per machine" becomes **two for a remote machine, never more, whatever the number of chats**:

* `talk`: P0 ping, interrupt, answers to HOLD (chats' and bots'); P1 send, first page, asks, directories of the chat, everything a person started.
* `feed`: P2 node and chat streams, output events, `deck.construct.list` (it already sends only what is new); P3 older pages, attachments, replies,
  account polls; P4 archives.

`talk` is what Deck has today, with the user's whole SSH configuration, shared master connection included (some can sign in only that way). `feed` adds
`ControlMaster=no` and `ControlPath=none`: otherwise both could end in one TCP stream and nothing would be gained. When `feed` alone cannot sign in, its
channels go through `talk` with the same limits below, and the server's card says so. Host key checking stays. This machine keeps its one bridge.

A second TCP stream alone is not enough (the narrow link has one queue, and what `ssh` has taken cannot be taken back), so what is on its way is limited,
in both directions and by the same rules:

* Bridge hello `{"bridge":1,"flow":1}`. Deck opens a channel with `"prio"`, `"window"` and `"stream"`. The receiving side returns
  `{"c":N,"credit":bytes}` for bytes it has passed on, whether or not a line is complete. Per lane and direction at most 64 KB are without credit, 16 KB
  of it kept for the node stream; P0 needs none. (At 190 ms this caps a lane at some 340 KB/s: the price of staying interactive.)
* Data goes in frames of at most 8 KB, cut between characters; the lowest `prio` with something to send and credit goes first, every eighth frame is the
  longest waiting one's. Order within a channel is kept. An attachment or a picture in a message is cut the same way.
* The bridge always reads an ordinary reply to its end into the channel's buffer, so the server's 5 s write deadline is never met because of a slow link.
  The largest reply is an old `deck.transcript.read`: 4 MB, up to twice that as JSON; above 16 MB the channel is closed with an error that says so. For a
  `stream` (`deck.agent.node` and `deck.agent.chat` only, which have no write deadline) it reads only as much as the window: the server then skips states instead of the bridge hoarding them.
* Each channel in the bridge has its own writer thread and is opened outside the input loop: one busy socket delays nobody else's frame or credit.
* Bytes for a channel that is closed or unknown are credited at once, and closing a channel gives the lane back what it had on its
  way; a credit for a channel the sender no longer has is ignored (else the same bytes would come back twice).
* A call whose deadline passed closes its channel: what it had to send is dropped on both sides, and Deck's thread and slot are free at once. (On Windows
  a local pipe's reader thread in the bridge ends only with the server's answer: it holds no slot.)
* Slots are per priority: P3 never takes one that P0 or P1 needs.
* Older bridges ignore the new fields and send no credit; older Decks get no limits.

Each lane reconnects by itself: 0.5 s doubling to 30 s with full jitter, at once when the user acts. One lane down does not end the other.

### Commands that must not run twice

Deck repeats only reads. `send`, `respond`, `set`, `resume`, `rewind`, `restart` carry `op:{id, epoch, ops}` when the server has the feature. The server notes
the id **before** it acts, with the answer after; another epoch is refused without acting (`other_epoch`). When a link breaks before the answer came,
Deck asks `deck.agent.op {id, epoch, ops}`:

* `done` with the answer, or `running`;
* `refused`: the server had not seen the id and now never will act on it, even if the command is still on its way through the old link. Only this is certain
  that nothing happened;
* `unknown`: not seen, but the table (the last 1024) has dropped entries since the command was made: every head and every reply to a command has `ops`, the
  number of commands so far, and Deck gives the last it saw in `op`. Not certain; nor is `other_epoch`, after a restart of the server. For the same
  reason a command whose `ops` is older than what the table covers is refused without acting.

When it is not certain the message stays in the composer marked as not confirmed, next to the chat which shows whether it arrived, and the user sends it again
or not. Deck never does that by itself.

`queued: false` today means "put in the host's channel"; when writing it to the host fails, the line goes to the host's current inbox if there is a new one, else back to the front of the pane's queue; a `respond` never goes to another host epoch.

## Deck's own copy

One folder per server entry (its whole address, so also the user and the socket). `state.json` has the schema, `node_id`, epoch, cursor, records,
directories and a generation `g`; `log-<g>.jsonl` takes each batch whole before it is shown. Compaction at 1 MB writes `state.json` with `g+1` (temporary
file, sync, rename) and starts a new, empty log: an old log can never be read over a newer state. A torn last line is cut; anything else that does not
fit, another schema or another `node_id` drops the copy and takes a snapshot. A file lock makes one Deck its owner; a second one runs without a copy.
At most 64 MB in all, 90 days without that server, and removed with the server's entry. Asks are stored without their input, as `more: true`: after `live` Deck gets it with
`deck.agent.ask`, and only then can they be answered.

Rust owns it. The webview asks for the whole at (re)load, without the network, then gets batches. Until `live` everything is marked as old, and asks cannot
be answered.

## Many agents on a server

A stream per node does not help if the server itself cannot hold them. The connection of a host is waited on without waking up ten times a second, and the
workers whose results are held are found by their owner, not by going through every agent. The number of agents a server was tested with is written here
after #152.

## Older servers

"Not here": Deck uses `deck.agent.list` (as today, every 15 s) for all chats and `deck.agent.subscribe` only for the chat on screen and, one at a time, for
chats that say they have open requests, until it has read them (a HOLD stays listed, and opening its chat subscribes it). It says that the node is older
and what is missing. No mass replay in any combination. Update order: any; servers first is better. Rolling back either side needs nothing: the old
methods stay, and an older Deck does not look at the copy.

## Not chosen

* Shrinking `commands_changed` only: the start still grows with chats and with what they do.
* A cursor per pane kept on disk: 1000 subscriptions, 1000 threads, and no answer for what the buffer has dropped.
* An event journal, as the only truth or beside the state: must be unbounded or loses events, and its ids do not outlive a host. The transcript is there.
* Sending again by `op.id`: the ids live in memory, and the commonest broken link is a server's restart.
* gRPC, QUIC, a port of its own: a new listener and new trust; SSH is what the user has.
* Compressing SSH (`-C`): hides the size of a replay that should not be sent, and costs latency; may be added later.
