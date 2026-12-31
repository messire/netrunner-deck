# Which checks to run

`scripts/check.mjs` chooses the checks from the diff and runs them. The commands are the usual ones (vitest, cargo, `scripts/visual`), and each of
them still works by hand.

    node scripts/check.mjs plan fast        # what would run, and why
    node scripts/check.mjs run standard     # run it, checks beside each other; --serial: one after the other

| Mode | When | What |
|---|---|---|
| `fast` | after a finished edit | the nearest tests of what changed |
| `standard` | before handing over for review, after its fixes, before a push | everything that imports, reads or is built with what changed, typecheck, fmt, clippy, `neutral` |
| `visual` | besides, when the interface changed | behaviour and pictures of the touched screens beside those of the base; for shared parts all screens, and a sample of them in every look |
| `full` | on the final revision, by CI | all that CI demands: vitest with the Slack bridge, typecheck, Tauri, the `deck-*` crates of `server/crates`, `cargo check` of deck-server and of the bench client, the end tests of tasks (`server/tests/tasks.rs`: a real deck-server with the provider `demo`), the tests inside `server/src` |

The base is what `check.mjs start [--base REF]` wrote down for the branch when the task began, else where the branch left `origin/stage`; `--base REF` for once.
An unknown base means everything. After a pass the plan also lists what changed since then, for the second look at a review; which checks are needed is still judged
over the whole task. Edits that are not committed and new files count. A path no rule knows takes
the whole profile of its folder, or everything. Selection rules: `scripts/check/select.mjs`; a test compares them with the sources.

**The last line is the result**: `standard 3f2a90c1d4 PASSED, 2 of 5 reused, OPEN 1, 12.4 s`. The number is the id of the files as they are, committed or not. A pass
is kept in the git folder for all worktrees, for the files that check rests on (its package and all that is built into it, manifests, lock files, tools, system): an edit
elsewhere leaves it. Where that is not known for certain, the whole tree counts. The same check asked for twice at once runs once, and both get its outcome (not on macOS).
What tests find on the machine itself is in no key: programs on PATH, the C compiler, what the sandbox may do here. After a change of these: `--again --reason`.
`--again` runs anyway. Exit 0 PASSED, 1 FAILED,
3 INCOMPLETE: something could not run here (no Zig, no Chrome, old `node_modules`), nothing changed, or the files changed meanwhile. INCOMPLETE is not a pass.

**OPEN** is what the checks do not show; say it when you hand over:

- `tools/sync-bench`: for the node protocol and what lives through a cut or a restart (ADR 0017). Started by hand, on Linux as root or in WSL, with ip and sshd.
- `tools/sync-bench/first_update.py`: the first update of an older deck-server, with a real old binary (#160). Started by hand, on Linux; Windows' own part (pipes, the
  installer) is shown by nothing.
- `tools/health-bench`: what System Health costs, and what it says of real faults (ADR 0020). Started by hand, on Linux as root, on a machine that does nothing else.
- `tools/bot-context`: what is in the context of a bot with a harness of its own (#226), with the real Claude Code and no account. Started by hand; needs `claude`, takes seconds.
- `tools/orch-check`: the orchestra as a whole on made-up providers (#143), a line for each criterion. With `--server` it starts and kills servers of its own.
- `tools/usage-scenarios`: what fixed pieces of work cost, before and after a saving (ADR 0019). Started by hand, on Linux or in WSL.
- What in `server/src` has no test of its own: named when it changes, listed below.
- The tests of `server/crates/ghostty-vt`: run by nobody, they need Zig. A change there gets `cargo check` of deck-server and the tests inside `server/src`.
- Pictures that differ from the base, failures of behaviour that the base has too, and the other operating system.

Visual needs Chrome or Edge (`CHROME_PATH` for another place) and leaves its pictures in `.local/visual`. deck-server needs Zig 0.16 (`ZIG`).

## Room on the machine

The checks of a run go beside each other, within one budget for all worktrees: every core, and the memory but 2 GB. What each needs is written in
`scripts/check/budget.mjs`; when it has been built and only its tests are left, it gives back what those do not need. Runs stand in one line, each with one check at a
time, and nobody goes past: a big check is not starved by small ones, nor a short run by the many checks of a long one. Whoever ends, fails or is killed frees
its room, since the system holds it for the process; there is no lock file and nothing to clean up. Time limits count from the start of the command, not from the line.

- What builds in the same folder goes one after the other: Cargo would lock it anyway, and whoever waits for that lock would hold room. The next one builds as soon as
  the tests of the one before have started.
- Tests that share a process or an environment stay on one thread, as before (`server test`, `server unit`). Two `visual` in one worktree take turns.
- `--serial` runs one check after the other, in the same budget. Then each says what it does as it goes; otherwise a check prints all of its lines at its end.
- `waiting` in the journal is waiting for other runs. That a check stands behind others of its own run is not counted.
- A run ended with `kill -9` on Linux frees its room at once, but the command it had started goes on without any: end that too.
- On macOS the system has no such names, so only the checks of one run share the room. Windows and WSL on one machine do not see each other.

Do not put `check.mjs` into a lock or queue of your own, `deck-server work heavy` included: that is for other heavy commands. Its places are files, need no server and free
themselves too, but it needs the program `deck-server`, which CI and a plain checkout do not have before these checks have built it; a place is for a whole command
whatever it takes, one for four cores, so one command at a time on such a machine; and who waits is served in no order.

## A task from hand to hand

1. **Before**: what it has to meet is written down (the issue's list will do), and `check.mjs start` is run on its branch.
2. **Handing over**: the revision, the last line of `standard` (and `visual`), OPEN, and what was not tried.
3. **Review**: `plan standard`, the diff, what depends on it. A check that passed counts; running it again needs a reason, which the journal keeps. A blocking remark names
   the point that is not met or shows the regression. Advice starts no round.
4. **After the fixes**: these and what they touch, nothing else. The same dispute without new proof goes to whoever coordinates, who decides; a blocker that is
   not solved stays open.
5. **Taking over**: each task when it is ready, not when all are. On the final revision CI runs `full`, and again when that revision changes.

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

## The tests inside `server/src`

    cd server && cargo test --locked -p deck-server --bin deck-server -- --test-threads=1

They came with the fork, most of them Herdr's, some 80 of Deck's own (`deck_server`, `api`, `app/api/plugins`), and did not build in it until #159. They need Zig.
`check.mjs` runs them as `server unit`: in `full`, and in `standard` when `server/src`, `server/vendor`, their fixtures, `ghostty-vt` or `deck-agent` changed.
**One thread**: they share one process, and many set its environment (`PATH`, `HOME`, sockets), so side by side now and then one fails that is not broken.
On Linux 2,774 tests: 2,765 run, 9 ignored. On four cores: 126-129 s on one thread, three runs of three green; 45-47 s on four, where one failed in two runs of
four (`PATH` of another test). The build: 105 s from nothing, 12 s after an edit of `api/agent.rs`. For Windows they are known to compile, as far as `cargo check` says;
whether they pass there CI shows first.

What Deck has in there besides the way of a task (`server/tests/tasks.rs`) and the crates' own tests: a command runs once, what a cut connection did not
deliver comes first in the next one, an answer to an open question (HOLD) counts once and is for the host that asked (`api/agent.rs`, `order_tests`), what a host
leaves for the next one and what it takes up (`api/agent/leave.rs`, `deck_server/agent_host.rs`).

**Not run**, marked `#[cfg(herdr_tree)]`, which nothing sets:

| Tests | Why |
|---|---|
| `raw_input` 3, `input::parse` 3, `detect` 5, `protocol::endpoint` 2, `server::client_commands` 1 | their recordings (keyboards of terminals, a process list, frozen messages of Herdr's protocol) are not in the fork; made-up ones would only repeat the code |
| `api::schema` 1 | compares with a file of Herdr's documentation |
| `server::headless` 1, `server::render_scale_benchmark` 2 | need Herdr's TUI client, which deck-server leaves out |
| `cli::plugin` 1, `cli::worktree` 1 | need a CLI that speaks to another machine; deck-server has none |

Nine more are `#[ignore]`d by Herdr: seven measure by hand, two want a D-Bus daemon. The saved sessions and the plugin in `server/tests/fixtures` are made up.

**No test of its own**: `api/node.rs` and `api/node/`, `api/agent/runs.rs`, `api/agent/watch.rs`, `api/transcript/pages.rs`, `deck_server/` `construct.rs`, `task.rs`, `work.rs`,
`role.rs`, `harness.rs`. Their rules are in the crates and tested there; how they are put together only `tasks.rs`, `tools/sync-bench` and `tools/orch-check` show, in part.
