# Health bench (#170, ADR 0020)

What System Health costs a server and the calls of a person on a slow link, and what it says of faults that are really there. Made-up data, a real server,
real ssh, and Deck's own engine. It stands on [sync-bench](../sync-bench/README.md): its link, its agent hosts and its client.

Linux and root, with `ip`, `ssh` and `sshd` (Debian: `iproute2 openssh-client openssh-server`; no service has to run). Zig for the server.

    (cd server && HERDR_BUILD_COMMIT=bench cargo build --release --bin deck-server)
    cargo build --release --features desk --manifest-path tools/sync-bench/client/Cargo.toml
    S="--server server/target/release/deck-server --client tools/sync-bench/client/target/release/sync-bench"
    python3 tools/health-bench/bench.py all --desk $S --out /tmp/health.json
    python3 tools/health-bench/faults.py $S --out /tmp/faults.json
    python3 tools/health-bench/test_health.py      # a second, no root: nothing passes by silence

**On a machine that does nothing else, and with release builds.** One run at a time: a lock sees to it. Both take away their processes, namespaces, swap and
cgroups at the end, after a failure, Ctrl-C and SIGTERM too; after a SIGKILL the next start does it.

Exit status of both: 0 all PASS, 1 a FAIL, 3 no FAIL but something **OPEN**: not shown, or not measured. OPEN is no pass.

## What it costs: `bench.py`

| Mode | |
|---|---|
| `off` | `{"collect": false}` in `health.json`, no beats |
| `background` | the server collects, a beat every 15 s |
| `view` | and `deck.health.read` every 5 s on P4, from the cursor |
| `detail` | and the lease of the detailed mode |

Every mode has a link, a server, hosts and a client of its own. All four run at the same time, so that they have the same machine, and change places with every
repetition; `--one-by-one` runs them after each other instead. The link is 100 KB/s each way, 190 ms, 1 % loss (`--rate --rtt --loss`).

| What | Command |
|---|---|
| The modes with 0 and 100 agents | `bench.py modes --desk $S --agents 0,100 --seconds 60 --reps 4` |
| And while a big transcript loads (P3) | the same with `--history` |
| No Deck: rows without a gap, bytes on disk a day | `bench.py closed --desk $S --closed 640` |
| The link is cut and comes back: the rows of the cut come after it | `bench.py cut --desk $S --cut 60` |
| All of these, and the modes without loss | `bench.py all --desk $S` |
| The table and the verdicts of a result again | `bench.py report /tmp/health.json` |
| Try the program itself with a server that has no `deck.health.*` | `bench.py modes --fake $S --agents 0 --seconds 6 --reps 2` |

`--out FILE.json` has every figure, the table is beside it as `.md`. Without `--desk` the client's own small reader sends the same calls and counts their payload;
with it they are Deck's own, and only the difference of the link shows them.

Limits, on the server with one client: 0.5 % of a core, 20 MiB, 1 KiB/s and 5 MiB a day; in detail 2 %, 50 MiB, 5 KiB/s and 30 MiB. For pages and pings
p95(mode) ≤ p95(off) + the larger of 5 % and 10 ms.

* A verdict is of the 95 % interval of the repetitions, not of the mean: all of it within the limit is PASS, all of it above FAIL, anything else OPEN. More
  `--reps` and `--seconds` make it narrower. For a p95 repetitions are resampled, and the calls in them.
* `off … its repetitions differ by`: how far `off` is from itself. A difference below that says nothing.
* With 1 % loss the p95 is a packet sent again, a matter of luck. That is why `all` has the modes without loss too: there it repeats within a few ms.
* A machine more than 60 % busy is a line of its own, OPEN: its figures prove nothing, whatever stands above it.
* No verdict on the link beside a history: it is full in every mode.
* Disk needs two batches, 5 minutes apart: `--closed` of 640 s or more.

## What it says: `faults.py`

`faults.py --list` has all cases with their length; name some to run only these. Each has a quiet time, the fault and a time after it, and says which event of
the node and which finding of Deck it wants, **and what must not be claimed**. The JSON has every finding of a case, also those nobody asked for.

| Cases | |
|---|---|
| `calm` | nothing may be found |
| `rtt`, `poor`, `cut` | a slow, a bad and a dead link: the network, and no side of it |
| `net_here`, `net_there`, `net_both` | drops at the interface of one side, of the other, of both: that side is named |
| `net_here_p4`, `net_there_p4`, `cpu_p4` | the same while P4 is blocked: the beat alone has to be enough |
| `queue`, `handler`, `window` | a client that takes no events, a slow handler, a late window |
| `rss` | a big process without pressure: no `memory` |
| `cpu_outside`, `cpu_agent` | busy processes of nobody and of an agent: who it was |
| `memory`, `disk` | processes that wait for swap, and for a disk |
| `mixed` | three at once |

The first ones run beside each other (`--at-once`), those of the whole machine alone after them. Without `--features desk` in the client only events of the node
are judged; findings are OPEN.

The machine is never filled. `memory` swaps in a cgroup of its own, to 256 MB of compressed memory that is made for it, with the limits of `mem_avail` lowered in
its `health.json`; `disk` is a limit on the writes of a cgroup (v1, `memory` and `blkio`). What a case cannot have here is OPEN.

## What this does not show

* A machine that really runs out of memory, a disk that really is slow (`disk_lat_us`) or full, a window that hangs: `window` only says so.
* `net_err`: without netem only drops can be made at an interface.
* Two machines. Deck and the node share processor, memory and disk here, so such a fault is found on both sides; only the network is apart.
* A slow handler alone: it is made with a slow disk, and `disk_slow` may be found beside it.
* Other work on the machine is found as well, as it should be. A CPU case with a second busy program beside it is OPEN: then Deck names nobody.
* Windows, macOS, and agents with real terminals (see sync-bench).
