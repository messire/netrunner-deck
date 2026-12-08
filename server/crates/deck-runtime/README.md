# deck-runtime

Core of Deck's own agent runtime, stage NR-01 of
[the native agent runtime plan](../../../docs/plan/native-agent-runtime.md).
It runs the agent loop itself: no external engine, no UI, no model API yet.

**Experimental.** Nothing in deck-server or Deck uses it; it adds no setting,
menu or protocol, and existing sessions are untouched. The working directory
is not a sandbox: do not point it at real projects or sensitive data.

## Contract

- **`ModelProvider`** (`provider.rs`): one blocking call,
  `complete(&ModelRequest, &CancelToken) -> Result<ModelResponse, ProviderError>`.
  The request carries the system layer, the working context (`Message`:
  user, assistant with tool calls, tool result), the tool definitions and a
  compact `TelemetrySummary`. The response carries text, tool calls with the
  provider's ids, `Usage` (every figure optional: `None` is unknown, never 0)
  and a stop reason. Errors have a kind (`Cancelled`, `Auth`, `Unavailable`,
  `Invalid`, `Other`). `ScriptedProvider` answers from a script and records
  every request; it is what the tests use. Real APIs come in NR-02.
- **`Executor`** (`exec.rs`): `run(&ShellRequest, &CancelToken)`.
  `ProcessExecutor` runs the command with `cmd.exe /D /S /C` on Windows and
  `/bin/sh -c` elsewhere, in the session's working directory, with stdin
  closed and only an explicit environment (`minimal_env()`: `PATH` and the few
  variables a shell needs; nothing else of the parent's, so no tokens or
  keys). Output is capped per stream, keeping its start and its end. The
  command runs in a process tree (Job Object on Windows, started suspended
  and resumed once inside; process group on Unix); timeout, cancel and the
  end of the command kill the whole tree.
- **`Session`** (`session.rs`): `create`, `open`, `run_turn`, `snapshot`,
  `replace_history`, `history`.

## The loop

`run_turn` adds the user's input, then repeats: call the model, check the
answer (tool call ids non-empty and new), run each tool call in order, add
its result, call again. The only tool is `shell` with
`{"command": string, "timeout_ms"?: integer}`; the timeout is capped by
`Limits::max_timeout_ms`. An unknown tool or bad arguments get an error
result and nothing runs; a non-zero exit code is an ordinary result.

A turn ends as one `TurnOutcome`: `Completed` (an answer without tool
calls), `Cancelled`, `BudgetExhausted` (model calls, tool calls, or the
optional per-turn token budget), `Failed` (provider error or an answer that
breaks the contract), or `Interrupted` (found on reopen). Once a turn is
cancelled or a limit is reached no further tool call starts; the calls left
get a "not run" result so every call stays answered. A session runs one
turn at a time; a second `run_turn` or a `replace_history` meanwhile gets
`TurnInProgress`. `Err` from `run_turn` means a competing turn or a storage
failure, nothing else.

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

Each iteration records `IterationMetrics`: context size (`Exact` from the
reported input tokens, otherwise a marked `Estimate`), usage, model and tool
time, tool calls, and an estimated cost when `SessionConfig::pricing` is set
and the tokens are known. The next request gets a `TelemetrySummary` of the
turn so far (tokens, cost, time, calls and budget left); it is replaced
every call, never added to the conversation.

## Storage

A session directory (created empty by `Session::create`):

| File | Content | Written |
|---|---|---|
| `session.json` | `{"schema": 1, "system", "limits", "pricing"}` | once, atomically |
| `journal.jsonl` | one `{"seq", "at_ms", "event": {"type", …}}` per line, `seq` 1, 2, 3… | appended and synced per event |
| `context.json` | `{"schema": 1, "journal_seq", "snapshot": {"revision", "system", "messages"}}` | atomically (temp file, rename) after each turn and edit |

The journal is the source of truth. On `open`, half a line at its end (a
write cut short by a crash) is cut off; any other unreadable line, a gap in
`seq` or a schema other than 1 is an error. `context.json` is a cache: the
events after its `journal_seq` are replayed onto it, and a missing or
unreadable one is rebuilt from the whole journal. A turn the process did
not finish is closed as `Interrupted`; a tool call that had started
(`tool_started` without a result) gets an "effect unknown" result and is
never run again, one that had not started gets "not run". The journal is
append-only through this API only; it is not protected against anyone who
can write the files.

## Tests

```sh
cd server
cargo test -p deck-runtime
```

`tests/runtime.rs` drives the loop with `ScriptedProvider` and a fake
executor, checking the exact content of every request. `tests/process.rs`
runs harmless commands (`echo`, `ping`/`sleep`, a background child writing a
marker file) in fresh directories under the system temp dir to check exit
codes, output caps, timeout, cancel, killing the process tree and the
environment. No network, account, model or paid request. CI runs both on
Linux and Windows (`.github/workflows/deck-server.yml`); macOS is not
tested.

## Known limits

- No isolation of files, network or processes (NR-05). A process that
  leaves its process group on Unix (`setsid`) escapes the tree kill.
- No real model API, no streaming (NR-02); no engine contract or deck-server
  integration (NR-03); no model-driven context editing, skills or external
  tools (NR-04).
- The token budget is enforced only while the provider reports tokens.
- Calls are synchronous: callers run a turn on a thread of their own.
