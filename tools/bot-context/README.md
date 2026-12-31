# What is in a bot's context (#226)

Starts the real Claude Code as the server starts a bot, with a made-up home and project full of marks, against a stand-in for the API that keeps every request. No account,
no paid call, nothing of yours is read or written. Seconds; Linux or macOS, with `claude`, git and Node.

    cargo build --manifest-path server/Cargo.toml -p deck-work --example bot_start
    node tools/bot-context/bench.mjs                 # --claude PATH: another version, --keep: leaves its folder and requests.json

The arguments, files and the judgement of `init` come from `deck_constructs::profile` and `deck_work::limited`, the code the server runs, by the example `bot_start`.
Its last line is `PASSED` or `FAILED: N`. It shows, each on a line:

* two bots with different harnesses at once in one project: each has what it named and nothing else; so after a restart and with another version;
* rules of the user and the project still forbid, the ICE hook is asked, the user's own `PreToolUse` hook does not run and that is told;
* refusals by name: a missing Skill or tool, a version that is too old (its number is made up), settings that cannot be read;
* the files of the home and the project have the same hashes afterwards, and of the runs nothing is left, also after a kill.

## Measured (2026-12-31, the same one-word prompt)

The first request, in bytes, of the same made-up home (3 Skills, 2 agents, 5 servers, small texts):

| Claude Code | whole | bot 1: Read, Skill; `skill/review` | bot 2: Read, Grep, Agent; `agent/helper`, `mcp/db` | Read; `mcp/docs` |
|---|---|---|---|---|
| 2.1.50 | 73,893 | 17,120 | 25,253 | 13,639 |
| 2.1.150 | 102,432 | 22,277 | 29,389 | 16,805 |
| 2.1.250 | 116,213 | 12,355 | 18,224 | 10,175 |
| 2.1.300 | 122,557 | 10,838 | 16,948 | 8,440 |
| 2.1.358 | 75,023 | 11,920 | 19,943 | 9,515 |

Marks of the user and the project in it with 2.1.358: 17, 3, 2, 1. Most of the difference is Claude Code's tools (51,470 bytes of the 75,023), not the user's texts, which are tiny here.

## Not measured

* Tokens, money, time, the cache: they need an account. Bytes of one request say nothing about how many a task takes, nor whether the bot does its work as well.
* Connectors of the claude.ai account: what `init` says of them, whether a rule takes away the tools of the others.
* Managed settings of an organisation, Windows, plugins of the user, Claude Code between the versions above.
* The server around it: its own part (`server/src/api/ask.rs`) is started by nothing here.
