# ADR 0018: tasks that outlive a session, on any provider

Status: proposed, 2026-12-29 (issues #131 to #144). Not accepted by the owner yet. Amends ADR 0007 as listed; touches 0003, 0004, 0009,
0011 and 0016; builds on 0017.

## Context

What a chat was doing exists only in its transcript. When it is cut, another provider cannot go on, nobody checks who may see the project's
data when the login changes, and nothing learned is used again. ADR 0007 excluded an engine, workflows, a queue and memory because an earlier
attempt decided for the model. The reason holds; the exclusion is wider than the reason.

## Decision

**The model decides, the server keeps, checks and carries out.** If two sensible people could disagree about the answer, it belongs to MAIN or
the user. Facts, rules the user set and bookkeeping are the server's.

| ADR 0007 says | Now |
|---|---|
| no task engine | **Replaced:** a task is a server record: goal, limits, attempts, one owner, effects, what is next |
| no workflows | **Narrowed:** MAIN may hand over a *plan as data*. The server checks it and starts what is ready; it never writes, extends or reorders one, and has none built in |
| no queue | **Replaced for tasks:** a task may wait on disk. Order, ageing and state steps are the bots' own functions, not a second implementation |
| no memory | **Replaced** by a catalogue of checked, versioned items with a scope and a way back |
| "The appended paragraph is the only text Deck adds" | **Narrowed:** a task's worker also gets its role and brief |
| "The user's own harness is untouched" | **Stays** for the user's chats and MAIN; a worker with a role gets a chosen set |
| Subscription only | **Stays and widens** to each provider's own keys and overage |
| the agent decides how to split; `work`; meter; accounts, AUTO-SWITCH, one "continue" | **Stay** |

**Opt-in.** Two switches, both off: `policy.json` (absent) and `tasks` in `orchestra.json` (absent). With both off every chat, worker, bot,
question, prompt and account switch is that of today: `work start` opens no task, a worker's question is a card, nothing new is asked or
refused. A task exists only when begun by `task open` or `task plan`. Cards stay the default inside tasks too; a policy may say
`questions: "hold"`.

**Not here:** tasks across nodes; merge or release by the server; a paid API; a model that picks models; embeddings; several people on one login.

One worker is the default, a plan the exception: on four simple tasks an earlier orchestration had equal success and took 1.9 to 3.9 times as
long.

## Defaults, until the owner says otherwise

Each can be taken back.

| | Question | Default |
|---|---|---|
| D1 | is this ADR accepted; when is `tasks` on by default | proposed; off until #143 is accepted |
| D2 | which accounts and providers see which projects | no `policy.json`: as today, and the UI says "not limited" |
| D3 | what is risky in a project *with* a policy | a push of `work/*` is allowed; PR, merge, publish and deploy ask. Without a policy: ICE as it is |
| D4, D5 | driving Codex's built-in login unattended; Gemini under its terms | built on fakes, `enabled: false` |
| D6 | automatic change between accounts of one *new* provider | off |
| D7 | private project, allowed account used up | wait and say so; the machine is not switched for one task |
| D8 | curator: limit a day, own activation | 5 questions and a token limit; texts after their checks, scripts only after a look, roles on trial |
| D9 | Claude's extra usage: does "not known" stop automation | no, it is shown as "not known". New providers: overage on = no automation |
| D10 | install the providers' programs, sign in, small real turns | not done; what only a real account can show stays open |
| D11 | words and pictures of the UI | English working names |
| D12 | a worker's question as a hold instead of a card | a card; a policy may say `hold` |

## Where it is

One direction: `deck-agent`, `deck-accounts` and `deck-catalog` depend on none of our crates, `deck-constructs` as before; `deck-work` uses
`deck-constructs` and `deck-catalog`; `server/src/api` is the glue. No crate knows of `deck-work`. A method that is not built or not switched on
answers `unknown_method`, and Deck leaves that part out.

## Limits

* Policy and effects read the text of commands. An unusual way to publish or to read is not seen: a seat belt, not a wall. Nobody sees a hidden
  shell trick, an encoded path or a person who copies.
* An agent can read its own fence token. The fence stops the late, not the malicious.
* An older server does not know `policy.json`: put back, it does not enforce it.
