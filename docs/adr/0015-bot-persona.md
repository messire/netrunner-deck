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
* The model gets prose only. Code, tables, quotes, logs and data stay out,
  by what a block is, never by the message's length. Links, mentions, paths
  and identifiers inside a sentence are marks it has to give back. Each block
  is then checked (marks, numbers in their order, names, no new link or
  mention, same form); one that fails stays as its author wrote it.
* A message waits 5 seconds. A long one is asked for in up to six parts at
  once, as one question of that length takes 7 to 8. No answer, or a wrong
  one: the whole message goes out plain, and the agent and CYBERWARE say why.
  A message is never held back for its style.
* `[deck.persona]` in a manifest names the bot. Plugins of one bot name the
  same group and share one persona. The switch and the text are the node's
  (`personas.json`); a plugin asks for them before each message, so a change
  holds for the next one without a restart.
* The user's own word stands above the persona: `--verbatim`, a
  `[[verbatim]]` part, `--rules`. Agents are told of these only while the
  persona is on. Off, or without a text, nothing is asked and nothing told.
* Fixed phrases of a plugin are styled once and kept until the persona, the
  language, the phrase or the styling rules change.
* PREVIEW runs the plugin's own path up to the sending, also with a text that
  is not saved.

## Consequences

* The checks see numbers, marks, names and form, not meaning. A changed
  nuance ("done" for "nearly done") is held back by the instructions only.
* Numbers written as words are not checked.
* What a construct writes in Slack goes its own way and has no persona yet.
  The same holds for anything that posts with the bot's key past `say()`.
* A file's name sent in place of a text, reactions and file contents are
  never styled.
