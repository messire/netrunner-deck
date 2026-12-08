# deck-runtime

> **Archived experiment — superseded 2026-12-08.** The current [subscription-only orchestration plan](../../../docs/plan/native-agent-runtime.md) replaces NR-01/NR-02 as the product direction. This README records the experimental implementation, not features planned for production. Do not connect its model loop or direct API adapter to user sessions, run its real paid API smoke test, or merge the experiment wholesale. Infrastructure ideas (journal, ownership, recovery, cancellation and telemetry) may be reused selectively after checking the existing host. The paid adapter was implemented in this branch; its real API acceptance run was not performed. The code and historical test instructions below are retained for reference and offline regression only.

Core of Deck's own agent runtime, stages NR-01 and NR-02 of
[the native agent runtime plan](../../../docs/plan/native-agent-runtime.md)
(issues #4, #5 and #6). It runs the agent loop itself, with no external
engine and no UI, and talks to one model API, the Claude API, directly.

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
  provider's ids, `Usage`, a stop reason and an opaque `ProviderState`
  (see below). `complete_streaming` takes a `StreamObserver` that receives
  text fragments and tool-call starts (`StreamEvent`) while the answer
  streams in; they are for display only, the loop acts on the complete,
  checked response. Errors have a kind (`Cancelled`, `Auth`, `Unavailable`,
  `Invalid`, `Other`, `RateLimited`, `Server`, `Timeout`,
  `ContextOverflow`, `Budget`, `InvalidResponse`), may be marked
  `uncertain` (the API may have processed and billed the request) and may
  carry the usage reported before the failure. `ScriptedProvider` answers
  from a script and records every request; `AnthropicProvider` is the real
  API (next section).
- **`ProviderState`**: what a provider needs back unchanged to continue a
  conversation (for the Claude API: signed thinking blocks and the exact
  block order of an answer). It is journaled with the answer and kept on
  the assistant message, so it survives a reopen; nothing but the provider
  that wrote it reads it. Old journals without it load as before.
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
  `BudgetExhausted { OutputTokens }`, `ContextWindow` as
  `BudgetExhausted { ContextWindow }`; `ToolUse` without calls, `EndTurn`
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
- **`Session`** (`session.rs`): `create`, `open`, `run_turn`,
  `run_turn_observed`, `snapshot`, `replace_history`, `history`,
  `needs_recovery`, `snapshot_error`. A provider failure ends the turn:
  `Cancelled`, `ContextOverflow` as `BudgetExhausted { ContextWindow }`,
  `Budget` as `BudgetExhausted { Tokens }`, anything else as `Failed`. A
  failure that is `uncertain` or reported usage is journaled with a
  `metrics` record: the known figures count, the rest stay unknown.

## Claude API adapter (NR-02)

`anthropic.rs`, `AnthropicProvider::new(AnthropicConfig, ApiKey)`.

**Why this API.** The Claude API (Messages API) is an official, documented
API with a supported model line, server-sent-event streaming, structured
tool calls with stable ids, per-call usage including cache reads and
writes, explicit stop reasons and typed errors; access is by API key from
the Claude Console and billed per token
([pricing](https://platform.claude.com/docs/en/about-claude/pricing)). A
claude.ai subscription is not API access. Checked against the official docs
for [streaming](https://platform.claude.com/docs/en/build-with-claude/streaming),
[errors](https://platform.claude.com/docs/en/api/errors) and
[stop reasons](https://platform.claude.com/docs/en/build-with-claude/handling-stop-reasons)
in December 2026. There is no official Rust SDK, so the adapter speaks
HTTP itself.

**Transport.** One streamed `POST` per call through the system's `curl`, as
deck-server already does for HTTPS (no TLS dependency is added). URL,
headers, key and body go to curl's stdin as its config (`-K -`), never on
the command line; `-q` ignores `.curlrc`; curl gets only system paths,
proxy and CA-bundle variables from the environment. TLS is verified by
curl as usual; `proto` allows `https` only (plain `http` only to
127.0.0.1/localhost/[::1] with `allow_loopback_http`, for tests); redirects
are not followed, so the key goes to the configured endpoint only. No raw
HTTP is logged or dumped.

**Configuration** (`AnthropicConfig`, all explicit, fixed for the
provider's life): `model`, `endpoint` (default
`https://api.anthropic.com/v1/messages`), `api_version` (`anthropic-version`
header, default `2026-10-21`), `max_output_tokens`, `context_window`,
optional `effort` (`output_config.effort`), `prompt_cache`,
`connect_timeout_ms` (15 s), `idle_timeout_ms` (120 s, the head and every
gap in the stream), `total_timeout_ms` (30 min), `max_response_bytes`
(64 MiB), `max_event_bytes` (4 MiB). The key is an `ApiKey` (from the
caller or `ApiKey::from_env`), never serialized or printed, and redacted
from every error. On failure nothing is retried and no other model or
endpoint is tried.

**Request.** System layer as `system`; the `shell` tool; the context as
messages, consecutive messages of one role merged, tool results as
`tool_result` blocks (with `is_error`) in a user message; an assistant
message whose `ProviderState` is ours, from the same model and still
matching its text and calls is sent with its original blocks (thinking
included), otherwise rebuilt from text and calls. With `prompt_cache` the
last block of the conversation is marked for caching. The telemetry
summary goes last, as one text block in the final user message, on this
request only; it never enters the history. `max_tokens` is
`max_output_tokens`, lowered to what the context window and the turn's
token budget leave after the estimated input (bytes / 4). If nothing is
left, the request is not sent (`ContextOverflow` or `Budget`). The estimate
is not exact and a sent request is billed by the API's own count, so the
budget is enforced before each call and checked after it, but it is not a
hard cap on spend.

**Stream.** Events are cut on line ends, so chunks may split lines and
UTF-8 anywhere. Text deltas go to the observer at once. An answer is
returned only after `message_stop`, with every block started, filled and
stopped in order, tool inputs parsed as JSON objects, ids present and
unique. Anything else (a cut stream, broken JSON, an unknown block type, a
delta for a block that is not open, an `error` event) is an error, and none
of its calls run. Unknown event types are ignored. Stop reasons: `end_turn`,
`tool_use`, `max_tokens`, `model_context_window_exceeded`
(`ContextWindow`); any other (`refusal`, `pause_turn`, ...) is
`Other` and fails the turn.

**Usage.** `input_tokens` from the API is uncached input already;
`cache_read_input_tokens` and `cache_creation_input_tokens` map to the
cache figures. `message_delta` usage is cumulative: the last value wins,
nothing is added up. A figure the API does not send stays `None`. On a
failure after `message_start` the known input and cache figures are kept
and output is unknown.

**Errors.** 401/402/403 `Auth`; 429 `RateLimited` (with `retry-after`);
400 `Invalid`, or `ContextOverflow` when the prompt is too long; 413
`ContextOverflow`; 3xx `Invalid` (redirect not followed); 5xx `Server`,
uncertain; no connection, DNS or TLS failure `Unavailable` (not sent);
a connection lost after sending `Unavailable`, uncertain; time-outs
`Timeout`, uncertain; cancel `Cancelled` (uncertain once sent). Messages
carry the API's error type, message (clipped) and request id. Cancel kills
curl, which closes the connection, at any point: connecting, waiting for
the head, or in a stalled stream.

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
timeout, cancel, killing the process tree and the environment.
`tests/anthropic.rs` runs the Claude API adapter against a loopback
stand-in server (`tests/common/stand_in.rs`) with a synthetic key: exact
first and follow-up request bodies and headers, text streamed before the
response ends, input split into small chunks across UTF-8 characters,
several calls, a second turn and a reopen that sends the signed blocks back
unchanged, usage (cache, cumulative, unknown, after an error), and the
failures: 401/403/429/400/500/529, an unreachable port, a cut stream, a
stalled stream, cancel before the head and in a stalled stream (the server
sees the connection close), broken or duplicate tool calls, unknown block
types and stop reasons, output and context limits before and after
sending, the token budget, and a redirect that must not reach the second
server. Each checks that no command ran, no second request went out and the
key is in no error and no session file. Unit tests in `anthropic.rs` feed
one stream in every chunk size from 1 to 13 bytes. No outside network,
account or paid request.

`tests/anthropic_live.rs` is an opt-in smoke run against the real API:
ignored by default, never run in CI, and meant to run only with the key
owner's permission to spend:

```sh
DECK_RUNTIME_LIVE=1 DECK_RUNTIME_LIVE_MODEL=claude-opus-5-5 ANTHROPIC_API_KEY=... \
  cargo test -p deck-runtime --test anthropic_live -- --ignored --nocapture
```

It asks the model, in a new temporary directory, to write a file with the
shell tool and then answer; it checks the file, the completed turn and that
usage is known, and prints an anonymised summary (model, outcome, usage per
call, journal event types). Caps: 4 model calls, 2 commands, 60 000 tokens,
4 000 output tokens per call, effort `low`.

CI (`.github/workflows/agent-runtime.yml`, branch `agent-runtime` and pull
requests) runs fmt, clippy and these tests on Linux and Windows, plus the
other server crates' tests, workspace clippy and a deck-server build, and
publishes nothing. macOS is not tested.

## Known limits

- No isolation of files, network or processes (NR-05). A process that
  leaves its process group on Unix (`setsid`) escapes the tree kill.
- One model API (Claude); no engine contract or deck-server integration
  (NR-03); no model-driven context editing, skills or external tools
  (NR-04).
- The pre-call token check uses an estimate (bytes / 4), not the API's
  count; spend is bounded per call, not capped exactly.
- `curl` must be on the machine (it is on Linux and Windows 10 1803+).
- After an `uncertain` failure the turn ends; nothing is replayed, and the
  model sees no partial answer.
- Recovery means reopening the session; there is no in-place repair.
- Calls are synchronous: callers run a turn on a thread of their own.
