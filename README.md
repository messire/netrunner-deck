# Netrunner Deck

A desktop terminal to your Claude Code sessions on many machines at once, with a dark neon look.

- **Deck** (the client, Tauri 2 + Solid) shows every connected server's repositories, spaces and
  sessions in one tree, and each Claude Code session as a chat.
- **deck-server** (the server, `server/`, derived from [Herdr](https://github.com/herdrdev/herdr))
  runs on each machine in the background with no window. Its sessions are Claude Code running
  headless; they keep running when Deck is closed. It keeps that machine's Claude accounts,
  switches them at the limit, and updates itself.
- A stock Herdr server works too: its panes show as terminals.

Deck reaches every server the same way, through a bridge on the server's machine: built into Deck
for this computer, `ssh host deck-server bridge` for others (two SSH connections per machine, so
that a long history does not hold up what you type). The sessions live on the servers: Deck keeps
its own notes and UI settings, and a copy of what it saw last, to show it at once.

How it fits together: [docs/architecture.md](docs/architecture.md). Decisions:
[docs/adr/](docs/adr/). What's next: [docs/plan/ROADMAP.md](docs/plan/ROADMAP.md). Changes:
[CHANGELOG.md](CHANGELOG.md).

## Install

Windows: run the installer from the [latest release](../../releases/latest). It asks what to
install ([ADR 0006](docs/adr/0006-installer-kinds.md)):

- **Client and server** (default): Deck, and deck-server for this computer's sessions.
- **Client only**: Deck, connecting to servers elsewhere.
- **Server only**: deck-server alone, for Decks on other machines.

deck-server starts when you sign in. DECK CONFIG › UPDATES shows this Deck and every linked
deck-server with what its channel offers; nothing installs until you say so. **Stable** (default) has
finished releases, **Preview** also early builds. Back on Stable, a newer Preview build can be rolled
back without reinstalling.

Linux node: `server/packaging/deck-server-linux/install.sh` installs deck-server into
`~/.local/bin` from the `deck-server-latest` release and starts it as a systemd user service.

Add a remote machine in DECK CONFIG › NODES as `user@host[:port]`. Deck uses your own OpenSSH
(keys, agent, `~/.ssh/config`) and never prompts; deck-server must be on that machine's `PATH` or
in `~/.local/bin`. Addresses are kept only in Deck's local `preferences.json`.

## Build and test

Requirements: Rust (pinned in `rust-toolchain.toml`), Node 22, on Windows the Visual Studio C++
Build Tools and WebView2. deck-server also needs Zig 0.16 for its vendored libghostty-vt (`ZIG`
pointing at `zig.exe` if it is not on `PATH`).

```powershell
npm install
npm run tauri dev          # Deck in dev mode
npm run typecheck          # tsc --noEmit
npm test                   # vitest
cargo test --manifest-path src-tauri/Cargo.toml
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
```

`node scripts/check.mjs run fast|standard|visual|full` runs only what a change needs: [docs/testing.md](docs/testing.md).

deck-server (from `server/`):

```powershell
cargo build --bin deck-server          # debug build uses the deck-server-dev dirs
cargo test -p deck-agent -p deck-accounts
```

A debug deck-server keeps its own config, sockets and accounts (`deck-server-dev`), so it runs
next to an installed one, and Deck finds it by itself. It does not update itself.
`scripts/try-deck-server.ps1` builds and starts a trial deck-server session with a separate Deck.

Browser mode: `npm run dev` and open `http://localhost:1420/` — `src/tauri.ts` stands in for the
Rust side with synthetic data, so the UI can be checked without a server.

`scripts/fake-herdr.mjs <silent|slow <ms>|ack-error|close-after-ack|ok>` is a fake server for
connection tests (point Deck at it with `HERDR_SOCKET_PATH`).

Before a push, `node scripts/neutral.mjs` looks for private data in the working tree and in the
commits that are not published yet: home paths, e-mail and private addresses, links to chats and
trackers, and the names in your own list, `~/.config/netrunner-deck/neutral-words.txt` (or
`DECK_NEUTRAL_WORDS`). The list has an entry per line, `entry => path` allows it in one file, and it
never goes into the repository. The check never prints a value; for names it prints only the number
of matches, and `--where` adds the places. To run it by itself, put `exec node scripts/neutral.mjs`
into `.git/hooks/pre-push`. Its tests: `node --test scripts/neutral.test.mjs`.

## Environment variables

| Variable | Effect |
|---|---|
| `DECK_DATA_DIR` | Deck's data dir (preferences, archive, hacks), e.g. for a test Deck |
| `HERDR_SOCKET_PATH`, `HERDR_CONFIG_DIR` | where the default local Herdr is (inside a pane: the pane's own server) |
| `RUST_LOG` | Rust log filter, default `info`; log in `%LOCALAPPDATA%\dev.messire.netrunner-deck\logs\deck.log` |

## Versioning

Versions are `X.Y.Z` ([SemVer](https://semver.org)):

- **Z (patch)**: fixes only; no change to saved state or to the required server version.
- **Y (minor)**: a new feature, mode or panel; while 0.x, also any breaking change.
- **X (major)**: 1.0.0 when the owner declares the product stable.

Changes collect under `## [Unreleased]` in [CHANGELOG.md](CHANGELOG.md); a release renames that
heading to the new version.

## Release

`package.json` holds the version; `tauri.conf.json` reads it and `npm run version:sync` copies it
into `src-tauri/Cargo.toml` (CI fails on a mismatch, `npm run version:check`).

```powershell
npm version 0.15.0 --no-git-tag-version
npm run version:sync
git commit -am "release: v0.15.0" && git tag v0.15.0 && git push && git push --tags
```

`.github/workflows/release.yml` builds the signed NSIS installer on the tag, with the Windows
deck-server from `deck-server-latest` inside, and publishes a GitHub Release with `latest.json`
and `deck-server.json` for the updaters. A tag with a suffix (`v0.20.0-preview.1`) is a pre-release:
only the Preview channel offers it. Every push to stage makes one; previews are counted per version,
from 1. The rolling `preview` release points at the newest release of
either kind. The signing key lives outside the repository; the workflow reads it from the secrets
`TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Its public half is
`plugins.updater.pubkey` in `tauri.conf.json`.

Every push to main that touches `server/` refreshes the `deck-server-latest` builds
(`.github/workflows/deck-server.yml`); a release takes its deck-server from there, so wait for that
workflow before tagging. Running servers are offered it with the release, not with the push.

## License

Deck: see [LICENSE](LICENSE). deck-server is derived from Herdr (Apache-2.0): see
[server/LICENSE](server/LICENSE) and [server/NOTICE](server/NOTICE).
