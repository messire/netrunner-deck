# ADR 0010: Deck's own tools for the agent, through its documented MCP support

Status: accepted, 2026-12-08 (OR-04 implemented on branch `agent-runtime`)

## Decision

Deck gives the stock agent a short set of its own tools through the
agent's documented extension mechanism: an MCP server over stdio, passed
with `--mcp-config` and allowed by name with `--allowedTools`. Deck does
not change the agent, its built-in tools or its tool loop, and does not
duplicate its shell.

* The server is `deck-server tools-mcp --pane P --socket S`, named
  `netrunner_deck` in the agent's configuration (a name a user's own
  server is unlikely to have: `--allowedTools` approves its tools by
  that name). It knows
  nothing itself: every `tools/call` goes to deck-server
  (`deck.orch.tools.call`), which decides and runs it.
* Tools are off by default. The user turns them on per pane
  (`deck.orch.tools.enable`); the host then restarts `claude` on the same
  conversation (`--resume`) when it is idle, or after the turn in flight.
  Existing sessions are never changed on their own.
* The catalog (`deck_runtime::tools::catalog`) holds three descriptors
  (name, version, purpose, input schema, rights): `deck_artifacts` (the
  files linked to the task, OR-03), `deck_artifact_read` (a slice of one,
  checked against its hash), `deck_check` (a check the user defined). The
  whole catalog is under 2 KiB. The agent's own tool search loads MCP
  tools on demand; Deck does not rely on it and does not claim anything
  about the size of the model's context.

## Policy, outside the model

The policy (`PolicyStore`, its own journal) holds the user's checks and
the grants per task. Nothing the agent sends or receives changes it.
`decide()` refuses, with a reason the agent sees and the log keeps:

* no Deck task on the pane (`no_task`), an unknown tool, a tool not
  granted to the task;
* input that does not match the schema exactly (extra fields such as
  `args` are refused: the agent cannot widen a check);
* an unknown check, a check not granted, a check changed since it was
  granted (the grant holds the check's digest: `stale_grant`);
* a check that requires isolation (`isolation_unavailable`, below).

A grant pins each check to the version it was granted at. Changing other
parts of the grant keeps that pin; only naming the check in `renew`
approves its current version, and the panel shows a changed check until
the user does.

A check is a program and fixed arguments, a folder inside the task's
workspace (no `..`, no absolute path, no link out of it), a timeout
(at most 10 min) and an output limit (at most 1 MiB). Program and
arguments that look like a secret are refused when the check is set.

## Running a check

`ProcessExecutor::run_program`: no shell, the workspace subfolder as cwd,
a minimal environment (nothing of deck-server's or the agent's, so no
login or key is inherited), the process tree in a Job Object on Windows
or a process group on Unix, killed on timeout or cancel, output cut in
the middle past the limit with the omitted bytes counted. Cancelling the
task, and the end of its turn, cancel its running checks.

## Isolation

A folder is not a sandbox. Deck has no verified OS isolation for files,
network or processes on any platform, so a check marked
`isolation: required` is always refused. Checks run with the user's
rights and the network the machine has; that is why only the user
defines them and grants them per task.

## Journal

If deck-server took a call and its answer is lost (a restart while a
check runs), the agent is told the outcome is unknown and not to call
again; it is never told the call was refused.

The call log (`CallLog`, store kind `tool-calls`) keeps: catalog loads
(`listed`), refusals with their reason, the start of a call before it
runs (an intent) and its end (exit code, timeout, cancel, failure,
duration, output size). A call whose start could not be written is not
run. A start with no end after a restart becomes `lost` and is never run
again (a log reopened after a failed write leaves calls still running
alone). The log keeps catalog names and plain ids; any other text from
the agent (an unknown tool, a field name, an id that is not a plain
name or looks like a secret) is kept only as its length. Never input
text or output.
`deck.orch.tools.log` gives a task's summary and its last 100 entries.

## Limits

* deck-server's API socket does not tell a pane's agent from Deck: a
  process running as the same user (an agent allowed to run shell
  commands, for one) can call `deck.orch.tools.*` itself, grants
  included. The policy holds against what the agent sends through the
  MCP server, not against code the user lets it run.
* On Linux a check is killed if deck-server exits mid-run
  (`PR_SET_PDEATHSIG`); processes it started may live on. On macOS
  neither is guaranteed; on Windows the Job Object ends the whole tree.
* Checks get a minimal environment: tools that need `HOME`,
  `USERPROFILE` or `APPDATA` fail. On Windows a program is found as an
  `.exe`; an npm script needs its `.cmd` name.
* Verified with the real agent on Windows with `claude.exe`
  (Claude Code 2.1.336); not with the npm `claude.cmd` shim or on Linux
  and macOS.

## Not used

The SDK's in-process MCP transport over the control protocol: it is not
part of the documented CLI interface. Hooks and skills: they would put
Deck's rules inside the agent's configuration, where the model's input
reaches them.

## Checks

`deck-runtime/tests/tools.rs` (decisions, policy, log, execution,
MCP server), `server/scripts/orch_e2e.py` section 8c (the fake agent
lists the catalog, calls a granted check, is refused the rest),
`server/scripts/orch_smoke_real.py` step 3 (the real agent calls a
granted check on the user's subscription).
