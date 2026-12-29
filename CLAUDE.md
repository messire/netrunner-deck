# Working on Netrunner Deck

Work starts from `stage`. Checks: [docs/testing.md](docs/testing.md); the tool chooses them, do not run full sets by habit.

- **Whoever writes the code**: `node scripts/check.mjs run fast` after a finished edit; `run standard` (and `run visual` when the interface changed) before
  handing over, after fixing remarks, and before every push. Put the last line and OPEN into the report.
- **Whoever reviews**: `node scripts/check.mjs plan standard` first. A check marked as passed for this state is not run again; run what is missing or
  outdated, or what you doubt (`--again`). A result with another state id says nothing about this code.
- **Whoever coordinates**: put the command and the expected last line into each brief. No `full` per worker: CI runs it on the final revision, and nothing is
  merged before `required` is green. Tell the user what stayed OPEN.

`node scripts/neutral.mjs` before every push: no real names, hosts, addresses or paths in the repository, in commits or in examples.
