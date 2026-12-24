# ADR 0015: A bot's persona is applied where the bot sends

Status: accepted, 2026-12-24

## Context

The user wants to decide how their messenger bot sounds: character, manner,
words, humour. It must hold for every message of the bot, whoever wrote it
(MAIN, a worker, the plugin itself), and touch nothing else: no agent's
instructions, no decision, no chat in Deck. Written into a prompt it would
do all of that, stay in the session, and miss what no agent wrote.

## Decision

* The persona is a step of sending. `say()`, the one way out of the Slack
  plugins, restyles the finished text and sends it. The agent never sees the
  persona or the styled text.
* The model is asked through a new server call, `deck.ask`: one question and
  one answer, no tools, no session, on the machine's subscription with every
  API key and other provider taken out, the way constructs ask. It knows
  nothing of messengers. The persona's text sits in a frame that says it only
  describes the sound; without tools it could not do more anyway.
* The model gets prose only, in paragraphs. Code, tables, quotes, logs and
  data stay out, and so do headings and the points of a list: those are the
  facts of a message, and in other words they said other things ("whoever has
  the rights applies it" became "only they can"), which no check sees. It is
  decided by what a block is, never by the message's length. Links, mentions, paths
  and identifiers inside a sentence are marks it has to give back. Each block
  is then checked (marks, numbers in their order, names, no new link or
  mention, same form); one that fails stays as its author wrote it.
* A message waits 5 seconds. A long one is asked for in up to six parts at
  once, as one question of that length takes 7 to 8. A part without
  an answer, or with a wrong one, goes out plain, the others do not wait for
  it; the agent and CYBERWARE say why.
  A message is never held back for its style.
* `[deck.persona]` in a manifest names the bot. Plugins of one bot name the
  same group and share one persona. The switch and the text are the node's
  (`personas.json`); a plugin asks for them before each message, so a change
  holds for the next one without a restart.
* The persona is told the circumstances of each message as facts, and only
  facts: whose bot it is, who the message is for and whether that is the
  owner, whether it is a direct chat, in a thread, the bot's first message
  there, automatic, or asked for by the owner. What is not known is `null`.
  Whether the bot introduces itself, how it addresses people or signs is
  written nowhere but in the persona's text: Deck does not know that bots can
  introduce themselves. No conversation is passed on, and no id.
* The user's own word stands above the persona: `--verbatim`, a
  `[[verbatim]]` part, `--rules`. Agents are told of these only while the
  persona is on. Off, or without a text, nothing is asked and nothing told.
* Fixed phrases of a plugin are styled once and kept for each set of
  circumstances until the persona, the language, the phrase or the styling
  rules change.
* PREVIEW runs the plugin's own path up to the sending, also with a text that
  is not saved.

## Where the facts come from

| fact | source | not known (`null`) when |
|---|---|---|
| `ownerDisplayName` | `owner` in a plugin's `config.json`, else the only id in `allow`; the name as for the recipient | several people in `allow` and no `owner` |
| `recipientDisplayName` | the Slack id, then `names` in `config.json`, else Slack's `users.info`, kept a day | the bot lacks the `users:read` scope and the settings do not name the person |
| `isOwnerRecipient` | the two ids compared | one of them is not known |
| `isDirectMessage`, `isTopLevelMessage` | where the message goes | never |
| `isFirstBotMessageInThread` | a mark per thread, made by the one that writes first | the thread is older than the marks, or older than 90 days; not in a thread |
| `isAutomatedMessage`, `isDelegatedMessage` | a task from Slack and the bridge's own notices: known. Else what the agent says with `--why` | the agent does not say |

* The recipient is the person of a direct chat, the one who gave the task, or
  who the agent names with `--to`. A message to a whole channel has none. Whose
  a direct chat is, Slack tells only when someone writes there or the bot
  writes to a person; the bot remembers it.
* Several messages into one thread at the same moment: the mark is a file that
  only one of them can create, so exactly one is the first. If it cannot be
  sent it takes its mark back. Marks are made with the persona off too. They
  hold for the programs of one machine; the persona of a bot that writes from
  two machines can take itself for the first in the same thread on each.
* Asking Slack whether the bot wrote in a thread needs the history of every
  channel (`channels:history`, `groups:history`), which is far more than the
  answer is worth. `users:read` is optional: with it names of all colleagues
  are known, without it those in `names`.

## Consequences

* The checks see numbers, marks, names and form, not meaning. A changed
  nuance ("done" for "nearly done") is held back by the instructions only.
* A message with nothing to style (code alone, one word) is not given to the
  model, so it carries no introduction or signature either. Nor does the first
  message of a thread whose style failed: the next one is told, truthfully,
  that it is not the first.
* Numbers written as words are not checked.
* What a construct writes in Slack goes its own way and has no persona yet.
  The same holds for anything that posts with the bot's key past `say()`.
* A file's name sent in place of a text, reactions and file contents are
  never styled.
