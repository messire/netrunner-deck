# Acceptance of the bots (#67, #120, #122)

The whole way with real servers, again and again: made-up sources, a made-up `claude`, a place of the scenario's own to write to. Nothing goes out,
nothing of the user's is read but one thing: while it migrates, the server runs `crontab -l` of the real user, read only. Linux (WSL is enough; kernel 5.13 for the walls), Python 3.8, **debug** builds: only those have a clock that can be put ahead.
Start it from a terminal outside Deck.

    cargo build --manifest-path server/Cargo.toml -p deck-server
    git worktree add ../older v0.26.0-preview.15   # the last release from before the migration, for --before
    cargo build --manifest-path ../older/server/Cargo.toml -p deck-server
    python3 tools/bots-acceptance/accept.py server/target/debug/deck-server --before ../older/server/target/debug/deck-server --out results.json

Without `--before` the older server is the same build with the migration switched off, and `back` and `mixed` are left out: `"skipped": true` in the results, without an `ok`. Names after the
binary pick scenarios. A folder of one that failed is kept and named, with the server's log and `calls.jsonl`, every call of `claude`.

| Scenario | What it shows |
|---|---|
| `review` | one review a revision: repeated event, restart, pause, resume; calls of Claude counted |
| `watch` | a standing look at a channel: questions and other messages, the source away for a while |
| `upgrade` | eight bots of before under the new server: duties, rights, cursors and writes before and after; a second start; undo |
| `killed` | the same with kill -9 eight times on the way |
| `back` | to the older server and forward again |
| `night` | three tasks at a time, a call held by ICE, a restart, eight hours, the answer in the morning, a look back |
| `nodes` | the same bot on two nodes, one away at first |
| `mixed` | a bot of contract 2 on an older server |

`python3 tools/bots-acceptance/test_accept.py` checks in seconds, without a server, that all of it starts.

Not in here: a MAIN that makes a bot from a wish, a real Claude, GitHub or Slack, Deck's window, `deck-server update` itself, Windows and macOS.
