# ADR 0017: one stream per node, a compact state, two lanes

Status: accepted and implemented, 2026-12-28 (issues #147 to #152). Amends ADR 0002 (one bridge per machine) and ADR 0003 (a stream per pane).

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
| Telemetry | meters, last activity | meters with the chat on screen; last activity on demand |

**There is no journal of facts.** "An answer was given" is state too: the record names the newest answer by an id that is also in the transcript. A
client compares it with the id it told the user last. What lies between the two (several answers while Deck was closed) is found in the transcript by
`deck.agent.replies`: Deck says how many there were, and the chat shows them. So nothing depends on how long a buffer lasts. A request is state while
it is open, and its record carries it; when it is closed, its outcome is in the transcript (the tool's result).

## The node stream (`deck.agent.node`)

One long request per Deck and server:

    {"protocol":1, "epoch":E?, "cursor":N?, "digest":["<bucket hash>", … 256]?}

Head: `{protocol, node_id, epoch, ops, mode: "delta"|"reconcile"|"snapshot", features:["op"], now}`. The method has the `deck.agent.` prefix on purpose: an older
deck-server answers `unknown_method` for those and `invalid_request` for any other name. Both, and `invalid_request` with "unknown variant" (a stock
Herdr), mean "not here".

* `node_id`: random, kept beside the server's socket (as the orchestra journal is: one machine may run several named sessions, whose pane ids repeat).
* `epoch`: random per server process. A cursor means something only within it.
* `now`: the server's clock (unix ms). `last_reply.at` is by that clock, and Deck's may be another.
* **One counter, `rev`, for the node.** Every change of a record takes the next one. A record keeps only its newest `rev`; there is no queue of states.
  This is not any pane's `seq`. An event that changes nothing in the record (each token of an answer) takes none.

Then batches of at most 32 KB (one larger record goes alone), `deck.node.live {rev}` each time Deck has everything up to that `rev`, and
`deck.node.heartbeat {rev}` after 15 s without a line. After 45 s of silence Deck takes the stream for broken.

    {"event":"deck.node.batch","data":{"to":R, "items":[{"rev","kind":"agent|pane|tab|workspace|focus","id","h","set":{…}} | {"rev","kind","id","gone":true}], "more":true?}}

`more` says that the change of the tree goes on in a later batch. A batch with agents only has it too, when a request opens between two parts of the tree:
its records count at once, the tree waits. Deck applies the tree after a batch that has parts of it and no `more`, or at `live`. `rev` is compared only
within one epoch.

*Delta* (same epoch, cursor not below the floor of removals): records with `rev` > cursor, in `rev` order; `to` is committed with each batch. A cursor R
means: Deck has every record with `rev` ≤ R, or it was replaced by one with a higher `rev`, which will still come.

*Reconcile* (another epoch or an old cursor, with a digest). `h` is made by the server and opaque to Deck: 2 hex digits that say the bucket (from the
id) and 14 over kind, id and content (two records that say the same must not cancel each other out). A bucket's hash is the XOR of its records' `h`;
so an older Deck that does not know a new field still agrees. The server notes R0 and sends, for the buckets that differ, the records in this order:
agents with an open request, then the tree, then the other agents; with each bucket's full list of ids, made when it is sent, at the end of its kind
(`{"bucket","kind","ids":[…]}`). Then what changed after R0, then `live`. A request that opens meanwhile does not wait for the end: its record goes
between two batches. **`epoch` and cursor are committed only at `live`.** When the link breaks before, the records received stay (each is right by
itself, and the next digest counts them) and the next connection reconciles the rest. *Snapshot*: the same without a digest, all buckets.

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

*Writing.* `deck.agent.node` and `deck.agent.chat` have no write deadline (every other connection keeps its 5 s): a peer that reads slowly is what
flow control makes on purpose. Whether the peer is there is known from its closing and the heartbeat; the only thing it can hold is its own thread.

### The agent record

    {pane, session, connected, status, model, mode, host:{state,detail}, auth:{id}?, main, started_by, started_by_bot, failed,
     asks:[…], notes:[{kind,text}…≤3], dirs:{commands,models}, last_reply:{id,at}?, failed_turn:{id}?}

Everything in it survives a restart of the server and a replay by the host, so an equal chat gives an equal `h` (`last_reply.at` is not part of `h`).
There is no `epoch`, `seq`, counter or clock of our own in it. How each is kept:

* `status` … `asks` are folded by `Tracker` (one set of rules on the server; `src/agent.ts` keeps the live chat's), checked against the same fixtures.
* `last_reply.id` is the `message.id` of the newest assistant message of the main conversation with text and no tool call; one function decides it for the
  live events and for the transcript. A turn without one leaves it as it was. The host puts it on the `result` it passes on (`deck_reply:{id,at}`), and
  `Backlog` keeps the newest `result`. With an older host, or after a session was resumed in a new one, the server reads the end of the transcript once,
  outside every lock, a few at a time. A record without `last_reply` means "not known yet".
* `failed_turn.id`: the `uuid` of the `result` of a turn that failed; gone with the next turn.
* `notes`: only those `Backlog` keeps: the newest error is pinned until the next turn starts. Lines of `stderr` are part of the live chat.
* `auth.id`: host epoch and seq of the event that said the login is refused. A finished sign-in marks that id as dealt with, another id brings the card back.
* An ask is `{request_id, tool, title, input, description?, suggestions?, tool_use_id?}`; `tool_use_id` names the call in the transcript that it is about.
  Above 16 KB it comes without `input` and `suggestions` and says `more: true`; `deck.agent.ask {pane_id, request_id}` gives the whole, or
  `already_answered`.

An ask is in the record exactly while it is open. A closed one cannot come back: the record with it was replaced, and a host's replay is applied by
`seq`. Deck answers only an ask of a **live** record whose input it has. The reply to `respond` has the `rev` of the record without the ask; Deck
hides the card until it gets there.

Pane ids are reused: a record belongs to `(pane, session)` and a new host replaces it whole. `gone` is kept for the newest 4096 closed panes; then the
floor rises and older cursors reconcile.

### The tree

The app thread owns it. A publisher thread, which works only while somebody is subscribed, gives the node map what differs. An event about one pane (its
status, title, agent) updates that pane's record alone; one about the layout (created, closed, moved, renamed) asks for a full pass, at most once a second.
A full pass also runs every 15 s to be safe, and less often when it is slow: it takes at most a hundredth of the app thread's time (the pass
before `live` and the one after a layout event are not held back by this).

The rest of a pass (a tab's or a workspace's own status) may lag until the next one. Records have the fields of `workspace.list`, `tab.list` and
`pane.list`; the pane's also those that only `agent.list` has and Deck reads (`name` and what `tree.ts` uses), and tabs and panes have `pos`, their
place among those of the same parent: the order is not in any other field. `terminal_id` changes with each start of the server, `revision`, `scroll`,
`state_change_seq` and `completion_seq` by themselves: they are left out. What is focused (workspace, tab, each tab's pane) is one small record,
`kind:"focus"`, outside the digest and always sent before `live`.

Last activity is not in the record: Deck asks for it (`deck.transcript.stat`, P3) once after `live`, and later only for sessions whose record changed.

On such a node Deck's 15 s poll of the tree and `deck.agent.list` ends, and `events.subscribe` asks only for `pane.output_changed` and focus. Stock Herdr
and older servers keep the poll: they have nothing else. Online/offline is the state of the two lanes and the heartbeat.

Deck shows a tree only whole: a reconcile's tree is applied at once when its part ends. The defaults for new chats (`chatDefaults.ts`) look only at panes
that come within one server epoch and after `live`; a snapshot, a reconcile or the stored copy never makes a pane "new".

### Notifications

Deck keeps `told` per session: the ids of the last answer, of the last failed turn and of the open asks the user was told of. The webview says when it
told them, and `told.json` has it within about a second, at once when the link or Deck ends in order (a crash in between tells again, never less). An
answer is told when its id is another one **and** its `at` is later than the told one's. `told` is a small file of its own with its own version: it
stays when the copy is dropped. Only a node without that file is new, and tells nothing old (by the server's `now`); a session that a known node's
file does not name is new and is told. A file that is there and cannot be read is neither: nothing is told or written until it can be. One that is
broken or of another version is of a known node, but does not say what was told: everything is told again, rather than something never. Above 4096
sessions the oldest go, but only those that no record names, an `away` one included. A Deck that does not own the copy reads `told` and does not write
it; when it becomes the owner it adds what it told itself. After an absence there is one notification for all.

A record can have skipped answers, and Deck cannot tell whether it did. So for each answer that is news in a session whose told id is known, Deck asks
`deck.agent.replies` for those after that id, in the background: the sessions of a node together, one request at a time. The news does not wait; its `count`
(this answer included) comes with a later event if it is still news by then. `more` and `unread` are asked for again, with a limit; for a session that is
`far`, and after an error, there is no count, and only the error is tried again, with the next connection.

Whose business a piece of news is comes from the record, as today: a worker's finished turn is its owner's, its question goes to the lead chat, a closed pane is nobody's. Main, orchestration, Slack
and constructs work on the server from the registry and do not depend on any of this.

## The chat on screen (`deck.agent.chat`)

One more stream, for the pane shown: `{pane_id, epoch?, after_seq?}` → `{protocol, pane_id}`, then

    deck.chat.snapshot  {pane_id, epoch, seq, resumed, meter, events:[{seq,msg}]}
    deck.chat.event     {seq, msg}
    deck.chat.heartbeat {}                 after 15 s without a line

The snapshot is the turn so far with its host `epoch` and `seq`; with `resumed` only what came after `after_seq`, and what Deck has stays. The events
are those that the chat draws, stripped to what it draws (no tool inputs, pictures, thinking text or directories). A new snapshot comes when another
host took the pane, and when the bounded queue (256 KB) overflows: it is dropped then. The stream ends when the pane is closed. A pane without an
agent is `agent_not_found`: its host may have yet to come back, so Deck asks again as long as that chat is on screen, and does not call it a lost link:
the server answered. A stream that broke is opened again at once when the node is back, so the break is not shown for longer than it lasts. History comes from the
transcript: Deck opens the stream first, then reads the page; what the page already has is dropped by message id, so nothing falls between them.

An answer that ends while the stream is broken is in no snapshot any more, only in the transcript. Two things lead to a read of it, and neither is a
timer: the transcript is longer than Deck's last read found it (so also when it grew between that read and the first look at its length), and the
record names a `last_reply.id` that the chat does not have. A read that fails is owed: it is made again when the node is back, and with growing pauses
(1 s to 30 s) while the node was never seen to go.

Where each field of today's `AgentLive` comes from:

| Field | Source | Used by |
|---|---|---|
| connected, busy, asks, sessionId, model, permissionMode, host, authRequired | record | sidebar, crew asks, notifications, chat |
| models | record → directory | chat's picker, PREFERENCES (all chats) |
| commands | record → directory, fetched when the chat opens | chat |
| streaming, thinking, tasks, echo, meter (context window, 5-hour use), all notes | chat stream | chat |
| epoch, seq | chat stream | resume of that stream only |
| linkError | Deck: the lane's state | chat, sidebar |

`deck.agent.dir {hash}` → `{hash, kind: "commands"|"models", items}` gives a directory (`dir_not_found`: no agent has it any more). The record has
only the hash, so no directory ever stands before a record in the stream.

`deck.agent.subscribe` stays for older Decks and for plugins (docs/plugins.md). Its replay gets small because `Backlog` (host and server) now keeps only
the newest `commands_changed`, as it does `init`. At most 1 MB waits for each such client: one that reads more slowly gets what waits, then its stream ends,
and it subscribes again with `epoch` and `after_seq`, as after any break (Decks from before this do so by themselves). It holds up nobody else.

## Pages of history (`deck.transcript.page`)

`{session_id, before?|after?, max}` → `{len, start, end, more, reset?, lines:[{o,n,t}]}`: whole lines with their own offsets, at most `max` (256 KB) on the
wire, escaping included. A string over 32 KB (pasted picture, tool output) is replaced by `{deck_elided:{offset, bytes, kind:"image"|"text", head?}}`;
`head` is how a long text begins (512 characters), as far as the line has room for it. When a line still does not fit into 240 KB, shorter strings go too,
longest first, and in the end the line itself is `{o, n, elided:true}`, so no line can stop the paging. `deck.transcript.part {session_id, offset, bytes,
from?}` → `{text, next, total, …}` gives the left out string or line (`offset` its `o`, `bytes` its `n`) in pieces when it is looked at, and nothing else.
`reset` says that the file is no longer the one Deck knew. The first page is P1, older ones and parts P3. The reads of a chat that is no longer on screen
end.

Deck keeps what it has read in `transcript-pages` in its cache folder: per session the lines with their offsets and an index of the ranges, so that it knows
its gaps, and only lines without a gap between them are given out together. A chat that is more than 1 MB behind gets the newest page at once; what lies
between is a gap, read when somebody scrolls there. It locks per session and never over a network read; of two Decks one writes. At start copies not written
for 30 days go, and the oldest ones above 512 MB. A server without pages is read with `deck.transcript.read`, into the same copy.

`deck.agent.replies {sessions:[{session, after}]}` lists the answers after an id: `{id, at}` each, no text. `more` names the sessions with further ones,
`far` those where the id was not found within 64 MB (rewound, another session): only the newest answer is given; `unread` those this request did not get to.
A synthetic message about an API error is a failed turn and never an answer.

## Two lanes

ADR 0002's "one bridge per machine" becomes **two for a remote machine, never more, whatever the number of chats**:

* `talk`: P0 ping, interrupt, answers to HOLD (chats' and bots'); P1 send, first page, asks, directories of the chat, everything a person started.
* `feed`: P2 node and chat streams, output events, `deck.construct.list` (it already sends only what is new); P3 older pages and parts, attachments,
  replies, account polls; P4 archives and git (`deck.uplink.*`, `deck.archive.scan`, `.excerpt`, `.delete`). A pull and a delete are a person's, but git may
  work for minutes in them (Deck waits 10), and in P1 two of them would take both places a server on this machine has.

`talk` is what Deck has today, with the user's whole SSH configuration, shared master connection included (some can sign in only that way). `feed` adds
`ControlMaster=no` and `ControlPath=none`: otherwise both could end in one TCP stream and nothing would be gained. Host key checking stays.
This machine keeps its one bridge.

From the first failure of `feed` on, whatever the reason, its new channels go through `talk` with the same limits below, and the server's card says so.
`feed` is dialled again behind them, and nobody waits for that; when it is up, new channels take it, and a stream that was opened through `talk` stays there
until it ends. A `feed` that was refused at sign-in is tried again only after 10 minutes, or when the user connects the server anew.

After a cut one of the two connections can stay silent much longer than the other, as TCP waits ever longer before it sends again. A command with an `op` id
(and the question what became of it) does not wait for that: with no reply after 2 s Deck pings through both. If `feed` answers twice and not one frame came
through `talk` meanwhile and 2 s after (or four times what the ping took), `talk` is ended and dialled anew, and the same request is sent once more under
the same id, so it is done once. Other calls through `talk` end with it. A bot's HOLD (`deck.construct.hold.answer`) has no such id and only gains by that.
Where `talk` shares the user's master connection, ending it does not end that TCP connection.

A second TCP stream alone is not enough (the narrow link has one queue, and what `ssh` has taken cannot be taken back), so what is on its way is limited,
in both directions and by the same rules:

* Bridge hello `{"bridge":1,"flow":1}`. Deck opens a channel with `"prio"`, `"window"` and `"stream"`. The receiving side returns
  `{"c":N,"credit":bytes}` for bytes it has passed on, whether or not a line is complete. Per lane and direction at most 64 KB are without credit, 16 KB
  of it kept for the streams, each of which has a window of 32 KB; P0 needs none. (At 190 ms this caps a lane at some 340 KB/s: the price of staying interactive.)
* Data goes in frames of at most 8 KB, cut between characters; the lowest `prio` with something to send and credit goes first, every eighth frame is the
  longest waiting one's. Order within a channel is kept. An attachment or a picture in a message is cut the same way.
* The bridge always reads an ordinary reply to its end into the channel's buffer, so the server's 5 s write deadline is never met because of a slow
  link. The largest reply is an old `deck.transcript.read`: 4 MB, up to twice that as JSON; above 16 MB the channel is closed with an error that says
  so. For a `stream` (`deck.agent.node` and `deck.agent.chat` only, which have no write deadline) it reads only as much as the window: the server then
  skips states instead of the bridge hoarding them.
* Each channel in the bridge has its own writer thread and is opened outside the input loop: one busy socket delays nobody else's frame or credit. The
  bridge collects a request to its end before it connects, and credits it meanwhile: the server gives a request 5 s from the connection on, and a picture
  takes longer.
* A channel that has said everything counts until the credit for its last bytes is there: they are still on their way. One that is closed before its
  end gives the lane back at once what it had on its way, and bytes for a channel that is closed or unknown are credited at once; a credit for a
  channel the sender no longer has is ignored (else the same bytes would come back twice).
* A call whose deadline passed closes its channel: what it had to send is dropped on both sides, and Deck's thread and slot are free at once. (On Windows
  a local pipe's reader thread in the bridge ends only with the server's answer: it holds no slot.)
* Slots are per server and priority: P3 never takes one that P0 or P1 needs. Streams take none.
* Older bridges ignore the new fields and send no credit; older Decks get no limits.

Each lane reconnects by itself: 0.5 s doubling to 30 s with full jitter, at once when the user acts. One lane down does not end the other.

### Commands that must not run twice

Deck repeats only reads. `send`, `respond`, `interrupt`, `set`, `resume`, `rewind`, `restart` carry `op:{id, epoch, ops}` when the server has the feature.
The server notes the id **before** it acts, with the answer after. An id that is done gets its answer again; else an error says why nothing was done:

| Error | Why |
|---|---|
| `other_epoch` | the server was started again since |
| `op_running` | the same command is being done |
| `op_refused` | Deck had asked about it before it came, and was told that it never will run |
| `op_too_old` | its `ops` is older than what the table covers |

When a link breaks before the answer came, Deck asks `deck.agent.op {id, epoch, ops}` → `{state, result?|error?, ops}`, for about a minute:

* `done` with the answer, or `running`;
* `refused`: the server had not seen the id and now never will act on it, even if the command is still on its way through the old link. Only this is certain
  that nothing happened;
* `unknown`: not seen, but the table (the last 1024) has dropped entries since the command was made: every head and every reply to a command, an error too,
  has `ops`, the number of commands so far, and Deck gives the last it saw in `op`. Not certain; nor is `other_epoch`, after a restart of the server.

When it is not certain the message stays in the composer marked as not confirmed, next to the chat which shows whether it arrived, and the user sends it again
or not. Deck never does that by itself.

A reply says that the server took the message, not that `claude` did. So Deck gives each message a `uuid` of its own (`send` and `rewind` pass it on),
and knows it by that in what `claude` says again and in the transcript; from a server or host that gives another one, by its whole text and nothing less.
Once a host has called a message by Deck's uuid, the text alone tells nothing of the others it was given.

Silence decides nothing while the node can be asked: when the agent has been at rest for 10 s and nothing is heard of a message, Deck asks
`deck.agent.op {pane_id, uuid}` → `{state, written}`. `written`: the last 4 MB of the conversation have its line, so it arrived, wherever the page that
Deck read begins. `state` is what the host's events said of it: `given` (nothing yet), `begun` (`claude` is at it: a `/compact` is echoed only at its end),
`taken`, `passed` (done with it, and it is not in the conversation: a hook blocked it, or it was interrupted there), `dropped`, or `unknown`. Deck waits as
long as it is `begun`; `dropped` is not delivered; `passed` is not confirmed at once. `given` and `unknown` are not confirmed after a while: 2 minutes, or
30 s when the host or the server is not the one it was given to, counted anew with each change. An older server, or a host of an older build, cannot say (an
error): then the same wait decides. There, and with `unknown`, the card says to look above: the message may have arrived.

Messages that waited together are each echoed under their own uuid and go in as one line, which has the uuid of the last. When a hook blocks one of them none
goes in and the last is not echoed: a `result` whose `user_message_uuid` is known and was not echoed makes all its `user_message_uuids` `passed`.

A message is sent again with the same uuid, so that a host or `claude` that still knows it does not take it twice. Two get a new one: an edited message, as the
conversation is cut back anew, and one that was `passed`, as it would be passed over again.

### Messages that claude has not taken

`queued: false` means "given to the host's connection". From there to `claude` a command may still be lost in two places.

*Server to host* (`deck.agent.inbox`). What could not be written goes to the host's next connection, before all that came later; a `respond` never goes to
another host epoch. When both connections of a host are new and a request that was answered is still open after the host's replay paused (200 ms without
an event), the answer did not arrive, and it can be answered again. A line that broke off half way is no line: host and server tell each other so with `whole_lines: true`, in the request and in the reply, and the
server then sends it again. A host of an older build takes a last line without its line break, so to that one only a line that lacks more is sent again.

*Host to `claude`.* A message that `claude` has not taken into the conversation is only in its memory, and is lost when it is stopped. So the host gives
each one a uuid (only a worker signal brings its own from the server, `signal_id`, ADR 0011) and keeps it until it is taken: `claude` says the message
again with that uuid (`--replay-user-messages`), or `command_lifecycle {command_uuid, state}` with `completed`, the only sign of one that a hook blocked,
or `cancelled`, of one that was interrupted before its echo.
`started` is no proof: stopped right after it, `claude` has not written the message down. What is left is given to the next `claude` first, in its
order. `claude` takes no uuid twice that it has seen or finds in the conversation, also after `--resume`. A new `claude` does take one again whose line is
before a compaction, or that went in under the uuid of another message. The host does not send those: they were echoed. (Measured with 2.1.354.)

The next `claude` gets `--resume` as soon as the session's file exists, also when the last one ended before its first answer: it refuses to create a
session that is there. An edited message goes before all others and keeps its cut point until it is taken, so each `claude` until then opens the
conversation cut back to there. A `claude` that was being started on the conversation of before is stopped and given nothing.

*An interrupt right after a message.* The server and the host give `claude` both in the order they came in. (An interrupt goes before other orders that wait
only while a turn runs.) Between Deck and the server an interrupt is more urgent than a message, so while the chat is at rest Deck gives it only after the
messages on their way at that time were answered, and what is sent after it goes after it. And while no turn runs it is for the messages that `claude` has not begun: the host notes that, also for the next `claude`
and the next host, and interrupts again when `claude` begins with one of them. So such a message may begin, and is stopped; it is not taken back. One that is
sent after the interrupt runs. As `claude` takes all that waits into one turn, and an interrupt ends all of it, the host holds back what came after the
interrupt until the turn of the stopped message is over, or `claude` says that there is none; a `claude` that ends, and the next host, get the stopped one
first again. After two minutes without a word from an idle `claude` the held ones are given all the same, and the message is no longer stopped. Reports of
workers and the host's own "go on" are not the user's: an interrupt while no turn runs does not stop them. (One that `claude` was given beside the message
before the interrupt came can still share its turn, and end with it.) (What `claude` itself does with an interrupt that it reads before it has begun is not measured; none of this depends on it.)

What a host cannot deliver or tell, it says in a `deck_host` event:

* `dropped: [uuid]`, with a line for the chat: no `claude` gets these any more. Three `claude`s ended on the message, as it may be what ends them;
  another conversation was opened in the pane; or the message was edited again before it was taken. For the owner of a worker that is a failed turn; a
  signal is sent again.
* `unsure: [uuid]`, only for the server: a turn or `claude` ended, and this version of `claude` does not say which messages it took. The host forgets
  them, and only signals are sent again.
* `upgrade_refused`: see below.

*When `claude` or its host is replaced.*

* `restart` waits until `claude` is idle and is not about to take a message: 3 s without a sign of life, 2 minutes when it has started on one. What it
  has not taken by then is for the next one.
* `upgrade` replaces the host too, and with it what it keeps. So a host with a message that is not taken refuses (`upgrade_refused`), and is asked again
  after a minute. On Windows a host cannot replace itself: it goes on as it is, and the chat says to open the tab anew.
* The server sends `upgrade` to a host of another build only when that was idle and silent for 3 s, and until it is clear what became of it only
  answers, interrupts and notes: anything else would be lost with it. The rest goes to the new host, or to the old one if that refused or is still
  there, idle, 3 s later.
* A host of another build may keep no messages. For it the server goes by the text of what is said again, holds `restart` back like `upgrade`, and stops
  waiting for a message after 2 idle minutes.
* `upgrade` also waits while something is still to come of the last turn: a worker's held result (ADR 0011), "continue" after an API failure, a
  built-in subagent at work (it would end with `claude`; one silent for 30 minutes is not waited for). It does not wait for the plan's limit, which may
  take days, nor for a "continue" after an account switch, which comes when the next `claude` runs. `restart` waits for none of these.
* Whatever replaces the host, a crash too, the server keeps what it owes: the held result, the "continue"s, and how the last turn ended (failed, or cut
  by the limit). It ends with the next turn, or when the host has another conversation; a held result is told before that.
* A host that finds a newer one in its pane (the server was killed, and the next one started the pane anew) stops `claude` and leaves the messages
  that were not taken in a file beside the socket, `<socket>.left-<pane>`, readable only by the user. The newer host looks for it every second, takes it
  once and gives them to its `claude` with the same uuids. An edited message goes too if the newer host is idle and has nothing of its own, as it would
  end what was begun there. Those for another conversation, or edits that no longer fit, are `dropped`. The server removes the file with the pane.

*When the server stops* (every update and restart on Windows, `deck-server stop` everywhere; not a live handover, where the hosts stay). Its panes end
with it, and their processes. So first, while its connections are up:

1. The server refuses new orders and new workers (`agent_unavailable`), sends no signals, and gives each host that knows it (`leaves: true` in its
   `inbox` request) a last order, `leave`. The orders before it are written first, nothing after it.
2. The host writes its file, ends `claude` (on Windows also what that started), reads what it still said and writes the file again. Besides the messages
   the file has the end of the last turn, if none began since, under the epoch and `seq` it had; the model and the permission mode; and, if a turn was
   cut, a first message that tells `claude` to go on, and which question of its was not answered and must be asked again. A turn the user had interrupted
   does not go on: it is left as a failed one.
3. The host says `deck.agent.left` and repeats it until the reply has `saved: true`: a pane whose host is gone before the session is saved would not
   come back. The server waits 10 s after the last host that was ready, 60 s in all, and 3 s when the machine goes down.
4. After the panes have ended, the server adds the orders that no host read to the same files.

The next host takes the file before its first `claude`. The end of the last turn is an event with `deck_from: {epoch, seq, late}`, so a worker's result
has the same id as before and is told once. Until the turn that goes on has begun, its worker's owner is told nothing and the chat gets no signal
(`went_on: true` in a `deck_host` event). Nothing goes on by itself when the server was away for more than 10 minutes, or when that turn was cut more than
three times in a row; it has then failed, and the chat and the owner are told. Messages are delivered in any case. `leave` writes the whole file under
another name and puts it in place, so a stop in between leaves the one before.

What this does not cover: a server that is killed, or a machine that loses power, leaves what its hosts had written before, if anything; on Windows the
hosts of a killed server run on and hand over as above. A tool call that ran when the turn was cut may have done part of its work: `claude` is told to
check. The next `claude` gets a cut turn's question anew, with another id.

Because a stop now takes longer, `__respawn` waits as long as the old server's process lives or answers (15 minutes at most; after that it starts the
new one if the old one does not answer), and `deck-server stop` waits 85 s.

## Deck's own copy

One folder per server entry (its whole address, so also the user and the socket), under `nodes/` in Deck's data. `state.json` has the schema,
`node_id`, epoch, cursor, records, directories and a generation `g`; `log-<g>.jsonl` takes each batch whole before it is shown. Compaction at 1 MB
writes `state.json` with `g+1` (temporary file, sync, rename) and starts a new, empty log: an old log can never be read over a newer state. A torn
last line is cut; anything else that does not fit, another schema or another `node_id` drops the copy and takes a snapshot. A file lock makes one Deck
its owner; a second one runs without a copy and takes it over when the first one ends. When the owner cannot write, Deck goes on without a copy and
writes it anew from the state in memory: after 30 s, then with growing pauses. At most 64 MB in all, 90 days without that server, and removed with the
server's entry. Asks are stored without their input, as `more: true`: after `live` Deck gets it with `deck.agent.ask`, and only then can they
be answered.

Rust owns it. The webview asks for the whole at (re)load, without the network, then gets what changed. It confirms each event, and there is at most one
unconfirmed per node and one for the chat on screen: what changes meanwhile is put together and goes with the next, so a busy webview has no queue. Until
`live` everything is marked as old, and asks cannot be answered.

## Many agents on a server

A stream per node does not help if the server itself cannot hold them. The workers whose results are held are found by their owner, not by going
through every agent, and the connections of the hosts cost no threads.

Until #152 each host had two, and that was the end of a server: a thread takes four memory maps on Linux, a process may have 65,530
(`vm.max_map_count`), and a thread that starts without room for its signal stack ends the whole process; Rust's standard library does that, and no code
of ours can catch it. 8100 idle hosts were fine, 8150 ended the server. The end of a pane was waited for on one of tokio's 512 threads for such work,
so that of the 513th was not seen. Now:

* The hosts' connections wait in one place (epoll). A few threads (two to eight) take turns: read what is there, or write what is owed, never waiting for
  the other side. One turn at a time per connection, and a wake during a turn means another one, so the order of events and orders is as before
  (`deck_agent::links`). A host that takes nothing of an order for 5 s is let go, as before, and holds up nobody. On Windows, where a pipe can be neither
  waited for nor written without blocking, each connection keeps its thread; the turns are the same code. On macOS they
  wait as on Linux (kqueue), but that was never run, neither its tests nor a server.
* At most 256 new connections are read at once. The rest wait in the system's queue: after a restart all hosts come back in the same second.
* Before a thread starts, the memory maps are counted. Fewer than about 2000 left: the thread is refused, with a line in the log. A new pane then fails
  with that reason, a new request is dropped, and all that is there goes on. (Counted, not tried: a try takes maps from a thread that just begins.) What
  the system refuses in other ways, memory above all, still ends a server.
* The ends of panes are looked for by one task, on `SIGCHLD`.

Tested with generated agents on one server (Linux, 7 GB of memory, one run each, `tools/sync-bench`). **These are hosts without panes**: they show what
the connections cost.

| Idle hosts | Threads, before → now | Memory maps | Memory of the server | All linked after |
|---|---|---|---|---|
| 1000 | 2030 → 39 | 8426 → 499 | 55 → 32 MB | 2.4 → 1.0 s |
| 5000 | 10,031 → 39 | 40,428 → 498 | 150 → 55 MB | 10.5 → 2.6 s |
| 7500 | 15,031 → 39 | 60,428 → 499 | 235 → 77 MB | 13.5 → 3.7 s |
| 10,000 | the server ended → 39 | → 499 | → 87 MB | → 5.2 s |
| 20,000 | not tried → 38 | → 497 | → 147 MB | → 16.7 s |

While they link there are up to 300 threads. When a server with 10,000 starts again, all are back after 4.7 s, and a ping each second meanwhile takes
0.5 s at most. 10,000 hosts of another build, which it asks to replace themselves again and again, cost it 10% of one core.

Over the link of "What went wrong":

| Agents on the server | All of them up to date after | Pings that failed, slowest | Memory of the server |
|---|---|---|---|
| 127 | 6.5 s | 0 of 59, 0.7 s | 56 MB |
| 1000 (before #152) | 11 s | 0 of 59, 1.3 s | 416 MB |
| 5000, idle (before #152) | 45 s | 0 of 59, 2.2 s | 175 MB |
| 7500, idle | 59 s | 0 of 149, 2.7 s | 79 MB |
| 10,000, idle | 80 s | 0 of 149, 1.5 s | 88 MB |

(The idle ones keep no buffer, so their server needs less.) What is left is the link: the first copy of 10,000 agents is about 4 MB. That is once; a later
start gets what changed. (The idle ones were given 150 s, the others 60.)

**With real panes other limits come first.** A pane has one thread of its own, four memory maps, five open files, and a terminal of the system. Of these
Linux gives 4096 by default (`kernel.pty.max`), 1024 of them kept back: at 3070 panes with agents the next one was refused, with that reason, and the
server went on with 3112 threads and 12,768 maps. The agents' own memory ends most machines long before. More agents belong on more servers; Deck follows each with a stream of its
own.

## Older servers

"Not here": Deck uses `deck.agent.list` (as today, every 15 s) for all chats and `deck.agent.subscribe` only for the chat on screen and, one at a
time, for chats that say they have open requests, until it has read them (a HOLD stays listed, and opening its chat subscribes it). The list goes on
during a long read. A read ends after 15 s of silence or after 10 minutes. One that broke or ran out is tried again after a growing pause, up to 16
lists; a request that three reads did not find is looked for only when its chat is opened. Deck says that the node is older and what is missing for
chats that are not on screen: sign-in requests, notes, models, commands, and what happened while Deck was away. A stock Herdr has no chats at all,
only its tree. No mass replay in any combination. Update order: any; servers first is better, but on Windows Deck first ("The first update").

*The limit: old pages of a long chat over a slow link.* `deck.transcript.read` of such a server knows where to begin but not where to end: a page brings all
that comes after it too, up to 4 MB, and the old bridge sends that as one line. At 100 KB/s, 190 ms and 1% loss (measured, one run): the newest 512 KB in 5 s; from 1 MB
before the end 11 s; the first older page, as Deck asks for it (from 1.5 MB), 17 s; from 2.5 MB 28 s; 4 MB 45 s. Deck waits 15 s, so what is further back than about
1.3 MB does not come over such a link: the chat says that the read timed out, what is there stays, and it is no lost link. Smaller steps would gain one page
and make each one dearer on a quick link, so there are none. A connection that really gets some 400 KB/s has all pages in time (reckoned: 4 MB in 11 s). An update of the server ends it: `deck.transcript.page`.

*Rolling back.* Deck: install the older version; it does not look at the copy, and the old methods stay. A server: `deck-server update` to the older
version (or UPDATES), which makes the bots ready for it first ([constructs.md](../constructs.md)). Conversations, tabs and the journal of workers stay. What
is lost depends on the system and on how old the older version is:

* On Linux and macOS a live handover leaves the hosts running, and nothing of this is lost.
* On Windows, and wherever the server was stopped and started, the panes start again. The model and the permission mode stay: the session is saved
  with the command that starts a pane again, and they are in it. Except BYPASS (`bypassPermissions`): that is only in the file a host leaves at a clean
  stop, so after a kill, or under an older version, the chat asks again. An older version tells the mode again only with the agent's next turn; until then the
  chat shows none. Its own hosts save a command without them, so there both are lost at the next stop.
* A version that does not know the files a host leaves loses, at that stop, the messages that `claude` had not taken, open questions and running turns,
  as it does at each stop of its own. The files stay, and a server of this version that runs there later delivers their messages, however old they are.
  **So a message can be delivered twice**: left in a file, sent again by hand to the older version, and delivered from the file after the next update.
  Before that update look at the files beside the server's socket, `<socket>.left-<pane>`: they are JSON. Only a person can tell whether a message was
  sent again; such a file is moved away by hand, and nothing does it by itself.
* Older releases do not tell a busy MAIN of each worker's turn. That is so without a rollback too; `deck-server work result` has the results.

So: let running turns end, answer the open questions, then go back. UPDATES and `deck-server update` do not begin a way back that stops the server
while something is open ("The first update", below). They know it by the release's version; older code under a newer version (Preview) is not noticed.

## The first update (#160)

What a server does with waiting messages, open questions and running turns when it goes is in its own code. One from before this ADR (up to
0.26.0-preview.16) and 0.26.0-preview.17, which came before the files of a stop, cannot be changed any more. So whoever asks a server to update asks it
first (`server/crates/deck-accounts/src/update_guard.rs`; Deck in `src-tauri/src/machine.rs`, `deck-server update` of the new build, the installer on
Windows by `deck-server update --check`), and goes by what it says, not by its version:

| The running server | Known by | Update |
|---|---|---|
| hands its panes over alive (Linux, macOS; old ones too) | `live_handoff` in the reply to `ping` | begins; hosts, queues, questions and turns stay. Not while a host is not linked: orders for it are only in the server's memory |
| stops, and its hosts leave what they have | it knows `deck.agent.left` (since 0.26.0-preview.18) | begins; it takes no orders meanwhile |
| the same, and the release is an older one | `older` in its offer | begins only when nothing is open |
| stops and hands nothing over (Windows, up to 0.26.0-preview.17) | `unknown method deck.agent.left` | **never begins from here** |
| did not answer, or something else | | does not begin |

A postponed update changes nothing: the server goes on, its queues stay, and UPDATES names what is open and the steps. Trying again is always safe.

*Why an old server that stops is not updated when it is idle either.* Between the look and its end it downloads (up to 5 minutes), lets bots finish (up
to a minute) and takes messages all the time; no request keeps them out or calls the update off. A person can see to it that nobody writes. An old server
also cannot say how many messages wait, only that a turn runs, and nothing of a "continue" that is due after a failure or an account switch.

*By hand*, for such a server:

1. Let the turns end and answer the open questions; UPDATES and `deck-server update` list the chats.
2. Let nobody write there: close every other Deck, pause the bots.
3. On its machine, each after the one before said that it is done: `deck-server stop`, `deck-server update`, `deck-server start` (Windows:
   `%LOCALAPPDATA%\deck-server\bin`). With no server running `update` only changes the binary. Or stop it and run the new installer.

A message sent between 1 and the stop is lost with the old server. If in doubt look for it in the chat before you send it again: one that `claude` had
taken is there, and would be done twice.

*When it fails.* A download, a checksum or a build that does not start change nothing. If a live handover fails the old server goes on with all it has;
the new binary is in place, and the next try loads it again. The hosts link to the old server again first: a try before that is postponed. After a
failure by hand the old binary is still there (Windows: `deck-server.old.exe`), and `deck-server start` starts what is in place.

*What nobody can prevent.* An older Deck, or `deck-server update` typed on the older binary, asks nothing. So on Windows update Deck first, and the server
from it. Builds from before the channels (ADR 0008) install updates by themselves; `{"enabled": false}` in the `update.json` of such a node stops that.
A REBOOT of an old Windows server loses the same: Deck says that running turns are cut. In a live handover a message can still be lost if the old
process ends between taking it and writing it to the host. The case `live_storm` of `tools/sync-bench/first_update.py` looks for that
and has not met it in 4 runs with some 1300 messages each.

## Not chosen

* Shrinking `commands_changed` only: the start still grows with chats and with what they do.
* A cursor per pane kept on disk: 1000 subscriptions, 1000 threads, and no answer for what the buffer has dropped.
* An event journal, as the only truth or beside the state: must be unbounded or loses events, and its ids do not outlive a host. The transcript is there.
* Sending again by `op.id`: the ids live in memory, and the commonest broken link is a server's restart.
* gRPC, QUIC, a port of its own: a new listener and new trust; SSH is what the user has.
* Compressing SSH (`-C`): hides the size of a replay that should not be sent, and costs latency; may be added later.
