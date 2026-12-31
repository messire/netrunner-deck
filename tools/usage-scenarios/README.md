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

## What was measured (2026-12-31, Linux, debug builds, other work on the machine)

Before: `80e3f72`, where these scenarios began. After: with all that came since; none of it was made to save tokens. S6 before is not whole: the server
listed the last call of a conversation only ten minutes after its file rested, which is mended since.

| | Calls | Tokens before | Tokens after | Time, s | Events seen / twice | Reviews |
|---|---|---|---|---|---|---|
| S1 | 18 → 18 | 33,124 | 33,508 (+1.2%) | 14.6 → 14.5 | 3 / 0 | |
| S2 | 22 → 22 | 114,971 | 115,546 (+0.5%) | 26.1 → 26.3 | 4 / 0 | 2 → 2 |
| S3 | 7 → 7 | 9,994 | 10,166 (+1.7%) | 22.5 → 22.5 | 1 / 0 | |
| S4 | 0 → 0 | 0 | 0 | 219.5 → 220.3 | 0 / 0 | |
| S5 | 1 → 1 | 178 | 178 | 220.0 → 220.2 | 1 / 0 | |
| S6 | 10 → 10 | 29,959 | 29,959 | – → 22.2 | 0 / 0 | |

The rise is the longer words a MAIN is given at its start. A look without news already costs nothing.

**Tried and not kept**: the end of the worker's reply in the signal itself, so that MAIN need not call `work result`. S1 18 → 15 calls and 33,508 → 27,524
tokens, S2 22 → 18 and 115,546 → 105,355, S3 7 → 6 and 10,166 → 8,684, with all events and reviews. Nearly all of that is read from the cache: at the
list price of Opus 5.6 it is 1.6%, 1.2% and 1.0%. Whether a real model then leaves the call out is not known. And it is no small change: the server and Deck
find events by their marks anywhere in a signal, so a worker's words with such a mark in them would acknowledge an event nobody read. In a MAIN with a long
conversation each call left out saves more; that has to be measured with real turns first.
