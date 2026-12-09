# OR-06: benchmark on the real subscription

Run 2026-12-09 on d9d86b5 with `server/scripts/orch_bench_real.py`
(Claude Code 2.1.336, Team plan, billing checked `subscription` before every
run). Raw results: [or-06-benchmark-2026-12-09.json](or-06-benchmark-2026-12-09.json).

## Setup

Four controlled tasks, each run in a fresh copy of its folder:

| task | what the agent must do |
|---|---|
| fix-test | fix two bugs in `calc.py` so the test passes, without touching the test |
| big-log | find the one failed payment's request id in a 12 000-line (700 KB) log |
| slow-build | fix three errors in `config.json` for a build that takes 20 s to say it failed |
| multi-part | implement three functions and add a usage section to the README |

Two modes with the same agent, model and settings (each session's default),
the same goal and files, and the same permissions: edits allowed; Bash, web
and subagents denied by the folder's project settings, so neither mode runs
anything itself and nobody is asked.

* **baseline**: Deck's `minimal` workflow, one task, no checks. This is the
  same as asking the agent once.
* **orchestrated**: an executor, Deck's checks, then a critic and a judge,
  each in its own session.

Every mode ran each task 3 times, 24 runs in all, and the order of the modes
alternated per repeat. After each run the script ran the task's checks itself
and confirmed the protected files were unchanged. That is the independent
verdict.

## Results (medians of 3)

| task | mode | passed | time, s | turns | output tokens | handoff, bytes |
|---|---|---|---|---|---|---|
| fix-test | baseline | 3/3 | 16 | 1 | 840 | 1047 |
| fix-test | orchestrated | 3/3 | 30 | 3 | 1412 | 3565 |
| big-log | baseline | 3/3 | 14 | 1 | 617 | 718 |
| big-log | orchestrated | 3/3 | 46 | 3 | 2872 | 3437 |
| slow-build | baseline | 3/3 | 14 | 1 | 730 | 1036 |
| slow-build | orchestrated | 3/3 | 54 | 3 | 1443 | 3653 |
| multi-part | baseline | 3/3 | 20 | 1 | 1579 | 1504 |
| multi-part | orchestrated | 3/3 | 38 | 3 | 2548 | 4909 |

* Every orchestrated run was approved in round 1: 1 executor, 1 critic and 1
  judge turn.
* There were no stops on the limit, no permission waits and no manual
  interventions.
* Usage was reported for every turn. Input tokens are only the uncached part
  the agent reports (6–28 per run); cached context is not reported, so the
  full input cost is unknown.

## What it shows

On these tasks both modes always succeeded. Orchestration therefore brought
no gain in success rate, and it cost 2–3.5 times the time, 3 times the turns
and 1.6–4.7 times the output tokens.

What it adds is a verdict that does not rest on the executor's word: Deck ran
the checks, and a separate critic and judge approved the checked revision.
The baseline's "answered" still needs the user's review.

The benefit claimed for orchestration, catching a wrong answer the executor
would hand in, did not occur here, because the baseline never failed. It
stays unproven until harder tasks are tested.

Deck's handoff is the context Deck itself sends (0.7–4.9 KB). It is not a
measure of the agent's whole context or of subscription use.

## Limits

* The tasks are small, and so is the sample: 3 runs per cell. Only Windows
  was tested, with one agent version and one account.
* Model and effort are the session defaults in both modes. They were not
  pinned explicitly.
* Neither mode could run commands, so this does not measure an agent that
  runs its own tests.
