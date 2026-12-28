# Node-sync bench (#148)

What a start of Deck costs on a slow link, with made-up data and Deck's own connection code. Linux and root; WSL is enough.

    cargo build --release --manifest-path tools/sync-bench/client/Cargo.toml
    RATE=100000 RTT=190 LOSS=0.01 WORK=/tmp/bench \
      tools/sync-bench/run.sh path/to/deck-server path/to/sync-bench base 60 --agents 127 --holds 3

* `link.py`: the link. Real TCP and ssh between two network namespaces; rate, delay, loss and a drop-tail queue. SIGUSR1 cuts it, SIGUSR2 joins it.
* `hosts.py`: N headless agent hosts in one process, with the sizes measured on a busy node. `--state` is what the client expects, `--log` the requests
  and answers that must not be lost.
* `client/`: the client. `base` starts as Deck did before ADR 0017: a subscription for every agent.
* `run.sh`: all of it, with an sshd of its own. The `claude` it puts on PATH does nothing.

Build the server with `HERDR_BUILD_COMMIT=bench-base`, or give the hosts its id in `BUILD`: a server asks a host of another build to replace itself.
