# Working on Netrunner Deck

Work starts from `stage`. Checks: [docs/testing.md](docs/testing.md); the tool chooses them, do not run full sets by habit.

- **Before the first edit**: write down what the task has to meet, and `node scripts/check.mjs start` on its branch, so that the whole task is judged later.
- **Whoever writes the code**: `node scripts/check.mjs run fast` after a finished edit; `run standard` (and `run visual` when the interface changed) before
  handing over, after fixing remarks, and before every push. Hand over the revision, the last line of the checks and OPEN.
- **Whoever reviews**: `node scripts/check.mjs plan standard` first, then the diff and what depends on it, against what the task has to meet. A check marked as
  passed is not run again without a reason (`--again --reason TEXT`); run what is missing or outdated. **Blocking** is a point of the task that is not met or
  a regression that is shown; all else is advice and starts no round. The second look is at the fixes and what they touch, not at everything again.
- **Whoever coordinates**: put the command and the expected last line into each brief. Take each result when it is ready and start what it frees; no worker waits
  for another one, for you or for a file you would have to make. The same dispute again without new proof is yours to decide; a blocker that is not solved
  stays open and is told. No `full` per worker: CI runs it on the final revision, again when that changes, and nothing is merged before `required` is green.
  Tell the user what stayed OPEN.

`node scripts/neutral.mjs` before every push: no real names, hosts, addresses or paths in the repository, in commits or in examples.
