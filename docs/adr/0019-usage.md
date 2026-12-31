# 0019. What Claude spends: collected by the server, one record a call

Status: accepted (#129)

## Context

The user wants to see what a node spends, on what, and how much of it is overhead: reviews, monitoring, styling, coordination. Three sources tell a
part of it each:

* the transcripts of Claude Code have every call of a chat and of its subagents, exact in all classes of tokens, but not everything that was spent;
* `result.modelUsage` in the stream has the sum of a process, with what no line names (in a small real conversation 1,208 of 1,220 uncached input
  tokens), but no single call, and it goes on from the sum of the process before;
* bots, their questions and `deck.ask` keep no transcript. Their stream has the calls, but not those of subagents.

None of them says who asked for a call and what for.

## Decision

`deck-server` collects, in the crate `deck-usage`; Deck only asks (`deck.usage.*`).

**One record a call**, by the id of its message. Read again, from a copy, after a fork or from two places, it is merged field by field into the same
record, so nothing is counted twice and nothing is ever rewritten. A record stands on the UTC day its request was made.

**The rest.** Per process and model: the last total, less what it began with, less its calls that ended before that total. The server stores the
totals and the base, and takes the difference when asked: calls that are read later than the total only move from the rest into the list. Each growth
stands where it was told, so a past period does not change. The rest is in the total, and always shown as "not listed by call".

It is only in the total where the base is proven: a new conversation, and one resumed after a clean end. After a kill, a rewind, a fork or `/clear`
it is shown beside the total; a host that does not tell its base gives none. Conversations of before show their gap beside the total too.

**Whose it is** comes from what the server did, never from a text. For every message it hands over it writes down the message's id, who sent it, the
kind of session, the task and the stage; a call belongs to the last such message before it, a subagent's to that of its parent. The task is the id of
the message that began the chain. What nobody can tell is `unknown`: it is no overhead, and the share of the unknown is always given with the overhead.
`coverage.attribution` says how much of the total has a consumer, a task and a stage, by calls and by tokens, and why the other part lacks one: from before
notes were kept, no note of who ran it, no message before it, a message whose chain is not known (its sender's own task is unknown, or one of several is), a subagent whose kind says nothing, the server's own question (nobody's task), the rest.
Each call is under the first link that is missing, so nothing is counted there twice. A call before any message has the stage its kind of session usually has.
A conversation's first message may be passed on before the conversation has a name; it is bound to it when it is taken in, and a second one that was sent before
that has no predecessor: a second round of a review then counts as `execution`.

**What a bot's spend was for** (#219) comes from its engine, which did or saw it, never from what Claude says. Each call of a run names it (`by`:
bot and run), and so do the calls that follow the first message of a session the run opened, with their subagents. A later message to that session says the bot but
not the run: what follows it is `untied`. When the run is over the engine says once what it was there for and how it ended.
`usage/bots/<server>-<month>.jsonl` has two kinds of lines, with ids, times and numbers only; a server that does not know the folder does not look there:

* `run`: `why` is `time` (its schedule, or the time a task wanted to be woken at), `event`, `answer` (it is told what the user answered) or `service` (a trial, a
  postmortem); `again`: it repeats work that had failed or was cut, also by a limit once the model had been asked. `out`, the worst of its events: `failed`,
  `stopped`, `refused` (a limit, before any call), `waits`, `confirmed` (its program wrote it, or found it written), `said` (only Claude says so: a bot that is a whole Claude can have nothing better), `nothing`.
  A bot keeps the last 20 runs it told for two days in its own `told.json`, written before its state, and tells them again at the next start: a server that goes
  down in between loses neither cause nor end (of a postmortem it can: a bot that is gone has no such file). A run that is written down is not written again. The file moves with no bot and is in no copy.
* `looks`: checks that found nothing and asked no model, counted by bot, quarter of an hour and life of the server. A kill loses the open quarter at most.

`deck.usage.bot` sets the calls against these lines: its rows and `untied` together are the bot's cell in the report, in every field. A run without a line is
`running` where the engine has it, else `unknown`; a call that names no run is `untied`, as all are from before this was kept: no time or number is used to guess.
Trials and postmortems go on as `service` once they ask. A second server of the same node (another session of the same user) has an engine of its own, which this one
does not ask: what goes on there is `unknown` here until it is over and in the store, which both read.
A server holds the last 100,000 lines (some 35 MB) and none that is older than the files; when older ones went, `since` is the time from which on all are there.
A result is a confirmed write, by a hash of its event, so a retry is the same result; the first line about a run stays. A call counts when it was made, a run when it
began and a result when its run ended: a run over the border of a period can cost something in both and is one run in the first.

**Late proofs** (#223). What a session only said may be found in the target later, by the bot's own program (ADR 0016, "Confirming"). The line of the run stays
the first word and is never written again: its `out` is `said` and `want` names the result that is looked for, by the same hash. The last word about it comes in
`usage/proofs/<server>-<month>.jsonl`, `{bot, run, id, at, out}`, with `out` one of `there`, `missing`, `foreign`, `timeout`, `denied`, `source`, `unclear`; a folder of its own, so an older server
does not see it. The engine tells it again after a restart; the store takes it once, `there` stays, and of other words the newest holds.

`deck.usage.bot` has these beside its sums as `proofs`, a count by word, each result once, in the period its run ended in; `waiting` has no last word yet, `none` counts the runs that said
something while nothing looks for it. `proofs` is absent when no run of the period wanted one, and `rows` and `results` are the same with and without: totals of before do not
change, and a Deck of before shows what it did. Deck adds `there` to the confirmed ones. It gives the cost of a result only when nothing but `there` is in `proofs`,
else the reasons in words: a report that was not found is no proof that the work was useless. What every try cost, a look that found nothing included, stays in the bot's cell.

`deck.usage.bots` (#225) says the same of every bot at once, from the same function: what each run spent in a quarter of an hour is kept beside the sums of a day, so no record
is read for it again. Deck asks once for each report, only while the groups are the consumers. One thing is left out where a reply would be longer than a report: the bots that
spent least, and how many they are is said.

**Bots worth a look** (#225) are worked out of that by Deck (`src/telemetryWaste.ts`), without a model; nothing about a bot is changed by it. For each bot of each node it counts
the runs that ended, asked the model and were not the server's own `service`:

| Sign | So many | Of these runs | Besides |
|---|---|---|---|
| nothing new (`nothing`) | 10 | 50% | 6 in 24 hours |
| repeats (`again`) | 5 | 30% | |
| failures (`failed`) | 5 | 30% | |

*Why these.* Ten empty runs are no accident any more, and below half of the runs a bot mostly does what it is there for. Six in 24 hours is one every four hours: a bot that looks less
often costs little, and a check of its own would save little. A repeat or a failure says more than an empty run, so half as many are enough, but close to a third of the runs has to be
hit: one bad hour of a source is less. The numbers are chosen, not measured, and stand in one place (`WASTE`).

*How often* is taken over the time that is known: from the start of the period, of the notes or of the bot, whichever is the latest, to its end or now. Less than a day counts as one, so three busy hours are
not worked up to a day.

*Too little to tell* is no "no signs": fewer than 10 such runs, notes that begin within the period and cover less than a day, or more than 20% of the calls in no run whose end is known.
It is also said beside a sign. A bot that never asked the model has spent nothing and needs no more. A node that does not know the method is too old to tell.

*No sign*: `said`, since a bot that is a whole Claude can have nothing better; checks without a model; waiting; a high cache read; one run.

*The figure* is the estimate of the rows behind the signs, each once, however many signs it bears. It is what these runs would have cost by the price list: neither a charge nor what could be saved, as
a check in their place may have had to ask the model too. Unknown prices are marked, and a bot without any stands last.

On a store of 115,200 runs of 40 bots in 30 days (release build, one core) the first report took 0.9 - 1.2 s and the list after it 0.1 s; again 0.02 s and 0.1 s. What is kept for it was 20 MB of 280.

**Names** (#218) are looked up when asked, never stored here: a bot's from its engine or, once it is gone, from the constructs' ledger. One that nobody knows is `null`.

**Unknown is `null`, never 0**, and every sum says how many of its calls lack the figure. On a subscription nothing is `paid`; `est` is what the
tokens would cost by the price list of `price.rs` (its date is in there), and nothing for a model that is not in it.

**Only Deck's.** Conversations that ran outside Deck are not written down, only counted. One that Deck took up later counts from then on. What came
with a conversation from another node was spent there and is only counted here.

**The store** is `usage/` in the config folder, shared by all servers of a user. Lines are only added. Each server writes what it knows into files of its own; the
transcripts are read by whoever holds `reader.lock`. It holds ids, times and numbers: no text, no path, no email. Kept for 400 days or 256 MB.

**Not in the way.** One thread writes, one reads: a tenth of the time, 1 MiB at a step, not while a message is handed over, and nothing in the first
minute. Neither takes the lock of the registry or of the node's list. Nothing is pushed, and Deck asks for nothing when it starts.

## Not chosen

* Totals only: no stage, no task, no model of a subagent, and wrong after every kill.
* Transcripts only: most of the uncached input is missing, and all of the bots.
* A stage read from the prompt: wrong as soon as somebody words it differently, and texts would have to be looked at.
* SQLite: another dependency for what a few files of 1 MB a day do.
* Storing the rest: whichever of the call and the total comes later would make it wrong.

## Consequences

* After a kill, which is how Deck ends most processes, the rest is not in the total until somebody proves what `claude` starts from then.
* The price list has to be kept up to date by hand.
* Another provider needs an adapter that makes the same record.
