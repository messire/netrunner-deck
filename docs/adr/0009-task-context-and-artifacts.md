# ADR 0009: Deck's own task context, compact handoff and artifact references

Status: accepted, 2026-12-08 (OR-03 implemented on branch `agent-runtime`)

## Decision

Deck manages its own record of a task, not the agent's hidden state.
Three things are kept apart:

* the **observed events** of a task (ADR 0008): what the orchestrator saw;
* the **task context** (`deck_runtime::context`): a revisioned record of
  the goal, the user's constraints and decisions, the current state, open
  questions and artifact references;
* the **agent's memory**: its conversation, system prompt, history files
  and cache. Deck never edits them.

The context is not a copy of the model's input. Its handoff text is the
only thing built from it that may be sent, and only when the user starts a
new task from it.

## Context

* Revisions with optimistic concurrency: an edit names its base revision
  and its source (`user`, `agent:<turn>`, `tool:<name>`, `orchestrator`).
  A stale edit, or one with any invalid change, is refused whole.
* The goal has no change at all. Constraints and decisions are the
  user's: any other source is refused (`forbidden`). An agent's answer, a
  tool's output or a summary can set the state, add or close questions,
  and link artifacts.
* Text limits (goal 32 KiB, state 8 KiB, note 2 KiB, 50 notes, 100
  artifacts); text that matches a secret pattern is refused, the goal
  included (a task whose goal the context may not keep is not created).
  Journaled edits are replayed as recorded, not checked again, so a rule
  tightened later does not drop history.
* Journal of every revision (`<config>/orchestrator/contexts`, the
  `deck_runtime::store` journal) and a snapshot. Replacing the state with
  a shorter one keeps every earlier revision (`history`). A failed write
  halts the store until reopened.
* deck-server: the context is created with the task (and made from the
  task if it is missing: a task from before this change, or one whose
  context write failed). When the task is answered, the state is set from
  the answer (source `agent:<turn>`, cut to the limit; left out if it
  looks like a secret); this is also checked on every read, which covers
  a stop between the task's answer and the context's write. A state the
  user set afterwards is not replaced.

## Artifacts

`deck_runtime::artifact`: a file of the task's workspace, referenced by
relative path, size and SHA-256, bound to the task and the workspace.

* Registering refuses absolute paths, `..`, links that lead out of the
  workspace, non-files, files over 16 MiB, and content matching secret
  patterns (private keys; Anthropic, OpenAI, GitHub, Slack, AWS key
  shapes; `password`/`secret`/`token`/`api_key` assignments), also in
  UTF-16 text. The file is opened once and read up to the limit; what is
  hashed, scanned and served is that one buffer.
* Reading checks the same plus the hash: a changed or missing file is
  reported (`stale`, `missing`), never served as the registered one. A
  read returns at most 64 KiB from an offset; in UTF-8 text it keeps
  whole characters, so slices read one after another join into the
  file.
* An artifact of one task cannot be linked into another, nor from another
  workspace.
* These are checks on paths Deck opens. They are not isolation: the agent
  runs with the access the user gave it.

## Handoff

`TaskContext::handoff()`: the goal, the user's constraints and decisions,
the state (with its source), open questions, and the artifact index (path,
size, hash prefix), with a line saying the earlier session's history is
not included. No planning or review instructions are added, and project
instructions are not repeated (the agent reads its own `CLAUDE.md`). Its
size in bytes is reported with the referenced files' size and count.

A new task created from a handoff (`handoff_from`) sends that text as its
first message in the chosen session and starts its context with the same
goal, constraints and decisions. It is a new session with a summary, not
a resumed one; resume stays the agent's own `--resume`.

## Telemetry and baseline

Reported: the handoff's bytes, the referenced files' bytes and count, the
task's orchestrated turns and time, and the agent's usage where it
reported it (unknown otherwise). Not claimed: how much of the agent's
hidden context or of the subscription's limit is used or saved.

`tests/context.rs::baseline_…` compares, on fixed synthetic data, the
bytes a new session would get without Deck's context (observed transcript
and files inline) with the handoff, and checks the handoff keeps the
constraints and references. A comparison of quality, time and usage on a
real subscription (same model, agent version, effort, task, permissions
and starting state) has not been run: it needs the user's permission and
the confirmation that usage credits are off.
