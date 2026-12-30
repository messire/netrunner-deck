# ADR 0009: ICE, one session per piece of work, retries, plugins

Status: accepted, 2026-12-15 (implemented)

Generic parts taken from a colleague's Claude Code harness: nothing here
knows a messenger, a task board or a code host.

## Decision

### ICE: the server checks every agent command before it runs

Every headless `claude` that has tools gets one `PreToolUse` hook
(`--settings` with a file next to the server's socket, since quotes do not
survive a `claude.cmd` command line): `deck-server guard`. The file names the
program of that server, so each server has its own. When it is not there and
cannot be written, `claude` is not started: the chat says why and tries again
with the usual pauses, a bot's check fails. The hook asks the pane's server
(`deck.guard.check`); the decision is `deck_agent::guard::check` over the
server's rules. Hooks run in every permission mode, BYPASS included.

* `deny`: the call does not run and the session is **locked**: only
  reading tools pass until the user writes in that chat (`deck.agent.send`
  from Deck; `work send` says `from: agent` and does not count) or Deck
  unlocks it. The lock is in memory.
* `ask`: the call waits for ALLOW in Deck, whatever the mode.
  In a bot's run nobody is there to ask: it becomes a hold (ADR 0016).
* No rule: the hook prints nothing and Claude Code decides as before.

Built-in rules: recursive delete of a disk root or home (deny); secrets and
credential files, ICE's own settings, GitHub sign-in, PR merge, force push,
remote delete, release, deploy and infrastructure commands (ask). For bots
three more that only refuse (ADR 0016, "Shapes"). Each can
be switched off; own rules go in `<config>/guards.json` (format in
`deck_agent::guard`). Server unreachable: the hook applies the same file
without the lock.

DECK CONFIG › ICE shows each deck-server's switch, rules and locked runs
(`deck.guard.get/set/unlock`).

### One session per piece of work, the task kept word for word

`work start --key K` sends the task to the live session started under K
instead of opening a second one. `work start` keeps the task as given in
`work/<pane>.json` next to the server's socket (with key, starter and
session id; deleted once the pane is closed); `work task
[ID]` prints it, so a session can read it again after its context was
compacted. A record whose pane now runs another conversation is ignored.

### Retry after a passing API or network failure

A turn that ends on a 5xx, overload, timeout or lost connection (not the
plan's limit, not a 4xx) gets "continue" after 30 s, 60 s, 90 s, at most
three in a row, only while the session stays idle and nobody writes to it.

### Plugins: Herdr's format, managed from Deck

deck-server already runs Herdr's plugin system (`herdr-plugin.toml`:
startup commands, event hooks such as `pane.agent_status_changed`,
actions). A plugin reaches its server through `HERDR_SOCKET_PATH`, the same
API Deck uses, `deck.agent.*` included. DECK CONFIG › CYBERWARE lists each
server's plugins and installs, switches and removes them (`plugin.*`). How
to write one: [docs/plugins.md](../plugins.md). Messengers, boards and code
hosts are plugins or MCP servers, never part of Deck.

## Consequences

* A hook process per checked tool call (shells, file writes, MCP); reading
  tools other than `Read`/`Grep` start none.
* A rule is a pattern: it can be fooled by a command built at run time. It
  is a seat belt against mistakes, not a sandbox.
* Herdr servers have plugins but no ICE; ICE needs deck-server.
