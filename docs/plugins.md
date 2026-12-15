# Plugins (CYBERWARE)

A Deck plugin is a Herdr plugin: deck-server runs Herdr's plugin system, so
the same folder works on a deck-server and on a Herdr server. Deck installs,
switches and removes plugins in DECK CONFIG › CYBERWARE; the server runs
them. Nothing in Deck knows what a plugin talks to (a messenger, a board, a
code host): that is the plugin's business.

## The folder

A folder on the server's machine with `herdr-plugin.toml`:

```toml
id = "me.notify"
name = "Notify"
version = "0.1.0"
min_herdr_version = "0.6.10"
platforms = ["linux", "windows"]

# Once when the server starts (a long-running bridge goes here).
[[startup]]
command = ["python3", "bridge.py"]

# On every event of that name.
[[events]]
on = "pane.agent_status_changed"
command = ["python3", "on_status.py"]

# A command the user can run.
[[actions]]
id = "ping"
title = "Ping"
command = ["python3", "ping.py"]
```

Install: DECK CONFIG › CYBERWARE › the node › path of the folder › INSTALL
(`plugin.link`). Get the folder there first, for instance with OPEN
REPOSITORY's clone.

## What a command gets

Environment: `HERDR_SOCKET_PATH` (the server's API), `HERDR_PLUGIN_ID`,
`HERDR_PLUGIN_ROOT`, `HERDR_PLUGIN_CONFIG_DIR` and `HERDR_PLUGIN_STATE_DIR`
(its own folders), `HERDR_BIN_PATH` (the server binary), and for an event
`HERDR_PLUGIN_EVENT` and `HERDR_PLUGIN_EVENT_JSON` (the event itself).
Events: `workspace.*`, `tab.*`, `worktree.*`, `pane.created`, `pane.closed`,
`pane.exited`, `pane.agent_detected`, `pane.agent_status_changed`.

Output and exit codes land in the plugin's log (CYBERWARE › LOG,
`plugin.log.list`).

## Talking to the server

One JSON line per request on `HERDR_SOCKET_PATH` (a Unix socket; on Windows
the named pipe `\\.\pipe\<path>`), one JSON line back:

```json
{"id":"1","method":"deck.agent.list","params":{}}
```

Useful methods, the same Deck uses:

| method | what for |
|---|---|
| `deck.agent.list` | every chat: `status` (`working`, `blocked`, `idle`), `open_requests`, last activity |
| `deck.agent.subscribe {pane_id}` | a chat's events as they come (stays open) |
| `deck.agent.result {pane_id}` | the last reply |
| `deck.agent.send {pane_id, text, from?}` | a message into a chat; without `from: "agent"` it counts as the user's and lifts an ICE lock |
| `deck.agent.respond {pane_id, request_id, response}` | answer a question or a permission request |
| `deck.accounts.list` | the machine's accounts and their use |
| `events.subscribe` | Herdr's event stream (stays open) |

A plugin that answers for the user (a messenger bridge) acts with the
user's authority: keep its list of allowed senders in its config dir.

## Rules of the road

* A startup command that runs for long must end when the server is gone
  (its socket stops answering), so a server restart leaves nothing behind.
* Keep secrets in the plugin's config dir, never in the folder that is
  shared or synced.
* No Deck release is needed for a new plugin.
