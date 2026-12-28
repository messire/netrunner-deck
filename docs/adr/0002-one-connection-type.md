# ADR 0002: One connection mechanism for every server

Status: accepted, 2026-11-24. Amended by
[ADR 0017](0017-node-sync.md): a remote machine has two bridges, one for what
a person waits for and one for the rest.

## Decision

Deck connects to every server, on this machine or another one, in exactly one
way: a channel of the `deck-server bridge` running on the server's machine.
There is no direct pipe/socket connection and no second transport.

* The bridge (`server/src/deck_server/bridge.rs`) carries any number of
  connections over its stdin/stdout. Each channel is a plain connection to an
  API socket on its machine (deck-server's or any Herdr's), so what flows in
  it is the server's own JSON-lines protocol, unchanged: Herdr-compatible.
* Deck (`src-tauri/src/endpoint.rs`, `bridge.rs`) keeps one bridge per
  machine. The address says which machine and which socket:

| address (`machine:socket`) | bridge |
|---|---|
| `local:<socket path>` | the bridge code running inside Deck (two in-memory pipes in place of stdio) |
| `user@host[:port]:/abs/path/herdr.sock` | `ssh host deck-server bridge` |

Every address is shown in that one shape. Typing just `user@host` lists the
servers there; older forms (a bare path, `\\.\pipe\…`, `ssh://…`) are still
read.

Above `endpoint.rs` nothing differs: the same runtime, connection slots,
deadlines, event pump, server registry, SERVERS row and chat view.

A channel is opened by sending its `open` frame and the request at once, so a
request costs one round trip to the bridge.

## Requirements

* Deck compiles the bridge's own source (`#[path]` include), so its own
  machine needs no extra binary and works with a stock Herdr. Running a
  separately built `deck-server.exe` as the local bridge was tried and
  dropped: Windows Defender's ML heuristic flags unsigned, never-seen
  binaries that relay stdio to a pipe.
* deck-server on every other machine Deck uses, on PATH or in `~/.local/bin`.
* SSH is the user's own OpenSSH (keys, agent, `~/.ssh/config`,
  `known_hosts`; first-seen keys accepted, changed keys refused). Deck never
  prompts.

## Transcripts

The chat view reads a Claude Code transcript where the agent runs: deck-server
answers `deck.transcript.read` / `deck.transcript.stat` on its API (handled
before Herdr's typed parse, so Herdr's schema is untouched). Deck asks the
pane's server; only a local server without them (stock Herdr) falls back to
reading `~/.claude/projects` itself.

## Addresses stay local

Host names, users and addresses live only in Deck's `preferences.json` in its
local data dir, never in the repository. Typing `user@host` lists the servers
on that host over SSH, connects the preferred one (deck-server, else Herdr)
and adds the host to discovery.

## Remote work

Clone, GitHub sign-in and COPY TO / MOVE TO are the servers' work over this
same connection ([ADR 0005](0005-clone-and-transfer.md)). Update (0.11.0):
ARCHIVE, HARNESS and UPLINK also come from the server's machine
(`deck.archive.*`, `deck.harness.*`, `deck.uplink.*`, answered by the
bridge there); Deck keeps only its own notes about them (descriptions,
pinned hacks, the pull log).
