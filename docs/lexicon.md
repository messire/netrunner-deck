# Netrunner Deck Lexicon

Every word Deck shows for its own concepts comes from `src/lexicon/`. Change a term there and it
changes everywhere. This is copy only: ids, storage keys, API methods and wire values keep their
names (`session_id`, `servers_list`, `deck.harness.*`).

Deck has three registered lexicon sets: **Netrunner** (the owner-approved Lexicon v1, #15, the
default), **Standard** (the same contract in ordinary technical words, #21) and **Zen** (the
owner-approved Zen terms over Standard, #27). Which one is shown
is the appearance choice `lexicon` (`src/appearance.ts`, ADR 0010); theme and colour mode never
change it, and it never changes them. While the user has chosen no set, the shown family's own is
used (`ThemeFamily.lexicon`; Classic: Standard, the others: Netrunner), see `lexiconOf` (#40).

| File | What it holds |
| --- | --- |
| `src/lexicon/sets/netrunner.ts`, `sets/standard.ts`, `sets/zen.ts` | the base words of each set: entities, section names, verbs, states, participles, exceptions |
| `src/lexicon/terms.ts` | the contract (`Vocabulary`) and `buildTerms`: actions, messages, empty states and link states derived from a set's base words; the protected names; `LEGACY_SEARCH`, the pre-v1 search words |
| `src/lexicon/index.ts` | the provider: `lexicon`, `count`, `noun`, `plural`, `runState`, `chatState`, `daemonState`, `lexiconFor(id)`, `live` |
| `src/lexicon/copy.ts` | `wording`: complete sentences, hints and labels of each surface, built from a set's terms (`buildWording`) |
| `src/lexicon/native.ts` | `nativeError`: Deck's own native-side errors in the active set's words |
| `src/lexicon/audit.ts`, `lexicon.test.ts` | the checks: nothing else spells these words, no label is kept from import time, every set complete |
| `src/lexicon/__fixtures__/netrunner-v1.json` | every Netrunner word and sentence as v1 approved them; the set must keep building exactly these, and a Netrunner word missing from it fails the test (a new one is added on purpose) |

## Provider

`lexicon` and `wording` are read-only views over the active set. Every property is looked up on
access (`lexicon.sections.runs` reads `appearance().lexicon`, then the built set), so a label read
in JSX, in a `createMemo` or a `createEffect` follows a switch at once: no restart, no remount, open
menus, the command list, tooltips, `aria-label`s and placeholders included. A nested object kept in
a variable (`const s = lexicon.sections`) and a builder kept in a variable
(`const f = wording.title.links`) still follow the choice. Each set is built once, on first use.

The active set's id is a memo over `appearance().lexicon` alone (plain equality): a theme or mode
switch re-runs no reader of the words. A lexicon switch re-runs only what reads words, and nothing
keyed is rebuilt: rows (`byKind`, `groupRows`), menu items and palette entries hold no copied label.

What does **not** follow a switch, on purpose: a string copied out at import or when a component is
set up (forbidden, see below), and text already delivered — an alert, an error line, a transfer
result, a sync result line, transcript and terminal history. Those keep the words they were written in.

Edge cases of the views (`live` in `index.ts`): an array (`lexicon.protectedTerms`) is returned as the
set has it; `JSON.stringify` and `{ ...view }` read a view like a plain object, `structuredClone`
refuses it. To keep or send words, take a plain snapshot with `lexiconFor(id)` / `wordingFor(id)`;
the test checks that no source clones a view.

Rules for code:

- Read labels where they are shown. Never `const X = lexicon.…` / `wording.…` at module level or
  in a component's body outside JSX; use a function (`const label = () => wording.x.y`), a getter,
  or a table built once per set (`cached`) behind `live(() => table(activeLexicon()))` (see
  `KIND_LABEL` in `harness.ts`).
- Something kept while it is shown (a context menu, a wizard step, a palette entry, a progress line)
  holds a getter or a thunk, not the words: `{ get label() { return lexicon.actions.identity.switch; } }`.
  An open menu then follows a switch.
- A keyed row (`<For>`) never carries a label: look it up in the JSX (`kindLabel(g.kind)`), or a
  switch makes new rows and remounts them.
- An effect that is not about wording reads its words under `untrack` (the notification effect).
- `lexicon.test.ts` scans every source for kept reads (`staticReads` in `audit.ts`): at module
  level, in a component's body outside JSX (a capitalised top-level function or a default export),
  in an `onMount` callback, through `import * as L`, a call of a top-level helper that reads the
  lexicon at import or set-up, words passed straight to a `setX(…)` signal setter, and a re-export
  of the lexicon's names outside `src/lexicon`. Not seen: a helper called through another helper,
  words passed through a component's props and kept there, and code that receives words as plain
  strings. Words stored on purpose (delivered error and result lines) are listed in the test with
  their reason.
- Command ids never depend on the set. A command's search keys are derived (`searchWords` in
  `actions.ts`): every registered set's label and hint for that command, plus the pre-v1 words of
  `LEGACY_SEARCH` (the only hand-kept search words). The test types every set's label and hint of
  every command in every set and expects to find it.

## Sets and derivation

A set gives only base words (`Vocabulary` in `terms.ts`, every key required, so an incomplete set
does not type-check):

1. `entities` — upper-case one/many; the word in a sentence is the same, lower-cased.
2. `sections` — the explicit section names; they win over anything derived.
3. `verbs`, `states`, `phrases` (participles and small words: `REBOOTING`, `DETECTED`, `SCANNING`,
   `on standby`, `linked`). Every verb and every phrase of a set is its own word. A word form is
   never built from a verb (`${verb}NING`, `${verb}d`): it is a phrase or a state.
4. `flavor` — approved one-off wording; `""` for a purely decorative sign (the surface keeps its
   decoration, only the phrase is absent).
5. `appearance` — the labels of DECK CONFIG › OPTICS: its rows (`theme`, `mode`, `lexicon`), the
   colour modes (`dark`, `light`, `system`) and `name`, the set's own name as a lexicon choice.
6. `copy` — optional: a whole sentence (or a label) of `wording` replaced by path, only where the
   shared one is not grammatical, not precise or does not fit its slot in this set's words. Each one
   is listed below and value-tested.

Everything else is derived the same way for every set: precedence is explicit section / flavor
name > entity > derived label (`verb + entity`, `entity + state`, `NO + entity`). There are no
per-screen dictionaries and no string replacement.

**Letter case and symbols belong to the surface, not to the set.** The builders put a label in
upper case and a sentence in sentence case for every set alike, and symbols (`▞`, `+`, `⚙`, `■`)
are in the shared builder. A Standard label in a slot where Netrunner has an upper-case label is
upper case too, so swapping sets changes words only (`lexicon.test.ts` checks the case per slot).
Lexicon never chooses fonts, colours or effects; the theme never chooses words.

## Adding a set

1. Add its id to `LexiconId` in `src/appearance.ts` (the stored choice accepts it).
2. Write `src/lexicon/sets/<id>.ts` with a complete `Vocabulary`, and register it in
   `LEXICON_SETS` (`src/lexicon/index.ts`).
3. Keep each word's strict meaning (the "Not to be confused with" column below). Search needs
   nothing: every set's labels find every command.
4. Run `npm test`: completeness, grammar (articles, counts, repeated words), statuses, search and the
   letter-case check cover the new set. A sentence that the test finds ungrammatical gets a `copy`
   exception, listed here.
5. Give the set its `appearance` labels, `name` included: it is how the set is offered in
   DECK CONFIG › OPTICS (shown in every set alike); the screen lists every registered set.
6. Any new term, section name or exception for **Netrunner** still needs the owner's approval.

## Entities

| Concept | Netrunner | Standard | Zen | Not to be confused with |
| --- | --- | --- | --- | --- |
| Claude session | RUN | SESSION | PATH | a tab stays TAB, a pane stays PANE |
| Claude account | IDENTITY | ACCOUNT | AVATAR | a GitHub sign-in |
| deck-server / Herdr server | NODE | SERVER | TEMPLE | the machine it runs on stays "machine" |
| agent (Claude in a pane, an agent definition of the harness) | DAEMON | AGENT | SPIRIT | `agent`; orchestrators and workers are named by MAIN, never by this word |
| what a run started in its background | DAEMON | BACKGROUND TASK | SPIRIT | `daemon` (#75): the panel beside a chat |
| a bot a node runs by itself | CONSTRUCT | BOT | SHIKIGAMI (the same in both numbers) | `construct` (#75); a daemon ends with its run, a construct lives on its node |
| one piece of a bot's work, in its queue | GIG | TASK | TASK | `task` (#121); a background task is a `daemon` |
| harness (Claude Code configuration) | LOADOUT | HARNESS (pl. HARNESSES) | DISCIPLINE | |
| network connection to a node | LINK | CONNECTION | CONNECTION | sign-ins to outside services: CONNECTIONS / SIGN-INS |
| usage limit | QUOTA | USAGE LIMIT | USAGE LIMIT | |
| quickhack | QUICKHACK | QUICK ACTION | TALISMAN | |
| notification | ALERT | NOTIFICATION | NOTIFICATION | |
| also | ARCHIVE, MESSAGE, REQUEST, ATTACHMENT | the same | the same | |

## Standard set

Sections: SESSIONS · SESSION MAP · ACCOUNTS · SERVERS · HARNESS · HARNESS SYNC · HARNESS CATALOGUE ·
ARCHIVE · QUICK ACTIONS · BOTS · PULL LOG · BACKGROUND TASKS · PREFERENCES · COMMAND PALETTE · SECRETS · CHAT ·
SIGN-INS · NOTIFICATIONS · SERVER RESTARTS · UPDATES · GUARDS · PLUGINS · APPEARANCE. The product name stays
NETRUNNER DECK.

| Netrunner | Standard | Kind |
| --- | --- | --- |
| INIT · EXECUTE · ABORT · TERMINATE · ESTABLISH · OPEN · REBOOT · SLOT / UNSLOT | START · RUN · INTERRUPT · STOP · OPEN · SHOW · RESTART · PIN / UNPIN | verbs (others are the same) |
| INITIALIZING · EXECUTING · STANDBY · ABORTED · TERMINATED · FLATLINED · DEPLETED | STARTING · RUNNING · IDLE · INTERRUPTED · STOPPED · CRASHED · EXHAUSTED | states (others are the same) |
| ESTABLISHING · DETECTED · REBOOTING · SLOTTED / UNSLOTTED · linked | OPENING · FOUND · RESTARTING · PINNED / UNPINNED · connected | participles |
| LATER, CHOOM · MEMORY DEFRAG · AFTERLIFE | LATER · CONTEXT COMPACTION · (no phrase: decorative) | exceptions |
| UNIDENTIFIED (archived entry without a name) | UNNAMED | phrase |

Examples: RESUME SESSION, SWITCH ACCOUNT, OPEN CONNECTION, SHOW ARCHIVES, RESCAN SERVERS,
RESTART SERVER, STOP SERVER, UNPIN QUICK ACTION, SESSION COMPLETE, USAGE LIMIT EXHAUSTED,
SERVER CRASHED, BACKGROUND TASK STOPPED, NO SERVERS FOUND, NO ACTIVE CONNECTIONS, CONNECTION LOST.

Standard's RUN (execute) is only on the quick-action buttons and in the palette's key help, never a
command's label, so it cannot be mistaken in search for Netrunner's RUN (a session); the test checks it.

Standard's `copy` exceptions, each value-tested:

| Path | Standard | Why |
| --- | --- | --- |
| `rig.note` | Idle sessions reload at once, running ones after their turn. … | "Sessions idle reload" is not English |
| `vault.none` | NO ACTIVE CONNECTIONS. SECRETS live on a server's machine. | SECRETS is plural |
| `comms.deckOnly` | attachments need a session on a deck-server | not "a deck-server server" |
| `comms.tooOld` | this deck-server is too old to take files; … | not "this server's deck-server" |
| `comms.abort` | ■ INTERRUPT TURN | the button stops the turn, not the session |
| `menu.refreshIdentitiesHint` | accounts and usage limits | every account has its own limits |
| `title.rebootPending` | harness synced: a server needs a restart (PREFERENCES › SERVER RESTARTS) | not "a restart (SERVER RESTARTS)" |
| `config.linkColumn` | ON | CONNECTION is wider than the 56 px switch column of PREFERENCES › SERVERS |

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

| Reported | Run | Daemon | Standard |
| --- | --- | --- | --- |
| `working` / `running` | EXECUTING | EXECUTING | RUNNING |
| `blocked` | INPUT REQUIRED | | INPUT REQUIRED |
| `idle` | STANDBY | | IDLE |
| `done` | COMPLETE | COMPLETE | COMPLETE |
| `failed` | | FAILED | FAILED |
| `stopped` | | TERMINATED | STOPPED |
| `unknown` | UNKNOWN | | UNKNOWN |

A status the lexicon does not know is shown under its own name, never as a guess.

## Exceptions

Netrunner only: `LATER, CHOOM` (put a reboot off) · `MEMORY DEFRAG` (Claude compacted the context) ·
`FLATLINED` (a critical failure) · `AFTERLIFE` (decorative sign). Standard says LATER, CONTEXT
COMPACTION and CRASHED, and shows no sign: the tab bar keeps its separator and the Glitch element
(decoration belongs to the surface), only the phrase is absent.

## Protected

Never translated: repository, worktree, branch, commit, pull, push, clone, fetch, merge, diff, shell,
terminal, tab, pane, model, token, context, permission mode, MCP, skill, hook, rule, SSH, API, CLI,
Git, GitHub, Claude, Codex, Gemini, Copilot, Herdr, MAIN (deck-server's flag of an orchestrator
chat, ADR 0011: MAKE MAIN / UNSET MAIN in a chat's menu, ↩ MAIN in a worker's head, + NEW MAIN and the MAIN header in RUNS ›
ORCHESTRATORS, the same in every set). The RUNS tab names ORCHESTRATORS and REPOSITORIES (short
ORCH / REPOS on a narrow panel) are the same in every set too; STANDALONE takes the set's word for
runs, and the ACTIVITY MATRIX legend and problem rows use the set's states (EXECUTING, STANDBY,
INPUT REQUIRED, FAILED). Also program names (`deck-server`), file names,
paths, ids, what the user or Claude wrote, output of git, ssh and the CLI, and Claude Code's own
descriptions of its slash commands.

## Adding a term

A new entity, section, state or exception needs the owner's approval, and a word in every set. A new
sentence that uses existing terms goes to `wording` (`buildWording`), built from the terms, never
spelling a set's word. `lexicon.test.ts` reads the sources and fails when a label outside the
lexicon uses an old word or spells a canonical one of either set; a literal that may stay is listed
there in `ALLOWED` with its reason.

## Approved by the owner (2026-12-16)

### Standard

Every Standard word that #15 does not give as the "existing" name, approved by the owner on 2026-12-16 (chosen for
#21 where #15 has no ordinary word, or where the plain word is not unambiguous):

| Netrunner | Standard | Why |
| --- | --- | --- |
| LATER, CHOOM | LATER | put a reboot off |
| MEMORY DEFRAG | CONTEXT COMPACTION | Claude compacted the context |
| INIT, INITIALIZING | START, STARTING | a session or an agent starting |
| EXECUTE | RUN | RUN QUICK ACTION, the RUN button, ENTER RUN in the palette; never a command label (search) |
| ESTABLISH, ESTABLISHING | OPEN, OPENING (CONNECTION) | apart from SHOW (a view); ESTABLISH CONNECTION did not fit where ESTABLISH LINK does |
| OPEN (a view) | SHOW | SHOW ARCHIVES, SHOW HARNESS, SHOW PULL LOG; OPEN is the connection's |
| DETECTED | FOUND | a server found by a scan (NO SERVERS FOUND) |
| REBOOT, REBOOTING | RESTART, RESTARTING | a server restart |
| TERMINATE, TERMINATED | STOP, STOPPED | STOP SERVER, STOP BACKGROUND TASK; the reported daemon state is `stopped` |
| QUOTA DEPLETED | USAGE LIMIT EXHAUSTED | EXHAUSTED also reads alone; REACHED did not |
| QUICKHACK(S) | QUICK ACTION(S) | "Quickhack" was the feature's own name; SHORTCUT would collide with keyboard shortcuts |
| SLOT / UNSLOT, SLOTTED | PIN / UNPIN, PINNED | putting a skill on the QUICK ACTIONS rail |
| UPLINK | PULL LOG | the screen lists what each git pull brought in |
| RIG CONTROL | SERVER RESTARTS | the subsection restarts servers after a HARNESS SYNC |
| ICE | GUARDS | each server's checks of commands; COMMAND GUARDS wraps in the PREFERENCES list |
| CYBERWARE | PLUGINS | Herdr's plugin format |
| ARCHIVES (section) | ARCHIVE | #15's "existing" name; the command is SHOW ARCHIVES |
| CONNECTIONS (section) | SIGN-INS | sign-ins to outside services (GitHub); CONNECTIONS is the plural of the network link. Alternative: ACCOUNTS ELSEWHERE / INTEGRATIONS |
| LINK (column head) | ON | the switch column of PREFERENCES › SERVERS (`config.linkColumn`) |
| linked (prose) | connected | "on every connected server" |
| FLATLINED | CRASHED | critical failure of a process or a server |
| STANDBY | IDLE | |
| OPTICS (section) | APPEARANCE | the DECK CONFIG section for theme, colour mode and lexicon (#22) |
| CHROME | THEME | the theme family row |
| VISION MODE | COLOR MODE | the colour mode row |
| SLANG | TERMINOLOGY | the lexicon row |
| RESET OPTICS | RESET APPEARANCE | resets these three choices only (`RESET` + the section name) |
| ABORT, ABORTED | INTERRUPT, INTERRUPTED | interrupting the turn; ABORT CLONE becomes INTERRUPT CLONE; the chat button says INTERRUPT TURN |
| UNIDENTIFIED | UNNAMED | an archived entry without a name |
| AFTERLIFE | — | decorative: the phrase is absent, the decoration stays |

Standard layout, checked at 100 % and 125 % (`scripts/visual/scenarios-standard.mjs`): the
SESSION MAP legend is cut at its right edge (`□ S…`; Netrunner's legend is cut there too, SHELL is
not visible at all); a server name in the first-start sidebar is cut two letters earlier than in
Netrunner (OPEN CONNECTION is a little wider than ESTABLISH LINK); a few lines of prose wrap where
Netrunner's do not (NOTIFICATIONS header, a sign-in card, a transfer warning).

### Netrunner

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
| Reports in a MAIN chat (#58, #59) | REPLY, REPLY TO, CLOSED | named in the issues; v1 has no word for answering. OPEN RUN, CLOSE RUN, RESTORE RUN are v1 verbs and its word for a run |
| QUICKHACKS slots (#60–#62) | CHANGE ICON, RESET, COPY PATH, MOVE UP, MOVE DOWN, PARAMETERS; the names of the views and icons | named in the issues; plain words, the same in every set |
| Constructs panel (#76) | ACTIVE, PAUSED, FAILED, STOPPED, UNKNOWN; PAUSE, RESUME, RETRY, DETAILS, ALLOW; the facts in its details (WHEN, MAY, KEYS, LIMITS …) | states and buttons named in the issue; plain words, the same in every lexicon |
| DECK CONFIG › OPTICS (#22, approved 2026-12-16) | OPTICS; rows CHROME, VISION MODE, SLANG; RESET OPTICS | v1 has no word for the appearance settings. OPTICS: the Kiroshi optics through which a netrunner sees the deck; CHROME: the deck's visible chrome; SLANG: street slang, the words the deck uses. Alternatives considered: INTERFACE (plain), SKIN, HUD. The choices are not lexicon words: DARK / LIGHT / SYSTEM are the same in every set, a theme is its product name (NETRUNNER, PLAIN · TEST FIXTURE) and a lexicon set is named by itself (NETRUNNER, STANDARD) |

### The life of bots (#121, approved 2026-12-26)

The sentences built with these words are in `copy.ts`: `constructs`, `decide`, `tasks`, `ledger`, `botArchive`, `migration`, `alerts.decision(s)`.

Proposed, waiting for the owner (#142): the section `tasks` (GIGS / TASKS / TASKS, the approved word of the entity), and the working English of `copy.ts`: `providers` (whom work can run on), `work` (tasks that outlive a session), `catalog` (roles, what was learned, the index) and `curator` (what betters the roles by itself).

| Slot | Netrunner | Standard | Zen | Why |
| --- | --- | --- | --- | --- |
| `entities.task` | GIG, GIGS | TASK, TASKS | TASK, TASKS | what a runner in Night City is hired for |
| `sections.decisions` | YOUR CALL | DECISIONS | DECISIONS | what waits for the user's word; REQUEST is a chat's |
| `sections.telemetry` | TELEMETRY | STATISTICS | ABACUS | what the model calls of the nodes cost (#153); its other words are in `copy.ts`, `telemetry` |
| `sections.health` | SYSTEM HEALTH | SYSTEM HEALTH | PULSE | proposed, waiting for the owner (#169): where Deck is slow; its other words are in `copy.ts`, `health` |
| `wording.telemetry.bot` | same words | same words | same words | approved by the owner on 2026-12-31 (#219): what a bot's runs were for and how they ended, in `copy.ts`; with `task`, `rounds`, `itself`, `copyId` and `copied` of #218 |
| `wording.wakes` | same words | same words | same words | proposed, waiting for the owner (#222): what sets a bot to work, its AI calls while nothing changes, and what its trial saw of that, in `copy.ts` |
| `wording.advice` | same words | same words | same words | proposed, waiting for the owner (#229): MAKE IT CHEAPER, the advice for a bot, its comparison, applying it and the way back; WORKS WITH and ITS LOADOUT (the approved word) in its details (#226, #227), in `copy.ts` |
| `wording.telemetry.bot.proof`, `proofOther`, `notCovered` | same words | same words | same words | proposed, waiting for the owner (#223): what became of the results a bot reported itself, in `copy.ts` |
| `wording.telemetry.pickFirst`, `pickLast`, `longest`, `noFuture` | same words | same words | same words | proposed, waiting for the owner (#263): what the next press in the calendar of the period is and which days it does not take, in `copy.ts` |
| `wording.telemetry.waste` | same words | same words | same words | proposed, waiting for the owner (#225): WORTH A LOOK, the bots that may ask the model for nothing, in `copy.ts` |
| `flavor.healthClear` | NOTHING FOUND, CHOOM | NOTHING FOUND | STILL WATER, NOTHING FOUND | proposed (#169): said only when everything was measured and nothing is wrong |
| `flavor.overloaded` | redlined | overloaded | overburdened | proposed (#169): "CPU redlined" |
| `sections.ledger` | MEMORY | RECORDS | RECORDS | what a construct remembers of its way: decisions, attempts, results |
| `states.succeeded` | GIG DONE | DONE | DONE | how a life ended |
| `states.calledOff` | CALLED OFF | CANCELLED | CANCELLED | FLATLINED means that something broke |
| `states.expired` | OUT OF TIME | EXPIRED | EXPIRED | |
| `states.replaced` | REPLACED | REPLACED | REPLACED | |
| `flavor.allQuiet` | ALL QUIET, CHOOM | NOTHING TO DECIDE | NOTHING TO DECIDE | no question is open |

ALLOW ONCE, DECLINE, ANSWER, LATER, BEFORE, AFTER, UNDO and the names of the facts are plain words, the same in every set. What an agent says of its own question
stands under "own words" with "Not checked by anyone": no set may word it as Deck's advice.

## Zen set (ZEN-04 #27)

`src/lexicon/sets/zen.ts`: the owner's approved Zen dictionary, and Standard's word for every other
slot (the set spreads `standard` and overrides only these). No other atmospheric term is made up:
where Zen has no approved word, the plain Standard word shows. Derived labels come from the shared
builders (ADD AVATAR, SWITCH AVATAR, REMOVE AVATAR, ACTIVE, RESTART TEMPLE, PIN TALISMAN, 3 PATHS).

| Standard | Zen | Where |
| --- | --- | --- |
| NETRUNNER DECK | ZEN DECK | the window's own label (`sections.app`); installer, executable, package names, deck-server and every id stay |
| SESSION(S) | PATH(S) | entity `run` |
| SESSION MAP | GARDEN | `sections.activityMatrix` |
| ACCOUNT(S) | AVATAR(S) | entity `identity`: ADD / SWITCH / REMOVE AVATAR, ACTIVE |
| SERVER(S) | TEMPLE(S) | entity `node`; SERVER RESTARTS becomes TEMPLE RESTARTS by the same derivation |
| AGENT(S), BACKGROUND TASK(S) | SPIRIT(S) | entities `agent`, `daemon` |
| BOT(S) | SHIKIGAMI | entity `construct` |
| HARNESS | DISCIPLINE | entity `loadout`: DISCIPLINE SYNC, DISCIPLINE CATALOGUE |
| ARCHIVE (section) | SCROLLS | `sections.archives` only; the verb and state stay ARCHIVE / ARCHIVED |
| QUICK ACTION(S) | TALISMAN(S) | entity `quickhack` |
| PULL LOG | MESSENGER | `sections.uplink` |
| PREFERENCES | HARMONY | `sections.deckConfig` |
| COMMAND PALETTE | RITUALS | `sections.commandInterface` |
| SECRETS | SEALS | `sections.keyVault` |
| CHAT | DIALOGUE | `sections.comms` |
| STANDARD (lexicon choice) | ZEN | `appearance.name` |

Not changed by Zen: chat content, user and session names, CLI output, git words, ids and raw
diagnostics, and `[server]`, Herdr's server and deck-server, which are names of programs and
config keys. Deck's own native errors (`native.ts`) speak the active set's words, as in Standard. A stored choice of another set
reads as before; an unknown one falls back to Netrunner.

Zen's `copy` exceptions are Standard's eight, said in Zen's words (`rig.note`, `vault.none`,
`comms.deckOnly`, `comms.tooOld`, `comms.abort`, `menu.refreshIdentitiesHint`,
`config.linkColumn`, `title.rebootPending`). `lexicon.test.ts` checks the dictionary, that every
other word is Standard's, that no Standard noun is left where Zen has its own term, and the shared
completeness, grammar, case and search checks.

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
| DECK CONFIG › OPTICS (#22) | `Appearance.tsx`, `appearanceView.ts` | done; its Netrunner words approved 2026-12-16 |
| Sign-in, new tab, worktree, repository | `SignInCard.tsx`, `GitHubSignInCard.tsx`, `New*.tsx` | done |
| Bots: decisions, queue, records, archive, update report (#121) | `BotDecisions.tsx`, `BotDetails.tsx`, `BotArchive.tsx`, `decisions.ts` | done; its Netrunner words approved 2026-12-26 |
| System alerts | `notify.ts`, `App.tsx` | done; the native side shows the text it is given |
| Native errors | `src-tauri` through `native.ts` | Deck's own are reworded, the rest is raw diagnostics |
| Windows installer | `src-tauri/windows/installer.nsi` | not changed: plain words for people who have not seen Deck yet |
