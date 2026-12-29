# What fixed pieces of work cost (#129)

Six scenarios on a real deck-server with a made-up `claude`, to measure a saving before and after (docs/adr/0019-usage.md). Linux (WSL is enough), Python 3.8,
git. Start it from a terminal outside Deck. No Claude, no Slack; nothing of the user's is read.

    cargo build --release --manifest-path server/Cargo.toml -p deck-server
    python3 tools/usage-scenarios/run.py server/target/release/deck-server --out before.json
    python3 tools/usage-scenarios/run.py compare before.json after.json

Names after the binary pick scenarios. Of one that did not come to its end `ok` is false, `why` says it, and its folder is kept and named.

| | Scenario | Events | Reviews |
|---|---|---|---|
| S1 | MAIN with three workers, one with two subagents, one that fails | 3 | |
| S2 | a change, its review, the fixes, the recheck | 4 | 2 |
| S3 | a task out of Slack, its answer in the bot's voice (the calls the plugins make) | 1 | |
| S4 | a bot looks 20 times, no news | 0 | |
| S5 | the same with one event | 1 | |
| S6 | one chat over a restart, a new `claude`, a compaction, a resume, a second copy of its transcript | 0 | |

For each: `calls`, `tokens` (`in`, `out`, `cr` read from the cache, `cw` written to it), `time_s`, `events_seen`, `events_twice`, `reviews`, `first_reviews`.
`compare` ends with 1 when events or reviews became fewer, an event was told twice, or a scenario did not come to its end. In S6 `server` is what
`deck.usage.report` counts; it has to have the same calls.

## What it does not show

* **Not quality, and not what a model would do.** The made-up `claude` follows rules (`claude.py`): MAIN reads a turn with `work result` unless the signal has the
  verdict and the end of the reply; whoever rechecks reads every file unless the message has a diff. A real model may read it all the same. That needs real turns.
* Tokens are the length of the conversation, 4 characters a token; the system prompt is only what Deck adds. `time_s` is the server's and the waits', with 0.2 s a call.
* S6 starts `claude` again as a switch of the account does, it does not switch one, and it copies the transcript on one node.

`python3 tools/usage-scenarios/test_count.py` checks the counting on files, in a moment.
