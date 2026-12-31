# ADR 0013: constructs, bots that live on a node

Status: accepted, 2026-12-23 (issues #67 to #76)

"Watch the pull requests of this repository every minute and review each new
revision" is not a chat: it has to go on when the chat is closed, Deck is
closed and the server restarted, and it must not review twice.

## Decision

* **The node runs it.** `deck_constructs::Engine` in deck-server, state next to the server's socket in
  `constructs/<id>/`, outside every RUN. A lock on the folder keeps a second server out. The owner is the
  user the server runs as; the socket and the folder are only theirs.
* **One engine.** A trigger (interval, cron, live, event) and work (check, agent, act, verify), each
  optional, instead of four kinds of bot. The spec has a contract number; another one is refused.
* **Wanted, seen and last result are separate.** `desired` is the user's, `state` adds a failure,
  `last_run` is what happened. A client that lost the node shows UNKNOWN with the time, not the old state.
* **Nothing twice.** The event is on disk before the cursor moves, `acting` is on disk before `act`
  starts. A write that was cut is `unknown`: `verify` asks the source, else the user decides. No retry goes
  round that.
* **The kernel holds the program,** not the manifest: Landlock and seccomp on Linux, an AppContainer
  in a job object on Windows. A node without that
  refuses programs, trials too. No container and no helper program to install.
* **Claude is one step without tools** on the machine's subscription, counted against the bot's day and
  the workers' limit of ADR 0011. What a source says is data between marks it cannot know.
* **A whole Claude Code is a right of its own** (`work.agent.workspace`, 2026-12-24). A Skill with tools and
  claude.ai connectors (Slack) cannot be cut into check, think and act, and as a chat with `/loop` it ended after
  7 days while its context only grew. It runs as a chat in BYPASS does, behind ICE, one round at a time in a new session. No kernel
  holds it and the engine cannot see what it wrote, so "nothing twice" is its Skill's to keep; the user allows it on
  the card even for an agent of the same node, and a trial only looks whether everything is there. It takes no
  events: what strangers write would reach a Claude that may do anything without having asked for it.
* **A harness of its own takes away and gives nothing** (`work.agent.harness`, #226, 2026-12-31). Exact names, given as a kit (ADR 0018) to a Claude Code without the
  user's settings, memory and CLAUDE.md. What the user forbids goes along, their hooks do not. An empty folder proves nothing: what Claude Code says it has (`init`) is compared with
  what was asked, and any difference refuses the start before it works. A wall it is not. `tools/bot-context` shows it with the real program. A server's name
  with other letters than `A-Za-z0-9_-` never goes into `allowedMcpServers`: Claude Code 2.1.50 and 2.1.150 drop the whole settings file for it without a word, ICE too.
* **More rights need the user**, on the bot's card. An agent has no command for that. So does every right of a bot
  that an agent of another node makes.
* **Deck is the way between nodes.** Servers do not know each other. An agent's request for another node
  waits at its server until a Deck does it there. Deck also carries a move; at every step at most one copy may run.
* **Making one is an agent's work** (MAIN hands it to a worker), with `deck-server construct` and
  [constructs.md](../constructs.md), which that command prints.

## Chats that wake themselves

A chat with a `/loop` is a bot too, one the user can talk with. It stays a chat;
CONSTRUCTS shows it beside the constructs, with OPEN as its only button.
`deck.construct.list` gives them as `chats`, read from the transcripts (`deck_agent::loops`): Claude Code
restores its jobs on `--resume` without a word, so nothing else says what still repeats. Claude Code ends
a job after 7 days; the card says how long is left. An agent starts one with `work start --loop`; without
that a `/loop` is refused, as a construct is the first choice.

## What it does not do

* No list of allowed hosts: the network is on or off.
* No isolation on macOS yet; the node says so.
* A program with a secret can use it for whatever that secret allows.
* No code is rewritten by itself after a failure.
* The history is bounded: 200 runs, 5000 keys of finished events.
