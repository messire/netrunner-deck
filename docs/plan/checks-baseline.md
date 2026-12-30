# Checks: the numbers to compare with (#154, for #146)

What `scripts/check.mjs run full` took before #155, #156, #157 and #161, at revision `641d387` with no change to the tool. Compare only on the same kind of
machine, in the same state of the cache, and with nothing else running; `report --json` gives the same numbers for later runs.

Machine: Linux x64, 4 cores, 15 GB, Node 22.24.0, Cargo 1.99.1, Zig 0.16.0. One run each. The checks ran one after the other.

- **cold**: no build folder and no downloaded crates, so downloading is in `compile`; `node_modules` was in place.
- **warm**: the same files again with `--again`. Not measured yet.

| Check | cold: compile, s | cold: run, s | warm: compile, s | warm: run, s |
|---|---|---|---|---|
| neutral | 0 | 0.9 | | |
| version | 0 | 0.0 | | |
| fmt, all 7 | 0 | 12.3 | | |
| typecheck | 0 | 6.3 | | |
| ui (1368 tests) | 0 | 27.7 | | |
| neutral test | 0 | 8.2 | | |
| tauri clippy | 59.3 | 0 | | |
| deck-accounts clippy | 13.2 | 0 | | |
| deck-agent clippy | 5.5 | 0 | | |
| deck-catalog clippy | 1.1 | 0 | | |
| deck-constructs clippy | 8.0 | 0 | | |
| deck-usage clippy | 3.2 | 0 | | |
| deck-work clippy | 4.1 | 0 | | |
| tauri test (228) | 93.8 | 10.0 | | |
| deck-accounts test (150) | 20.2 | 3.9 | | |
| deck-agent test (353) | 9.6 | 21.9 | | |
| deck-catalog test (21) | 2.1 | 0.2 | | |
| deck-constructs test (299) | 13.3 | 27.3 | | |
| deck-usage test (24) | 5.6 | 0.8 | | |
| deck-work test (162) | 8.3 | 1.4 | | |
| server test | 24.2, FAILED | | | |
| server check | 13.6, FAILED | | | |
| bench check | 12.0 | 0 | | |
| **whole run** | 297.1 | 120.9 | | |

The cold run took 418.2 s by the clock and up to 2.0 GB for its largest process. It is no complete `full`: `server test` and `server check` stopped while
building, because a package Zig needs could not be downloaded there, so their true times are longer. The run also counted as "the files changed during the run",
so none of its 27 passes was kept.

## The batch before

About 16 hours by the clock. The journal did not exist then, so where they went is unknown until something else confirms it. Confirmed facts:

- none written down yet
