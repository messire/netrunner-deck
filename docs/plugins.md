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

# While the plugin is on (a long-running bridge goes here).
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

A startup command starts when the plugin is switched on or installed and
when the server starts. Switched off or removed, it ends at once with
everything it started. One that ends with an error is started again after a
pause (2 seconds, doubling up to 5 minutes); one that ends well is not.
CYBERWARE shows whether it runs or failed. The deck-servers of one machine
share the plugins and their switches: each runs the startup commands, over
the same config and state dirs, and starts them anew when the plugin is
installed again with others.

## In place of a tool

A plugin can do something in place of tools an agent has, while it is on:

```toml
[[deck.replaces]]
tools = "mcp__.*chat.*__send_message"   # regex over the whole tool name
instead = 'Not sent. Run: node "{root}/send.mjs" --channel ID, the text on standard input.'
```

deck-server refuses such a call in every permission mode, with ICE off too,
and the agent reads `instead` (`{root}` is the plugin's folder). The session
is not locked. Switched off, the tools work again at once, in open chats
too. Herdr ignores the table.

`only = { field = "room(_id)?", list = "rooms" }` narrows it to calls whose
input has, in a field of that name (a regex), one of the values listed under
`rooms` in the plugin's `config.json`. Without that list the rule holds for
every call.

## The persona of a bot

A plugin that writes as a bot can let the user decide how the bot sounds
([ADR 0015](adr/0015-bot-persona.md)):

```toml
[deck.persona]
group = "my.bot"                 # plugins of one bot share one persona
title = "My bot"
preview = ["node", "preview.mjs"]
agents = "Told to agents after `instead` while the persona is on."
```

CYBERWARE then shows the switch, the text and PREVIEW below the plugins. The
server only keeps them (`personas.json` in its config dir); the plugin asks
`deck.persona.get` before each message, applies the text itself, for instance
with `deck.ask`, and tells `deck.persona.report` how it went. `preview` gets
`{"text", "message", "scene"}` as JSON on standard input (`scene`: `owner`,
`colleague`, `first`, `reply`, `automatic` or `delegated`) and prints
`{"text", "why", "left": [{"text", "why"}], "ms", "context"}`; it must send nothing.
Herdr ignores the table.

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
| `deck.ask {system, prompt, model?, within_ms?}` | one question to Claude on the machine's subscription, without tools: `{text}`, or an error `limit`, `timeout`, `failed` |
| `deck.persona.get {group}` | `{enabled, text}` of a bot's persona, `state_dir` shared by its plugins, `config_dirs` of each |
| `deck.persona.report {group, error?}` | how the last styling went; CYBERWARE shows an error |
| `deck.accounts.list` | the machine's accounts and their use |
| `events.subscribe` | Herdr's event stream (stays open) |

These stay as they are; Deck itself follows a node by other methods
([ADR 0017](adr/0017-node-sync.md)). `deck.agent.subscribe` first says again what
the server keeps of the chat's current turn; to go on after a break without
that, give the `epoch` and the last `seq` you had as `epoch` and `after_seq`.
The stream ends when more than 1 MB waits for you to read it: subscribe again
the same way, and you go on from where you were.
To know how all chats are, ask `deck.agent.list` instead of subscribing to each.
`deck.transcript.read {session_id, from?, tail?}` still gives a chat's history,
at most 4 MB at once.

A plugin that answers for the user (a messenger bridge) acts with the
user's authority: keep its list of allowed senders in its config dir.

## Slack

Two plugins in `plugins/`, each with its own switch; they need Node 22 on
the server's machine and, in its KEY VAULT, the keys of a Slack app:
`DECK_SLACK_BOT_TOKEN` (`xoxb-…`) and, for tasks, `DECK_SLACK_APP_TOKEN`
(`xapp-…` with `connections:write`, Socket Mode on). The folder
`slack-common` must stay next to them.

* `slack-send`: on, agents write in Slack as the bot; off, with their own
  Slack tools, from the user's account. When the bot fails the agent says
  so; nothing is sent from the user's account instead. Reading Slack does
  not change. `{"channels": ["C…"]}` in its config dir's `config.json` keeps
  the bot to those channels: there agents write as the bot only, elsewhere
  from the user's account only.
* `slack-tasks`: on, what a listed person writes to the bot (a mention or a
  direct message) goes to MAIN, and the answer comes back in that thread,
  always from the bot. Its config dir holds `config.json`:
  `{"allow": ["U…"], "main": null, "lang": "en"}` (`main`: a pane id, else
  the MAIN last active). Slack gives each message to one connection only, so
  switch it on on one machine.

  When the thread gets no answer, the bot says so itself: no MAIN is open, an
  agent waits in Deck, or all are done. What became of that is a file next to
  the task (`tasks/` in the state dir) and a line in the plugin's log. Refused
  for now (haste, no connection): it is tried again, up to four times in
  a little over an hour (five attempts in all), as long as it still holds. `….silent-failed`: Slack refuses it,
  or did so all that time; put right what the reason says. `….silent-unknown`,
  or a `….silent-sending` that stays: Slack may have it, so it is not sent
  again; look into the thread. The task itself goes on in either case. To have
  the phrase tried once more, remove that file.

Both send as one bot with one persona. While it is on, every message goes out
in its voice; code, tables, lists, headings, quotes, numbers, links and names stay. An agent
keeps a text from it with `--verbatim`, a part with
`[[verbatim]]…[[/verbatim]]`, and passes on what the user asked of the wording
with `--rules TEXT`. What gets no style within 5 seconds goes
out plain, for a long message only that part. Constructs do not have the persona yet.

The persona's text can use the circumstances of a message: `ownerDisplayName`,
`recipientDisplayName`, `isOwnerRecipient`, `isDirectMessage`,
`isFirstBotMessageInThread`, `isAutomatedMessage`, `isDelegatedMessage`,
`isTopLevelMessage`; `null` is unknown. For instance: "Introduce yourself as
the assistant of the owner in the first message of a thread, unless you write
to the owner." `config.json` can say who that is and what people are called:
`{"owner": "U…", "names": {"U…": "Ann"}}`. Without `owner` it is the only one
in `allow`. Names that are not there come from Slack if the bot has the scope
`users:read`; it works without.

Scopes of the bot: `app_mentions:read`, `chat:write`, `files:write`,
`im:history`, `reactions:write`; events `app_mention`, `message.im`.

## Rules of the road

* A startup command that runs for long must end when the server is gone
  (its socket stops answering), so a server restart leaves nothing behind.
* Keep secrets in the plugin's config dir, never in the folder that is
  shared or synced.
* No Deck release is needed for a new plugin.
