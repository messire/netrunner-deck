# deck-runtime — orchestration core

The server-independent part of Deck's orchestration of subscription agents
([plan](../../../docs/plan/native-agent-runtime.md)). The model is only ever
called by the stock agent process, under the user's own subscription; this
crate never talks to a model API and holds no credentials.

The branch `agent-runtime` carries the orchestration stages OR-00…OR-06 and
is merged into `main` as a whole after the user accepts it.

## History: the NR experiment (superseded)

NR-01 (#4, #5) built Deck's own model loop with a provider contract; NR-02
(#6) added a direct model API adapter. The direction was dropped on
2026-12-08 in favour of subscription-only orchestration. Their last state is
commit `8a229b2` on this branch; its paid live check was never run and must
not be. OR-00 (#7) removed that code without rewriting history.

## OR-00 inventory (`main...agent-runtime` before the cleanup: 24 files, +8027)

| Component (NR file) | Decision | Reason | Future consumer |
|---|---|---|---|
| `src/anthropic.rs`, `src/curl.rs` (direct model API, its HTTPS transport) | delete | Direct paid API is out of scope; HTTPS stays in deck-accounts | — |
| `src/provider.rs` (`ModelProvider`, `ModelRequest/Response`, `ScriptedProvider`, `StopReason`, `Message`, `ToolCall`, `ProviderState`, streaming observer) | delete | Own model contract; the agent owns the model loop | — |
| `src/session.rs` (agent loop, `default_system_prompt`, limits on model calls and token budgets) | delete | Own model loop and API token budgets | — |
| `src/context.rs` (model message history) | delete | The agent owns its context; the task context of OR-03 is a different thing | — |
| `telemetry::Pricing`, `IterationMetrics`, `TelemetrySummary`, `estimate_tokens`, cost estimates | delete | API tariffs do not describe subscription use | — |
| `src/journal.rs`: append-only journal, seq check, half-line repair, `File::try_lock` ownership, atomic versioned snapshots, fault injection | adapt → `src/store.rs` (generic `Store<E>`) | Needed by every durable OR state; event types were model-specific | OR-02 task journal and ownership, OR-03 context revisions, OR-06 queue and memory |
| #5 recovery rules: poison after an uncertain write; started actions become unknown on reopen; nothing replayed | adapt → `Mark::Intent/Outcome`, `Store::open_intents`, `StoreError::Poisoned` | Generic intent-before-action rule | OR-02 commands to the agent, OR-04 tool runs |
| `src/exec.rs` (`ProcessExecutor`: Job Object / process group, `env_clear` + `minimal_env`, head+tail output cap, timeout, cancel) | keep | Our own executor for local checks | OR-04 local deterministic checks |
| `CancelToken` | keep | Cancellation of running work | OR-02, OR-04, OR-05 |
| `telemetry::Measure`, `Tally` (unknown is never zero) | keep (neutral) | Observed figures without prices | OR-03 compact telemetry, OR-04 tool telemetry, OR-06 benchmark |
| `tests/anthropic.rs`, `tests/anthropic_live.rs`, `tests/common/stand_in.rs`, `tests/runtime.rs`, `tests/fixes.rs` | delete / port | Tests of deleted code; the #5 storage tests are ported to `tests/store.rs` | — |
| `tests/process.rs` | keep | Executor tests | OR-04 |

OR-00 kept the dependencies at `serde`, `serde_json`, `libc` (Unix) and
`windows-sys` (Windows). OR-01 adds `deck-agent` (the host's stream-json
protocol, shared with deck-server) and `sha2` (the account hash).

## Modules

- `store`: `Store<E>` — one directory, one owner (OS file lock, dropped by
  the OS when the owner dies, so no stale lease); `journal.jsonl` of
  versioned `Record<E>` lines appended and synced before acting; snapshots
  `<name>.json` (`{schema, body}`) written aside and renamed; `open_intents()` lists actions
  whose outcome nobody saw; an uncertain write poisons the store until it is
  reopened.
- `exec`: `ProcessExecutor` and the `Executor` trait.
- `telemetry`: `Measure`, `Tally`.
- `agent` (OR-01, [ADR 0007](../../../docs/adr/0007-subscription-orchestration.md)):
  `AgentSession` and its events, `Capabilities`; `ClaudeSession` over a
  `Transport` (deck-server: the pane's existing host through the agent
  registry; tests: `pipe::PipeTransport`); `billing` (the verdict
  `subscription` / `limit_reached` / `unknown` / `refused` and its
  reasons); `probe` (settings files, `claude auth status`); `runner` (the
  gate and the journal of orchestrated turns).
- `task` (OR-02, [ADR 0008](../../../docs/adr/0008-managed-tasks.md)):
  `Engine` over a `Host` — one managed task per session at a time, the
  state table (`allowed`), the task journal and snapshot, local limits,
  cancel, and reconciliation with the session after a restart.
- `context` (OR-03, [ADR 0009](../../../docs/adr/0009-task-context-and-artifacts.md)):
  `Contexts` — a task's revised context (goal, the user's constraints and
  decisions, state and questions with their source, artifact references),
  optimistic edits on a base revision, who may change what, the compact
  `handoff()`; its own journal and snapshot.
- `artifact`: a file in the task's workspace by reference (relative path,
  sha256, size): no path outside the workspace or through a link, no file
  that looks like a secret, bounded reads, stale files reported.
- `tools` (OR-04, [ADR 0010](../../../docs/adr/0010-deck-tools-over-mcp.md)):
  the catalog of Deck's tools for the agent, the user's checks and grants
  per task (`PolicyStore`), `decide()` and its refusals, the call log
  (`CallLog`: intent before a run, lost after a restart), `execute()`
  (artifacts, checks through `ProcessExecutor::run_program`) and `mcp`,
  the stdio MCP server behind `deck-server tools-mcp`.
- `workflow` (OR-05, [ADR 0011](../../../docs/adr/0011-managed-workflows.md)):
  `Workflows` — a goal run through roles (executor, Deck's checks, critic,
  judge), each a task in its own session; the round state machine, the
  role goals, the critic's findings checked against failed checks or exact
  quotes at the round's revision, approval only for the checked revision,
  budgets, the subscription wait; its own journal (intent before a role's
  task) and recovery.
- `queue` (OR-06, [ADR 0012](../../../docs/adr/0012-queue-and-memory.md)):
  `Queue` and `plan` — jobs started by priority and wait within limits per
  session, workspace, account and server; dependencies; holds on the
  subscription's state; its journal (intent before a start) and recovery.
- `memory` (OR-06, ADR 0012): `Memory` — the user's rules, facts and notes
  per account, project and task; unverified agent notes; bounded word
  search; text kept apart from the journal so a delete erases it.

## Tests

```
cargo test -p deck-runtime
cargo clippy -p deck-runtime --all-targets -- -D warnings
```

`tests/agent.rs` and `tests/task.rs` run `examples/fake_agent.rs`, a deterministic stand-in
for the CLI (`cargo test` builds it). CI: `.github/workflows/agent-runtime.yml` (this branch and pull requests,
Linux and Windows) and `deck-server.yml` on `main`. No test needs an account,
network access or money. `tests/context.rs` covers contexts, artifacts and
the handoff baseline. `tests/tools.rs` covers Deck's tools, `tests/workflow.rs` workflows, `tests/queue.rs` the queue, `tests/memory.rs` the memory. `server/scripts/orch_e2e.py` drives `deck.orch.*`
(turns, tasks, contexts, tools, memory, workflows, the queue) on a real deck-server with the fake agent.
