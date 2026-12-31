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
