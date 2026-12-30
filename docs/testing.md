# Which checks to run

`scripts/check.mjs` chooses the checks from the diff and runs them. The commands are the usual ones (vitest, cargo, `scripts/visual`), and each of
them still works by hand.

    node scripts/check.mjs plan fast        # what would run, and why
    node scripts/check.mjs run standard     # run it

| Mode | When | What |
|---|---|---|
| `fast` | after a finished edit | the nearest tests of what changed |
| `standard` | before handing over for review, after its fixes, before a push | everything that imports, reads or is built with what changed, typecheck, fmt, clippy, `neutral` |
| `visual` | besides, when the interface changed | behaviour and pictures of the touched screens beside those of the base; for shared parts all screens, and a sample of them in every look |
| `full` | on the final revision, by CI | all that CI demands: vitest with the Slack bridge, typecheck, Tauri, the `deck-*` crates of `server/crates`, `cargo check` of deck-server and of the bench client, the end tests of tasks (`server/tests/tasks.rs`: a real deck-server with the provider `demo`) |

The base is where the branch left `origin/stage` (`--base REF` for another). Edits that are not committed and new files count. A path no rule knows takes
the whole profile of its folder, or everything. Selection rules: `scripts/check/select.mjs`; a test compares them with the sources.

**The last line is the result**: `standard 3f2a90c1d4 PASSED, 2 of 5 reused, OPEN 1, 12.4 s`. The number is the id of the files as they are, committed or not. A pass
is kept in the git folder for all worktrees and used again only for the same files, command, packages and system; `--again` runs anyway. Exit 0 PASSED, 1 FAILED,
3 INCOMPLETE: something could not run here (no Zig, no Chrome, old `node_modules`), nothing changed, or the files changed meanwhile. INCOMPLETE is not a pass.

**OPEN** is what the checks do not show; say it when you hand over:

- `tools/sync-bench`: for the node protocol and what lives through a cut or a restart (ADR 0017). Started by hand, on Linux as root or in WSL, with ip and sshd.
- `tools/orch-check`: the orchestra as a whole on made-up providers (#143), a line for each criterion. With `--server` it starts and kills servers of its own.
- `tools/usage-scenarios`: what fixed pieces of work cost, before and after a saving (ADR 0019). Started by hand, on Linux or in WSL.
- The tests inside `server/src`: they came with the fork and do not build in it (fixtures and the client were left out). They would need Linux and Zig. Changes there
  are covered by `cargo check`, by the tests of the crates and by `server/tests/tasks.rs` only.
- The tests of `server/crates/ghostty-vt`: run by nobody, they need Zig. A change there gets `cargo check` of deck-server only.
- Pictures that differ from the base, failures of behaviour that the base has too, and the other operating system.

Visual needs Chrome or Edge (`CHROME_PATH` for another place) and leaves its pictures in `.local/visual`. deck-server needs Zig 0.16 (`ZIG`).

## Where the time went

Every `run` writes down what it does when it begins and when it ends it, in `deck-journal` of the git folder: one file per run, for all worktrees, for 30 days
and at most 2000 files or 20 MB. It holds names of checks, reasons, ids, times and results; no output, no commands, no environment, no absolute paths. Nothing is sent.

    node scripts/check.mjs run standard --task 154 --batch checks --role implementer
    node scripts/check.mjs run standard --again --reason "the server was restarted"
    node scripts/check.mjs note start review --task 154 --batch checks --role critic
    node scripts/check.mjs note end review --task 154 --batch checks --role critic --result remarks
    node scripts/check.mjs report --batch checks          # or --task 154,155, --since 2026-01-31T09:00Z, --json

`DECK_CHECK_TASK`, `DECK_CHECK_BATCH` and `DECK_CHECK_ROLE` say the same for a whole session. A run without them counts too, as `no task`. What no check shows
is noted: `work`, `review` and `wait`, begun and ended, or afterwards from a file with `note import FILE` (`-` for standard input), a line for each interval:
`{"kind": "review", "task": "154", "role": "critic", "from": "2026-01-31T09:00:00Z", "to": "2026-01-31T09:20:00Z"}`. Import only times that something confirms.

**Calendar** is the time during which something ran, **added up** is all of it: two runs of a minute at once are one minute and two. **Unknown** is time nobody
recorded, not a pause; **only waiting** is time when all that is known was waiting. A run that was killed is listed as UNFINISHED and counts up to its last sign of life.
REPEATS are checks that had been run before, for the same key or in the same task, with what they cost and why. The numbers to compare with: [plan/checks-baseline.md](plan/checks-baseline.md).

`build.yml` runs all of `full` for every pull request, on the merged result. Its job `required` is green only when all the others are.
