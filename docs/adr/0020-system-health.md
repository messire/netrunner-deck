# 0020. System Health: where it is slow, also afterwards

Status: accepted (#166 to #170)

## Context

When Deck is slow, a person has to see where: this computer, the node, one agent, CPU, memory, swap, disk, the network, the SSH connection, a queue, a handler of
the server, or Deck's own window. Also after the link was cut, for the time it was. Nothing measured that: `DECK_SYNC_STATS` is for the bench, `LaneInfo` counts
bytes since the start.

## Decision

One crate, `server/crates/deck-health`, is used by both ends. What it has: the collector, the histograms, the history, the rules and the shapes of the wire
(`wire.rs`, `view.rs`). `deck-server` measures its node whether or not a Deck is there; Deck's Rust side measures its own computer, its window and each link while
Deck runs. No model is called, no program is started, nothing is sent anywhere but from a node to its Deck, and only when the screen is open (but for the brief, below).

### A sample

A series is a header (names of columns) and rows. Three kinds of series: `node` (a server's machine), `desk` (Deck's computer), `link` (Deck's side of one server).

    {seq, at, up, span, v:[int|null …]}

* `run` names one start of the measuring process, `seq` counts in it from 1 without gaps: a missing `seq` is a gap, a new `run` a restart.
* `at` is UTC in ms, only to show and to order; `up` is monotonic ms of the run and `span` how long the row covers, both from the monotonic clock.
* Every figure is an integer; its unit is in its name (`_pm` per mille, `_us`, `_ms`, `_bs` bytes per second, `_kib`, `_mib`, `_c` hundredths, none: a number).
* **`null` is "not known", never 0.** Why stands in `caps`: `{column: "unsupported"|"denied"|"failed"}`; a column that is null without a cap had no base yet (first
  row, a counter that went back, an interface or a disk that changed). A rate is only made of two readings of the same counter of the same thing.
* A column a reader does not know is ignored, one that is missing is unknown. `HEALTH_V` changes only when a name changes its meaning.

System columns come every 5 s, processes every 15 s. **Detail** (`deck.health.detail`, a lease of at most 5 minutes) makes that 1 s and 5 s and ends by itself. The
collector times itself: a pass that took more than a fiftieth of its period doubles the period up to 8 times, and says so (`every_ms`).

CPU of the machine is per mille of **all** cores; CPU of a process or a tree is per mille of **one** core (so it may be above 1000). RSS counts shared pages in every
process that has them: it is shown as such, and high RSS alone is no lack of memory.
Limits of a container (cgroups) are not read: in one, CPU, memory and pressure are the host's, and a container that has used up its own limit is not seen.

### Processes

The roots are known by what the server started, never by a command line: its own process, and for each headless pane the pid of its host. A tree is the root and its
descendants; a root inside another tree starts its own. (The host's pid is in its epoch; it counts only when that process began before the epoch.) So a process is in one tree or in `other`. A process is `(pid, start time)`: a pid used again is
another process without a base. Of processes outside only the file name of the program is told, never arguments or a path. Traffic of the network is the
machine's; no process is said to have made it.

An agent is `active` while a turn runs, `waiting` with an open request (HOLD), and `stalled` only when a turn runs, its host is linked, no request, tool or
sub-agent is open, and nothing came from it for 3 minutes. A long tool is no stall.

### A call taken apart

    slot | dial | send | [ request ... bridge: reply ready ] | out | rest | parse

| Part | Measured by | What |
|---|---|---|
| `slot` | Deck | waited for a place among the calls of its priority |
| `dial` | Deck | waited for the lane to come up |
| `send` | Deck | from handing over the request to its last byte leaving Deck's outbox, less `credit` |
| `serve` | bridge there | from the whole request being there to the last byte the socket gave |
| `out` | bridge there | from then until the last byte left the bridge's outbox, behind other channels, less `credit` |
| `credit` | both | bytes were there and no channel could send, as the other side had not confirmed enough, or the link was slow to take the frames of this same call: that is the way, so it counts as transport |
| `rest` | Deck, reckoned | whole time less all of the above: the way there and back and what nobody measured. **Never called a direction** |
| `parse` | Deck | reading the reply |

`serve`, `out` and `credit` come with the channel's own closing frame: `{"c":N,"close":true,"t":[serve_us,out_us,credit_us,queued_bytes,oldest_ms]}`, made when the last
byte is cut (`flow.rs`). The channel's number is the correlation. Deck has the reply at its line's end, before that frame: the call returns and its slot is free at once, and the
link keeps `number → what Deck measured` until `t` comes, at most 2 s and 256 of them, and sends its own `close` only then (`deck:machine`, streams and cancelled calls: at once, as before). An
older bridge sends no `t`: that call has no parts (`unsplit`), only its whole time. Only durations travel, so the clocks of the two need not agree. The parts of each call are taken from each
other before any percentile is made. `rest` and `credit` together are "transport".

Inside `serve` the server keeps its own: `wait` (accepted until handled, and the queue of the app thread), `run`, `write`, per group of methods. These are not tied to one
call of Deck's; the handler rule uses them.

Durations go into histograms with four buckets per octave from 64 us to 134 s (`Hist`), so a percentile is right to a fifth, and two of them add up. They are kept per
minute, part and **group** of methods (a fixed list, `group_of`). A call without an answer counts when it times out or is cancelled, and while it is open as
`open_oldest_ms`. A percentile is always given with its number of calls, and none is given for fewer than 5.

**Queues.** `flow.rs` counts for each side and priority: waiting pieces and bytes, the age of the oldest, bytes in and out. The server has no queue of events per client on the node
stream (ADR 0017): there `q_oldest_ms` is the age of the oldest record a client has yet to get while its connection takes nothing, `q_merged` the records replaced before they went.
No second queue is made for measuring.

### History

In memory: the last 15 minutes as measured. On disk (`health/` beside `usage/`; Deck: in its data folder): minutes for 24 hours and quarters of an hour for 7 days, each as `[min, max, mean, n]` per column, with the histograms of that time. A step in between is added up when it is read. At most 32 MB. Deck, which has a folder for itself and one per
link, has the same for all of them together: 8 MB for itself, 24 MB divided among the servers it knows (never more than 8 MB each). When a server is added the others make room with
their next write; the folder of one that is not connected keeps what it has until then. Rows as measured are too many for the budget (3.5 MiB a day): they go to disk at an orderly stop and,
for the two minutes before, when an event begins. So after a kill the last 15 minutes have only their minutes, and up to 5 of those are missing: a gap. One thread
measures; another one writes, every 5 minutes, through a queue of bounded length: when the disk hangs, measuring goes on and what could not be written is a gap. A last line that is broken is
left out. A full disk stops the writing, not the server.

What went on when a run was killed ended with it: when the files are read, its event ends at the last time that run left anything, with `gap_ms` (how long nothing was known).
Deck does the same with an event of a run that is not the node's now. Nobody saw such an end, so what is found of it is at most "possible".

A server's `health/` lies next to its socket, so each session of a machine has its own, and one process at a time writes there. After an update the new server measures
while the old one ends; it asks for the folder every 5 s and then reads what the old one left.

### On the way to Deck

* **The brief**, P0: `deck.health.pulse {iface?}` every 15 s for each connected node over `talk`, one at a time, only when that lane is up already, and nobody's act (it
  dials nothing and shortens no pause) → `{b:[…]}`, at most 96 bytes, made of the last finished sample in the thread of the connection: nothing waits for a measurement. Its losses
  and errors cover the last 15 s, so none falls between two briefs. It is what gives round trip (without `serve`), jitter and missed beats, and what is known while the rest is
  stuck. A server without it is sent `ping` in its place: the same without a brief.
* **The route's interface.** Only the bridge knows which address of the node Deck came to (`SSH_CONNECTION`): its hello says so (`"local"`), Deck hands it on in the pulse, and the
  server finds the interface that has it. Deck finds its own by the address its route to the host leaves from. Not found: no side is ever named.
  A node has one row for all its clients, so one interface is measured: that of the client who asked first, until it has sent no pulse for 45 s or nothing has its address.
  A client on another one, or that says none, gets `null` for losses and errors; those of two interfaces are never added up.
* **Everything else is P4**, with a slot of its own (git may hold the other for minutes), only while the screen is open: `deck.health.read {run?, after?, from?, to?, step, cols?,
  have?, max}`. By cursor (`run`, `seq`), so only what is missing is fetched; pages of at most 16 KB; cancelled when the screen closes. What seldom changes (header, caps, fixed figures) comes only
  when its hash is not `have`, the top only when it is newer. A view has at most 120 points and asks for the columns it draws. The server gives all clients together 1 KiB/s with
  48 KiB at once (detail: 5 KiB/s); who asks when nothing is left gets `{wait_ms}`. A page may exceed what is left, and all wait until
  that is made up for: so a large first page also comes beside many small ones.
  A period is `[from, to)`. Durations of the steps come only when `cols` has `"calls"` (or is empty): the chart first, they afterwards. Events come without their
  processes when `step` is not 0; those of one event are asked for by its own time. What a newer server adds (a column, a kind, a group) is left out by an older Deck, the
  rest of the page counts.
* A server that does not know `deck.health.*` is asked once per connection. Its usage stays available.

### Settings

`health.json` in the settings folder of a `deck-server`, and of Deck: `{"collect": false}` measures nothing, `{"limits": {…}}` changes the limits of the rules
(`rules::Limits::read`). Read at the start; what is not understood is logged and left at its default.
`health.json` counts for all servers of the settings folder. One that does not measure answers all the same: a brief of `null`s, pages without rows and with `every_ms` 0, no detail.

### Diagnosis

Rules without a model, in `rules.rs`: a column over a limit for so long begins an event, under a lower limit for so long ends it; a repetition within a while is the same
event. An event keeps its beginning, peak, end, the figures that prove it and the top processes before and at the peak. The server runs those of its node
without a Deck, Deck those of `desk` and `link`. `diagnose.rs` lays both sides beside each other: findings with their figures, what else it could be, and how sure. It
says a side of the network only when that side's own interface shows errors or losses; a slow round trip alone is `transport, side unknown`. Little memory is an event when pages go both ways or somebody waits
(PSI). Quiet swap without PSI does not clear it: that is `unknown`. Where neither can be seen (Windows; Linux without swap and PSI), less than a twentieth available for a
minute is an event by itself, and only "possible". A link that was never up in this run is lost after a minute, one that was after 10 s. Open calls of git, archives, files,
usage and accounts count as open but never as the oldest: they take minutes by nature and are judged by what they took. Data that is old or missing
proves nothing, and without data the answer is `unknown`, never `ok`.

## Not chosen

* `sysinfo` or another crate: reads command lines and users by default, and costs more than the few files and calls we need.
* `took` in each JSON reply: every client of the API would get it, and it cannot say how long the reply itself waited.
* A push of samples on the node stream: it would grow with what is measured and stand before the chats.
* One-way delays: need equal clocks.
* SQLite, for the reasons of ADR 0019.
