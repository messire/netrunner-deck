# ADR 0008: Release channels

Status: accepted, 2026-12-14 (implemented)

## Decision

Deck and deck-server follow one of two channels, both made of GitHub releases:

* **Stable** (default): the latest release (`releases/latest/download/...`).
* **Preview**: the newest release, pre-releases included. GitHub has no
  address for that, so `release.yml` keeps a rolling `preview` release with a
  copy of that release's manifests. A fix of an older Stable does not move it
  back (`scripts/older-version.mjs`). Until it exists, Preview is Stable.

Each release carries `latest.json` (Deck, signed) and `deck-server.json`
(commit, version, the newest bot contract it reads as `bot_contract`, and URL
and SHA-256 per platform).

Stable offers its release whenever it is not the running one, also an older
one: that is the way back from Preview, with the normal installer or binary
swap. Preview only offers newer ones.

The channel is chosen in Deck (DECK CONFIG › UPDATES) and handed to every
linked deck-server, which keeps it in its `update.json`. Each deck-server
checks its channel by itself and reports it in `deck.server.info`
(`update`); Deck shows the yellow sign when anything can be installed.

Nothing installs by itself. `deck.server.update.install` makes the server
download, verify and swap its binary as before.

## Consequences

* A push to main no longer updates running deck-servers; a release does.
* A deck-server is identified by commit: a release without server changes
  is no update for it.
* Deck-servers from before the channels still follow `deck-server-latest`,
  update once from it, and then join their channel.
* Where the installer put a deck-server next to Deck, updating or rolling
  back Deck replaces that deck-server too.
