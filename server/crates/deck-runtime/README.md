# deck-runtime

Core of Deck's own agent runtime, stage NR-01 of
[the native agent runtime plan](../../../docs/plan/native-agent-runtime.md)
(issues #4 and #5). It runs the agent loop itself: no external engine, no
UI, no model API yet.

**Experimental.** Nothing in deck-server or Deck uses it; it adds no setting,
menu or protocol, and existing sessions, their protocol and the UI are
untouched. The working directory is not a sandbox: do not point it at real
projects or sensitive data.

## Contract

- **`ModelProvider`** (`provider.rs`): one blocking call,
  `complete(&ModelRequest, &CancelToken) -> Result<ModelResponse, ProviderError>`.
  The request carries the system layer, the working context (`Message`:
  user, assistant with tool calls, tool result), the tool definitions and a
  compact `TelemetrySummary`. The response carries text, tool calls with the
  provider's ids, `Usage` and a stop reason. Errors have a kind
  (`Cancelled`, `Auth`, `Unavailable`, `Invalid`, `Other`).
  `ScriptedProvider` answers from a script and records every request; it is
  what the tests use. Real APIs come in NR-02.
- **Usage** (`telemetry.rs`): every figure is optional and `None` means
  unknown, never 0. `input_tokens` is uncached input only;
  `cache_read_tokens` and `cache_write_tokens` are reported apart and never
  inside `input_tokens` (an API that folds them in must subtract them in its
  adapter). A provider without a cache reports `Some(0)`. A turn's tokens
  are the sum of all four; a call's input size is input plus both cache
  figures.
- **Stop reasons**: an answer is used only when its stop reason matches it:
  `EndTurn` without tool calls (final answer), `ToolUse` with tool calls.
  `MaxTokens` (with or without calls) ends the turn as
  `BudgetExhausted { OutputTokens }`; `ToolUse` without calls, `EndTurn`
  with calls and `Other(_)` end it as `Failed`. A rejected answer is
  journaled (`response_rejected`, with its text and usage) but not added to
  the context, and none of its calls run.
- **`Executor`** (`exec.rs`): `run(&ShellRequest, &CancelToken)`.
  `ProcessExecutor` runs the command with `cmd.exe /D /S /C` on Windows and
  `/bin/sh -c` elsewhere, in the session's working directory, with stdin
  closed and only an explicit environment (`minimal_env()`: `PATH` and the
  few variables a shell needs; nothing else of the parent's, so no tokens or
  keys). Output is capped per stream, keeping its start and its end. The
  command runs in a process tree (Job Object on Windows, started suspended
  and resumed once inside; process group on Unix); timeout, cancel and the
  end of the command kill the whole tree.
- **`Session`** (`session.rs`): `create`, `open`, `run_turn`, `snapshot`,
  `replace_history`, `history`, `needs_recovery`, `snapshot_error`.

## The loop

`run_turn` adds the user's input, then repeats: call the model, check the
answer, run each tool call in order, add its result, call again. The only
tool is `shell` with `{"command": string, "timeout_ms"?: integer}`. An
unknown tool or bad arguments get an error result and nothing runs; a
non-zero exit code is an ordinary result.

`Limits` are checked when a session is created and when it is reopened
(`InvalidConfig` otherwise): every limit at least 1, and
`default_timeout_ms <= max_timeout_ms`. A command runs with the timeout it
asked for or the default, never above `max_timeout_ms`. `max_tool_calls`
counts commands started; rejected and skipped calls do not count.

With `max_turn_tokens` set, the budget is checked before every model call
and every command: spent ends the turn as `BudgetExhausted { Tokens }`; a
call whose usage was not fully reported ends it as
`BudgetExhausted { TokenUsageUnknown }`, since the budget can no longer be
enforced. Without a budget, unknown usage stops nothing.

A turn ends as one `TurnOutcome`: `Completed`, `Cancelled`,
`BudgetExhausted` (model calls, tool calls, tokens, unknown token usage,
output limit), `Failed` (provider error or an answer that breaks the
contract), or `Interrupted` (found on reopen). Once a turn is cancelled or a
limit is reached no further command starts; the calls left get a "not run"
result so every call stays answered. A session runs one turn or edit at a
time (`TurnInProgress` otherwise).

The default system layer (`default_system_prompt`) says where the model is,
what the tool does and that an answer without a tool call ends the turn. It
prescribes no plan or method.

## Journal, working context, telemetry

Every step is journaled (written and synced) before it takes effect, and
the working context changes only by applying journaled events, so a
reopened session rebuilds the same context. `history()` returns the
journal; editing the context never removes anything from it.

`replace_history(expected_revision, messages)` is the internal API for
shrinking or regrouping the context (the model gets no such tool before
NR-04). It is refused, with nothing changed, when the revision is stale, a
turn is running, a call lacks its result or a result its call, an id
repeats, or the current task (the last user message and everything after
it) is not kept as is. The system layer is not part of the history.

Each iteration records `IterationMetrics`: input size (`Exact` from the
reported usage, otherwise the marked `Estimate` made before sending),
usage, model and tool time, `ToolCallCounts` (requested = run + rejected +
skipped) and, with `SessionConfig::pricing`, an estimated cost. The next
request gets a `TelemetrySummary`: an estimate of its own input (system
layer, messages and tool definitions), the reported input of the previous
call (`Unknown` for the first call of a session or after a reopen), the
turn's tokens and cost as a `Tally` (the reported sum, a lower bound when
`complete` is false), time, calls and budget left. It is replaced every
call, never added to the conversation.

## Storage

A session directory (created empty by `Session::create`):

| File | Content | Written |
|---|---|---|
| `lock` | empty; an open session holds an OS file lock on it | created once |
| `session.json` | `{"schema": 1, "system", "limits", "pricing"}` | once, atomically |
| `journal.jsonl` | one `{"seq", "at_ms", "event": {"type", …}}` per line, `seq` 1, 2, 3… | appended and synced per event |
| `context.json` | `{"schema": 1, "journal_seq", "snapshot": {"revision", "system", "messages"}}` | atomically (temp file, rename) after each turn and edit |

**Ownership.** `create` and `open` take the lock before reading or changing
anything; while another session (thread, process, or another spelling of the
same path) holds it they fail with `StoreError::Locked` and touch no file.
The OS releases the lock when the owner is dropped or its process dies. A
busy lock is retried for half a second, because on Unix a process forked to
run a command shares the lock until it execs.

**Journal and snapshot.** The journal is the source of truth. On `open`,
half a line at its end (a write cut short by a crash) is cut off; any other
unreadable line, a gap in `seq` or a schema other than 1 is an error.
`context.json` is a cache: the events after its `journal_seq` are replayed
onto it, and a missing or unreadable one is rebuilt from the whole journal.

**Write failures.**

- `StoreError::NotWritten`: nothing reached the journal. At the start of a
  turn or for an edit, nothing happened and the session goes on.
- `StoreError::Uncertain`: the line may or may not be in the journal.
- Any journal failure inside a running turn, and `Uncertain` anywhere, puts
  the session in need of recovery: no further command runs, and new turns
  and edits fail with `NeedsRecovery` until the session is reopened.
  Reopening reads what the journal really holds.
- A failed `context.json` update after a committed event is not an error:
  the turn or edit stands, `TurnReport::snapshot_error` /
  `Session::snapshot_error` say why, and the next open rebuilds the
  snapshot.

**Recovery.** A turn the process did not finish (crash or write failure) is
closed as `Interrupted`. A tool call that had started (`tool_started`
without a result) gets an "effect unknown" result and is never run again;
one that had not started gets "not run". The journal is append-only through
this API only; it is not protected against anyone who can write the files.

## Tests

```sh
cd server
cargo test -p deck-runtime
```

`tests/runtime.rs` drives the loop with `ScriptedProvider` and a fake
executor, checking the exact content of every request. `tests/fixes.rs`
covers directory ownership (including a second process that holds the lock
and is killed), storage failures at each step via the test-only
`Session::inject_fault`, stop reasons, the token budget with unknown usage,
timeout limits and telemetry. `tests/process.rs` runs harmless commands
(`echo`, `ping`/`sleep`, a background child writing a marker file) in fresh
directories under the system temp dir to check exit codes, output caps,
timeout, cancel, killing the process tree and the environment. No network,
account, model or paid request.

CI (`.github/workflows/agent-runtime.yml`, branch `agent-runtime` and pull
requests) runs fmt, clippy and these tests on Linux and Windows, plus the
other server crates' tests, workspace clippy and a deck-server build, and
publishes nothing. macOS is not tested.

## Known limits

- No isolation of files, network or processes (NR-05). A process that
  leaves its process group on Unix (`setsid`) escapes the tree kill.
- No real model API, no streaming (NR-02); no engine contract or deck-server
  integration (NR-03); no model-driven context editing, skills or external
  tools (NR-04).
- Recovery means reopening the session; there is no in-place repair.
- Calls are synchronous: callers run a turn on a thread of their own.
