# Checks: the numbers to compare with (#154, for #146)

What `scripts/check.mjs run full` took before #155, #156, #157 and #161, at revision `641d387` with no change to the tool. Compare only on the same kind of
machine, in the same state of the cache, and with nothing else running; `report --json` gives the same numbers for later runs.

Machine: Linux x64, 4 cores, 15 GB, Node 22.24.0, Cargo 1.99.1, Zig 0.16.0. One run each. The checks ran one after the other.

- **cold**: no build folder and no downloaded crates, so downloading is in `compile`; `node_modules` was in place.
- **warm**: the same files again with `--again`, everything built before.

| Check | cold: compile, s | cold: run, s | warm: compile, s | warm: run, s |
|---|---|---|---|---|
| neutral | 0 | 0.9 | 0 | 1.0 |
| version | 0 | 0.0 | 0 | 0.0 |
| fmt, all 7 | 0 | 12.3 | 0 | 4.3 |
| typecheck | 0 | 6.3 | 0 | 6.0 |
| ui (1368 tests) | 0 | 27.7 | 0 | 27.3 |
| neutral test | 0 | 8.2 | 0 | 8.1 |
| tauri clippy | 59.3 | 0 | 0.4 | 0 |
| deck-accounts clippy | 13.2 | 0 | 0.1 | 0 |
| deck-agent clippy | 5.5 | 0 | 0.1 | 0 |
| deck-catalog clippy | 1.1 | 0 | 0.1 | 0 |
| deck-constructs clippy | 8.0 | 0 | 0.1 | 0 |
| deck-usage clippy | 3.2 | 0 | 0.1 | 0 |
| deck-work clippy | 4.1 | 0 | 0.1 | 0 |
| tauri test (228) | 93.8 | 10.0 | 0.3 | 10.3 |
| deck-accounts test (150) | 20.2 | 3.9 | 0.1 | 3.8 |
| deck-agent test (353) | 9.6 | 21.9 | 0.1 | 22.1 |
| deck-catalog test (21) | 2.1 | 0.2 | 0.1 | 0.2 |
| deck-constructs test (299) | 13.3 | 27.3 | 0.1 | 27.4, FAILED |
| deck-usage test (24) | 5.6 | 0.8 | 0.1 | 0.7 |
| deck-work test (162) | 8.3 | 1.4 | 0.1 | 1.4 |
| server test | 24.2, FAILED | | 0.3 | 59.9 |
| server check | 13.6, FAILED | | 0.1 | 0 |
| bench check | 12.0 | 0 | 0.1 | 0 |
| **whole run** | 297.1 | 120.9 | 2.4 | 172.5 |

The cold run took 418.2 s by the clock and up to 2.0 GB for its largest process. It is no complete `full`: `server test` and `server check` stopped while
building, because a package Zig needs could not be downloaded there, so their true times are longer. The run also counted as "the files changed during the run",
so none of its 27 passes was kept.

The warm run took 174.7 s by the clock. A test of `deck-constructs` that is known to fail now and then
(`a_crash_right_after_the_last_words_finishes_the_task_without_asking_again`) failed in it after the crate's full time, so the run is `FAILED` and its time is good.
The run before it had all but deck-server built: there `server test` compiled for 59.4 s and `server check` for 28.9 s, with the dependencies in place.
It `PASSED` in 266.4 s, 91.1 s of it compiling and 175.5 s running.

## The batch before

The journal did not exist then. What follows was put together afterwards from the logs of those who worked: one coordinator and 61 workers on one machine.
Sums are over all of them; "by the clock" counts time that overlaps once.

- 19.5 h active in 29.4 h by the clock. For 2.3 % of the active time the logs do not say what happened.
- **Waiting for a lock**: a lock of their own let one heavy command run on the whole machine. On the second day at least one worker waited for it in 11.2 h of
  15.4 h; added up they waited 35 h.
- Heavy commands ran 16.7 h added up, 14.1 h by the clock; 6.2 h of it was `cargo test`.
- Exact repeats, with nothing changed: 0.3 h. The same command again after an edit: 108 times, 1.8 h.
- Heavy commands that failed: 3.6 h.
- Critics: 3.6 h by the clock, 74 reports.
- The end of each wave, from the last but one worker to the last: 3 to 4 min.

**Not known**: how much of the 35 h a parallel run would have saved. Side by side the commands may have run out of memory; nobody measured it.

## One after the other, or beside each other (#155)

The same machine, warm, `run standard` of one change: a line at the end of `src/components/ChatView.tsx`, `server/crates/deck-constructs/src/queue.rs` and
`src-tauri/src/machine.rs`, other text each time, so that 17 checks ran and none was reused. Other heavy work on the machine was held off. Two workers: two worktrees with a build folder
each, both started at once. Memory: the most that all processes of the runs held at one moment, shared pages counted once, looked at about four times a second.

| | by the clock, s | waited for the other run, s | most memory, GB |
|---|---|---|---|
| one worker, `--serial` | 90.4, 92.4, 92.1 | 0 | 2.3-2.5 |
| one worker, beside each other | 58.0, 51.4, 50.6 | 0 | 2.6-2.7 |
| two workers, serial without a common budget, as before #155 | 135.5, 126.6 | not recorded | 3.2-3.3 |
| two workers, `--serial` in the budget | 131.0, 117.2 | 6-7 each | 3.6-4.3 |
| two workers, beside each other | 90.5, 97.6 | 48-64 each, added up over its checks; at most 19 for one | 2.6 |

By the clock 42 % less for one worker and 28 % less for two, so beside each other is the default. The first run of `135.5` may have had a little more to build: the run
that was to warm its second worktree had broken off. By the journal the checks at work never asked for more than 4 cores and 6 GB of the 13 GB there are;
without the budget it was 6 cores.

All 30 checks of `full`, warm, beside each other: 163.0 s, with `server unit` (124.9 s of it), which the numbers above from before #155 do not have. One run.

Two tests now and then fail that are not broken. `sandbox::tests::nothing_of_it_is_left_even_when_a_child_slips_away` (`deck-constructs`) failed in one of the two
trials of two workers without the budget and in one of the two with `--serial` in it. `bridge::server::tests::channels_that_ended_are_forgotten` (Tauri) failed in the
other of these, and in one of three runs of all 30 checks beside each other. In that same run `server test` took 159 s and not 60; why is not known, and
neither the next run nor the two tests side by side by hand showed it again.
