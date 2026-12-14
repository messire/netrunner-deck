# Netrunner Deck Lexicon v1

Every word Deck shows for its own concepts comes from `src/lexicon/`. Change a term there and it
changes everywhere. This is copy only: ids, storage keys, API methods and wire values keep their
names (`session_id`, `servers_list`, `deck.harness.*`).

| File | What it holds |
| --- | --- |
| `src/lexicon/terms.ts` | entities, sections, verbs, derived actions, states, messages, empty states, approved exceptions, hidden search aliases, protected names |
| `src/lexicon/index.ts` | `lexicon` (all of the above) and the builders `count`, `noun`, `plural`, `runState`, `daemonState` |
| `src/lexicon/copy.ts` | `wording`: complete sentences, hints and labels of each surface, built from the terms |
| `src/lexicon/native.ts` | `nativeError`: Deck's own native-side errors in the lexicon's words |
| `src/lexicon/audit.ts`, `lexicon.test.ts` | the check that nothing else spells these words |

## Entities

| Concept | Shown as | Not to be confused with |
| --- | --- | --- |
| Claude session | RUN | a tab stays TAB, a pane stays PANE |
| Claude account | IDENTITY | a GitHub sign-in |
| deck-server / Herdr server | NODE | the machine it runs on stays "machine" |
| agent, sub-agent | DAEMON | |
| harness (Claude Code configuration) | LOADOUT | |
| network connection to a node | LINK | CONNECTIONS: sign-ins to outside services |
| usage limit | QUOTA | |
| also | QUICKHACK, ARCHIVE, ALERT, MESSAGE, REQUEST, ATTACHMENT | |

## How a label is built

1. An approved section name or exception wins (`sections`, `flavor`).
2. Otherwise the canonical entity.
3. Otherwise action + entity or entity + state, derived once in `terms.ts`
   (`lexicon.actions.run.resume` is `RESUME RUN`).

Components take the complete label. They do not join words themselves. Labels are upper case,
sentences are in sentence case; counted words go through `count`.

Words that must not be swapped:

- CLOSE (ends, may be archived) · ARCHIVE (kept for restore) · REMOVE (off a list, nothing lost) · DELETE (data is gone)
- ABORT (interrupt the turn) · TERMINATE (end the process)
- SCAN / RESCAN (look for things) · REFRESH (read again what is shown)
- LINK CLOSED (on purpose) · LINK LOST (a failure)
- STANDBY (nothing is asked) · INPUT REQUIRED (it waits for you) · COMPLETE (it said it finished)

## States

| Reported | Run | Daemon |
| --- | --- | --- |
| `working` / `running` | EXECUTING | EXECUTING |
| `blocked` | INPUT REQUIRED | |
| `idle` | STANDBY | |
| `done` | COMPLETE | COMPLETE |
| `failed` | | FAILED |
| `stopped` | | TERMINATED |
| `unknown` | UNKNOWN | |

A status the lexicon does not know is shown under its own name, never as a guess.

## Exceptions

`LATER, CHOOM` (put a reboot off) · `MEMORY DEFRAG` (Claude compacted the context) ·
`FLATLINED` (a critical failure) · `AFTERLIFE` (decorative sign).

## Protected

Never translated: repository, worktree, branch, commit, pull, push, clone, fetch, merge, diff, shell,
terminal, tab, pane, model, token, context, permission mode, MCP, skill, hook, rule, SSH, API, CLI,
Git, GitHub, Claude, Codex, Gemini, Copilot, Herdr. Also program names (`deck-server`), file names,
paths, ids, what the user or Claude wrote, output of git, ssh and the CLI, and Claude Code's own
descriptions of its slash commands.

## Adding a term

A new entity, section, state or exception needs the owner's approval. A new sentence that uses
existing terms goes to `wording`. `lexicon.test.ts` reads the sources and fails when a label outside
the lexicon uses an old word or spells a canonical one; a literal that may stay is listed there in
`ALLOWED` with its reason.

## Waiting for the owner

Used where v1 has no exact term, or built from v1 words in a combination it does not list:

| Where | Text | Why |
| --- | --- | --- |
| Herdr workspace | SPACE | v1 has no word for it, kept |
| DECK CONFIG › NODES | TERMINATE NODE | was STOP SERVER; v1 lists TERMINATE only for daemons |
| DECK CONFIG › NODES | REMOVE MACHINE | removes the machine with all its nodes, so not REMOVE NODE |
| COMMS | EXECUTING… | was a rotating "Jacking in / Ripping / Decrypting…"; v1 does not list those as exceptions |
| Start-up failure | DECK FLATLINED | was DECK FAULT |
| Found by a scan | DETECTED, NO LINK | was FOUND, NOT CONNECTED |
| Transfers | TRANSFER COMPLETE, LOADOUT TRANSFER COMPLETE | v1 has no transfer messages |
| ARCHIVES | RESTORED | an entry that was reopened; v1 has only LINK RESTORED |
| RIG CONTROL | READING NODE…, NO REMOTE REBOOT | v1 has no such states |
| UPDATES | STABLE, PREVIEW, ROLL BACK, CHECK NOW, UP TO DATE | the section was asked for; v1 has no words for channels |

## Migration checklist (v0.17.0)

| Surface | Source | Status |
| --- | --- | --- |
| Title bar, first start, offline line | `App.tsx` | done |
| Node menu | `ServerMenu.tsx`, `ServerSections.tsx` | done; UNAVAILABLE kept (a list that could not be read is not an empty one) |
| RUNS, IDENTITIES, ACTIVITY MATRIX | `Sidebar.tsx` | done |
| Key bar, tab bar | `KeyBar.tsx`, `TabBar.tsx` | done |
| COMMAND INTERFACE | `Palette.tsx`, `actions.ts` | done; old words still find commands |
| Context menus | `App.tsx`, `ContextMenu.tsx`, `TerminalView.tsx` | done |
| COMMS, requests, DAEMONS | `ChatView.tsx`, `AskCard.tsx`, `AgentsPanel.tsx` | done; text sent to Claude is unchanged |
| QUICKHACKS | `QuickHacks.tsx` | done |
| LOADOUT, catalogue and sync | `HarnessView.tsx`, `HarnessSync.tsx`, `harness*.ts` | done |
| ARCHIVES, UPLINK | `ArchiveView.tsx`, `UplinkView.tsx` | done |
| Transfers | `TransferDialog.tsx`, `HarnessTransferDialog.tsx`, `transfer.ts`, `jobs.ts` | done |
| DECK CONFIG: all subsections, ADD NODE | `Prefs.tsx`, `AddHostDialog.tsx`, `Connections.tsx`, `Secrets.tsx`, `RigControl.tsx` | done |
| Sign-in, new tab, worktree, repository | `SignInCard.tsx`, `GitHubSignInCard.tsx`, `New*.tsx` | done |
| System alerts | `notify.ts`, `App.tsx` | done; the native side shows the text it is given |
| Native errors | `src-tauri` through `native.ts` | Deck's own are reworded, the rest is raw diagnostics |
| Windows installer | `src-tauri/windows/installer.nsi` | not changed: plain words for people who have not seen Deck yet |
