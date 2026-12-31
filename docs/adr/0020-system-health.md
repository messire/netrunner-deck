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

### Processes

The roots are known by what the server started, never by a command line: its own process, and for each headless pane the pid of its host. A tree is the root and its
descendants; a root inside another tree starts its own. So a process is in one tree or in `other`. A process is `(pid, start time)`: a pid used again is
another process without a base. Of processes outside only the file name of the program is told, never arguments or a path. Traffic of the network is the
machine's; no process is said to have made it.

### A call taken apart

    slot | send | [ request ... bridge: reply ready ] | out | rest | parse

| Part | Measured by | What |
|---|---|---|
| `slot` | Deck | waited for a place among the calls of its priority |
| `send` | Deck | from handing over the request to its last byte leaving Deck's outbox |
| `serve` | bridge there | from the whole request being there to the socket's end of reply |
| `out` | bridge there | from then until the last byte left the bridge's outbox: other channels before it, and waiting for credit |
| `rest` | Deck, reckoned | whole time less the four above: the way there and back and what nobody measured. **Never called a direction** |
| `parse` | Deck | reading the reply |

`serve` and `out` come with the channel's own closing frame: `{"c":N,"close":true,"t":[serve_us,out_us,queued_bytes,oldest_ms]}`. The channel's number is the
correlation; it is forgotten with the channel. An older bridge sends no `t`: that call has no parts (`unsplit`), only its whole time. Only durations travel, so the clocks of the two need
not agree. The parts of each call are taken from each other before any percentile is made.

Inside `serve` the server keeps its own: `wait` (accepted until handled, and the queue of the app thread), `run`, `write`, per group of methods. These are not tied to one
call of Deck's; the handler rule uses them.

Durations go into histograms with four buckets per octave from 64 us to 134 s (`Hist`), so a percentile is right to a fifth, and two of them add up. They are kept per
minute, part and **group** of methods (a fixed list, `group_of`). A call without an answer counts when it times out or is cancelled, and while it is open as
`open_oldest_ms`. A percentile is always given with its number of calls, and none is given for fewer than 5.

### History

In memory: the last 15 minutes as measured. On disk (`health/` beside `usage/`; Deck: in its data folder): the same 15 minutes, and minutes for 24 hours and quarters of an hour for 7
days, each as `[min, max, mean, n]` per column, with the histograms of that time. A step in between is added up when it is read. At most 32 MB. One thread
measures; another one writes, once a minute, through a queue of bounded length: when the disk hangs, measuring goes on and what could not be written is a gap. A last line that is broken is
left out. A full disk stops the writing, not the server.

### On the way to Deck

* **The brief**, P0: `deck.health.pulse {iface?}` every 15 s for each connected node over `talk` → `{b:[…]}`, at most 96 bytes, made of the last finished sample: nothing waits
  for a measurement. It is what gives round trip, jitter and missed beats, and what is known while the rest is stuck.
* **Everything else is P4**, only while the screen is open: `deck.health.read {series?, run?, after?, from?, to?, step, max}`. By cursor (`run`, `seq`), so only
  what is missing is fetched; pages of at most 16 KB; cancelled when the screen closes. The server gives all clients together 1 KiB/s with 48 KiB at once (detail: 5
  KiB/s); a reply above that is `{wait_ms}`.
* A server that does not know `deck.health.*` is asked once per connection. Its usage stays available.

### Diagnosis

Rules without a model, in `rules.rs`: a column over a limit for so long begins an event, under a lower limit for so long ends it; a repetition within a while is the same
event. An event keeps its beginning, peak, end, the figures that prove it and the top processes before and at the peak. The server runs those of its node
without a Deck, Deck those of `desk` and `link`. `diagnose.rs` lays both sides beside each other: findings with their figures, what else it could be, and how sure. It
says a side of the network only when that side's own interface shows errors or losses; a slow round trip alone is `transport, side unknown`. Data that is old or missing
proves nothing, and without data the answer is `unknown`, never `ok`.

## Not chosen

* `sysinfo` or another crate: reads command lines and users by default, and costs more than the few files and calls we need.
* `took` in each JSON reply: every client of the API would get it, and it cannot say how long the reply itself waited.
* A push of samples on the node stream: it would grow with what is measured and stand before the chats.
* One-way delays: need equal clocks.
* SQLite, for the reasons of ADR 0019.
