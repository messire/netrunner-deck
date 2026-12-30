# Node-sync bench (#148, #152)

What a start of Deck costs on a slow link, with made-up data and Deck's own connection code. Linux and root; WSL is enough.

    cargo build --release --manifest-path tools/sync-bench/client/Cargo.toml
    RATE=100000 RTT=190 LOSS=0.01 WORK=/tmp/bench \
      tools/sync-bench/run.sh path/to/deck-server path/to/sync-bench base 60 --agents 127 --holds 3

* `link.py`: the link. Real TCP and ssh between two network namespaces; rate, delay, loss and a drop-tail queue. SIGUSR1 cuts it, SIGUSR2 joins it.
* `hosts.py`: N headless agent hosts in one process, with the sizes measured on a busy node. `--state` is what the client expects, `--log` the requests
  and answers that must not be lost.
* `client/`: the client. `base` starts as Deck did before ADR 0017: a subscription for every agent. The modes below start as it does now, with the code of
  `src-tauri/src/node`.
* `run.sh`: all of it, with an sshd of its own. The `claude` it puts on PATH does nothing.

Build the server with `HERDR_BUILD_COMMIT=bench-base`, or give the hosts its id in `BUILD`: a server asks a host of another build to replace itself.

## After ADR 0017

    run() { WORK=/tmp/bench tools/sync-bench/run.sh path/to/deck-server path/to/sync-bench "$@"; }

| What | Command |
|---|---|
| Beside `base`: the same probes and fields | `run node 60 --agents 127 --holds 6` |
| The same with a copy on disk | `run warm 60 --agents 127 --holds 6` |
| A cold start, 5 warm ones, 5 stopped while they synchronize, one after them | `run restarts 20 --agents 127 --holds 3` |
| The link is cut for `CUT` s (20; above 45 the connections die) | `CUT=20 run cut 75 --agents 127 --holds 20 --rate 2` |
| The server starts again | `run server 60 --agents 127 --holds 20 --rate 2` |
| The hosts start again | `run hosts 60 --agents 127 --holds 20 --rate 2` |
| Another epoch, a cursor of 0, a cursor of the future | `run cursor 20 --agents 127 --holds 3` |
| A big transcript opened while the node synchronizes: `first_page` | `run node 30 --agents 1000 --chats 1 --chat-bytes 50000000` |
| 100 pings and 100 first pages, with P3 history and events all the time | `run probes 800 --agents 127 --rate 5` |
| 1000 agents; 10,000 that do nothing | `run node 60 --agents 1000`; `run node 60 --agents 10000 --profile idle --chats 1` |

SECONDS is how long the probes last; `restarts` and `cursor` take what they need. A first page is up to 256 KB, 2.6 s of this link: `probes` ends after 100 of each,
or after SECONDS with the pages it had by then: then `reached` is false in the JSON and the exit status is 3, whatever `failed` says.

* `calls`: `count` are the ones that were answered, `over_15s` the ones that came later than Deck waits or not at all. What met a cut or a restart is counted apart,
  as `…_broken`.
* `synced`: when every agent was there and up to date, with the bytes of the stream and of the link until then. `stream_modes`: how the server answered each stream.
* `check`: at the end the hosts stop their own turns and say what they have (`--truth`), and Deck's state is compared with it and with `--log`. `wrong` has to be 0;
  `by_kind` says what is missing, extra, not told, told twice, lost or done twice. An agent without a turn in this life of its host counts as `without_a_reply`.
* `server.*.sync`: `DECK_SYNC_STATS` of the server, since it began: how long the registry was held, streams, bytes that wait.

These agents are connections without panes. They show what a server's own work costs, not how many real agents a machine holds: each of those has a
terminal, processes and a `claude` of its own. On Linux the number of hosts is bounded by open files (two each, `ulimit -Hn`); 20,000 were fine. Real panes
end earlier, at some 3000, with the system's terminals (`kernel.pty.max`).

The rest of what only a real server shows (requests, inboxes, a claude that restarts, workers, the tree):
`tools/sync-bench/check.py path/to/deck-server [case]`, a few minutes. Without a case all run beside each other.
As root also `full_disk`: the folder of the server on a small tmpfs that is filled.

## The first update of an older server (#160)

    git worktree add --detach /tmp/old 1e8acd6
    (cd /tmp/old/server && HERDR_BUILD_COMMIT=old cargo build --bin deck-server)
    (cd server && HERDR_BUILD_COMMIT=new cargo build --bin deck-server)
    tools/sync-bench/first_update.py /tmp/old/server/target/debug/deck-server server/target/debug/deck-server [case]

No root. `live_*`: the old server hands over, with a queue, a question and a running turn, under a storm of messages, at rest. `fails`:
a wrong checksum, a build that never is ready, then a good one. `stops_*`: a server that stops, as on Windows (`ping` says so, the rest is the old server's
own answer): busy, a message during the look, at rest and by hand. `loses`: what a plain stop of the old one loses. `unknown`: no answer, a host without a link.
