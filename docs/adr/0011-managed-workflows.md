# ADR 0011: Managed workflows: executor, Deck's checks, critic and judge

Status: accepted, 2026-12-09 (OR-05 implemented on branch `agent-runtime`)

## Decision

A workflow is an opt-in way to run one goal through roles. Each role is an
ordinary managed task (OR-02) in its own Claude session, so each has its
own conversation, context, turn limit and billing gate. Deck, not a model,
decides what happens next and when the result counts as done.

* Profiles. `minimal`: one executor task; it ends `answered` and the user
  reviews the answer. `managed`: the executor, then the required checks
  (OR-04); a failed check goes back to the executor for a fix.
  `orchestrated`: executor, checks, critic, judge.
* Sessions. Every role names its own pane; two roles in one pane are
  refused. All of them must work in the same folder and use the same
  subscription account (the hashed identity, OR-01), checked at creation.
* Isolation of roles. The critic and judge never see the executor's
  conversation. Their goals hold only the user's goal and rules, the round's
  file list with hashes, the revision, the check results and, for the
  judge, the critic's findings as Deck classified them. They read the files
  themselves.
* Rounds. A round is: executor turn, then Deck reads the result files
  (path, sha256, size) and derives a revision (a digest of them), then runs
  the required checks with the executor task's context. A result file that
  changes while the checks run counts as a failed check. A round whose
  files equal the previous round's ends `blocked` (no progress) before the
  critic runs: its earlier findings would otherwise be judged again without
  them. Without listed files this rule does not apply. A missing file or a
  failed check skips the critic and judge and starts a fix round with the
  failure in the executor's goal.
* Evidence. The critic answers in a fixed JSON form. A finding is proven
  only if Deck verifies it: a required check that failed in this round, or
  an exact quote found in the named file at this round's revision. Other
  findings are kept as unproven and shown as such; they do not block.
* Approval. Deck approves only when all hold: every required check passed;
  the judge's verdict names this round's revision; the files are unchanged
  since the checks; every proven finding of the round is dismissed by the
  judge with a reason. A rejection or an open proven finding starts the
  next round, whose executor goal lists what to fix. An unreadable verdict
  ends `blocked`.
* Budgets. Rounds (default 3, at most 10), turns per role task (default 2),
  wall time (default 4 h, checked at every step and by the driver while a
  role works or waits; the working role's task is cancelled). Running out
  ends `partial`: the last result stands, not approved.
* Subscription. A role task that waits for the subscription (OR-01) puts
  the whole workflow in `waiting`; no other role starts. `resume` starts
  that task again and the billing gate decides. An uncertain turn ends the
  workflow `blocked`; nothing is sent again by itself. A failed or
  cancelled role task ends it `failed` or `cancelled`.
* Journal. `workflows.jsonl` under the orchestrator folder, written before
  each action (`role_intent` before a task is created, then `role_task`).
  After a restart, an intent with a task in the engine is adopted; an
  intent without one is retried (`role_retried`), never duplicated. Late or
  duplicate task events are ignored by task id.
* API: `deck.orch.workflow.create|get|list|cancel|revise|resume`. `revise`
  changes the goal or rules for the next role turn. The ORCH panel creates
  workflows (profile, goal, rules, files, checks, critic and judge
  sessions), and shows stage, rounds, checks, findings, verdict and log.

## Why

The executor cannot judge its own work, and a model's "looks good" is not
evidence. Keeping the decision in Deck, with checks and quotes Deck can
verify against hashed files, makes a false approval need a failure of
Deck's own checks, not just a persuasive answer. Separate sessions keep a
critic from inheriting the executor's reasoning and keep every turn under
the same subscription gate.

## Limits

* A role's turn count is bounded per task; the model's context size and
  token use are not controlled by Deck.
* Proof by quote shows text is present, not that the claim about it is
  right; the judge may dismiss a proven finding with a reason, which is
  shown to the user.
* Checks run without OS isolation (OR-04).
* The critic and judge read files with the agent's own tools; Deck does not
  restrict what else they read in the folder.
* "Unchanged since the checks" covers the listed result files only. A
  change to another file the checks depend on, made by a role after the
  checks, is not seen; list every file the result depends on.
* A role's answer stays in its task's journal; the workflow journal keeps
  only its size.
