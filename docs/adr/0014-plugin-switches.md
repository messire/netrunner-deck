# ADR 0014: Plugins switch live and can take the place of tools

Status: accepted, 2026-12-24

## Context

A plugin's switch only took effect at the next start of deck-server, and a
crashed startup command stayed down. And a bridge to a messenger could not
decide who agents write as: they have the user's own connector.

## Decision

* The startup commands of a plugin live exactly as long as it is on. The
  server starts and ends them with the switch, together with their whole
  process tree, and starts a failed one again after a growing pause.
* `[[deck.replaces]]` in a manifest names tools the plugin does in their
  place. The `PreToolUse` hook of ADR 0009 refuses them and tells the agent
  what to run. The manifests are read for each call, so the switch holds for
  open chats without a restart. It is not an ICE rule: no lock, no question,
  and it does not depend on ICE being on.
* A rule can hold for some calls only (`only`): the manifest names the field
  of the input, the user's `config.json` its values. The server knows them as
  text, not as channels.
* A plugin that takes the place of tools never falls back to them by itself.
  Switched on and broken, it says so.
* Slack is two plugins, sending as the bot and tasks from Slack: each is of
  use without the other.

## Consequences

* The tools a plugin replaces are known by name only. A connector under
  another name is not covered until the manifest names it.
* Only sessions of deck-server have the hook. Claude elsewhere (the web, a
  plain terminal) keeps writing from the user's account.
* While a plugin is off, a command an agent remembers from before must
  refuse by itself; `slack-send` asks the server.
