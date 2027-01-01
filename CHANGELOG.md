# Changelog

Versions follow the rule in [README → Versioning](README.md#versioning): patch for fixes only, minor for new features (and, while 0.x, breaking changes), major from 1.0.0 for breaking changes.

## Unreleased
- Netrunner has its own look back: runs are marked by cut squares instead of rings and arrows, REPOSITORIES and ORCHESTRATORS stand in framed plates and ledges again, dialogs have one ruby for bar and contour, and the words, keys and signs in buttons are level (#256, #257, #259).
- From a worker's chat ↩ MAIN goes back to the MAIN that leads it in one press (#258).
- ARCHIVES with a filter on: DELETE of a worktree or repository that is shown in part deletes the runs shown and says so. It no longer removes the whole worktree folder.
- LOADOUT is a list with a line for each file under one heading. Tags are a filter that opens, and a file opens beside the list and can be closed (#260).
- UPLINK: each pull folds, or all at once (#261). ARCHIVES shows its levels again: group, repository, worktree, run (#262). TELEMETRY: the period is picked in a calendar (#263).
- The whole interface is redrawn in its five looks: Netrunner as a HUD, Classic as a compact IDE, Zen in ink. More fits into the same window (runs, usage, bots, LOADOUT, archives); the text of chat and terminal keeps its size. Every state has its own sign, so colour is never alone (#232–#244).
- The title bar keeps room for the window's buttons and a place to drag; sections without room go into a menu (#216). Errors and events come as up to three notices that merge, wait while you read them and never cover the composer (#238).
- IDENTITIES stands and is numbered in the order of AUTO-SWITCH → ORDER of the node shown, from the start and at once after a change; the active identity keeps its place (#254).
- Limit bars stand still while their figure does, so an idle window draws less; a new figure is answered once. From 90 % the glow is clear (#246).
- LOADOUT shows one repository or Personal as equipment, with its files beside. Previews hide secrets in settings and hooks (#240).
- MOVE deletes nothing from the source that is not on the target. Before packing it refuses, by name, what cannot travel: a detached worktree with work in it, stashes, nested repositories, hidden or half-staged edits, Git LFS files. What changed after packing stops the deletion, and what arrived opens either way. Needs the updated deck-server on the source; with an older one the source stays (#172).
- MOVE of the loadout no longer deletes items that were skipped or could not be copied whole (#171). A repeated COPY no longer cuts a conversation that went on at the target (#182).
- LOADOUT: SYNC reports a file that it cannot read instead of offering deletions, writes only over what was compared, and a failed read or comparison shows in its place instead of the fault screen (#173, #180, #188).
- SYNC and identity switches keep the rights of the files they write; `~/.claude.json` is readable by you alone (#174). A login whose owner is not known yet no longer replaces the active identity's (#183).
- AUTO-SWITCH settings that cannot be read are reported, never replaced by the defaults. Update Deck before the deck-server: an older Deck takes the report for an old server and switches by its own settings (#195).
- ICE no longer locks a chat for `rm -rf build && ls /`, and refuses more spellings of deleting a root or home folder. A chat no longer starts without ICE's hook; it says why and tries again (#176, #187).
- Bots: a limit rests the whole bot, and a call that Claude refused no longer uses up the day's budget. What a bot wrote down survives a power cut, also when it moves to another node (#175, #185).
- Workers: a result survives a disk that is full for a moment, and `work clean` finds the worktrees of two repositories with the same key (#186, #196).
- Settings, archives, Quickhacks and the pull log survive a file that cannot be read, a broken one (a copy is kept) and a power cut (#177).
- Long pulls, deletes of large worktrees and slow uploads are waited for (#178). Deck keeps no SSH connection to machines you disconnected from (#189). The window no longer freezes on connect, disconnect, remove or opening a link (#197), and a server that is off no longer fills the log (#198).
- Identities, behind/ahead counts, the terminal and late answers belong to the node and chat they came from, also when you switch meanwhile (#179, #190, #191, #192).
- Two checkouts of a Linux node whose paths differ only in case (`App` and `app`) keep their own behind/ahead counts, and an open one no longer hides the other when you add a repo (#206). An identity switch is no longer undone on screen by a read that began before it (#207).
- An edited message no longer goes into another session that began in its tab while it waited for the turn to end (#205). A node that refuses the event stream for a moment shows offline until the next try, and its live output stays on (#208).
- Markdown in chat, LOADOUT and personas can no longer cover the window, restyle it or send a form (#181).
- QUICKHACKS: each step starts with its whole list, and a cancelled wizard stays closed (#193). KEY VAULT does not overwrite a file that changed since it was read, or since the preview of COPY TO; the machine itself checks that as it writes, also between two Decks. Needs the updated deck-server: with an older one KEY VAULT shows the file and says that it cannot save (#194, #204). A GitHub sign-in survives a lost connection (#201).
- Reading usage writes far less to disk (#184), and the installed Deck no longer carries the browser demo (#199).
- Nodes with many chats over a slow link: Deck no longer reads every chat again at each start. It follows a node as a whole and only the chat on screen in detail, and after a break it gets only what changed. Needs the updated deck-server; an older one works too, is marked OLD VERSION, and Deck says what it cannot tell (#147–#152).
- Deck shows a node at once as you last saw it, marked LAST SEEN or SYNCING until the node has confirmed it. A question can be answered only after that. Needs the updated deck-server.
- What happened while Deck was closed or offline is told when it is back, in one notification: finished turns and questions that wait. Needs the updated deck-server.
- Another machine is reached over two SSH connections: what you send and answer no longer waits behind history, attachments and archives. Where the second one cannot sign in or breaks, everything goes through the first, and the node is marked ONE LINE with the reason.
- A message, an answer or a change of model that the connection broke off is not sent twice. Deck asks the node what became of it; when nobody can tell, a message is marked NOT CONFIRMED, and you send it again or drop it. Needs the updated deck-server.
- A message that was lost with its Claude or its node no longer stays at TRANSMITTING… for good: when Claude is at rest and nothing is heard of it, Deck asks the node what became of it, and marks it NOT CONFIRMED, with RESEND and DROP, when that does not know either. A message counts as arrived by its own id, no longer because another one has the same words in it (#152).
- After a break of the link the chat on screen always gets the last answer. Now and then one that was written at the wrong moment showed only once the chat was opened again (#152).
- A chat whose history is not loaded yet, or cannot be while the link is down, says so instead of NO MESSAGES · new run (#152).
- Messages sent while Claude works are no longer lost when its run is restarted, for an identity switch or an update: the next Claude gets them. Needs the updated deck-server.
- A stop or restart of the deck-server, on Windows every update, no longer loses messages that wait, open questions and running turns. Each run leaves them to the next one: waiting messages are delivered once and in order, Claude goes on with a turn that was cut and asks an open question again, and MAIN gets each worker's result once. The model and the permission mode stay. A turn you had interrupted does not go on, nor does any turn after more than 10 minutes without a server; the chat says so. Stopping can take some seconds longer. The update to this version is still done by the old deck-server and loses them once more when it stops for it, so Deck does not begin that one by itself (next line) (#152).
- The first update from an older deck-server no longer loses messages that wait, open questions and running turns without a word. Deck asks the server first; one that would lose them (on Windows, up to 0.26.0-preview.17) or does not answer stays as it is, and UPDATES says UPDATE POSTPONED, what is open and how to update it by hand. `deck-server update` and the Windows installer ask the same, also when the setup first removes the version before. On Windows update Deck first: an older one does not ask (#160).
- An update of the deck-server no longer cuts off what a run still owes: a worker's result that waits for its subagents reaches MAIN, and a run stopped by a passing failure or by the limit still goes on by itself. Needs the updated deck-server.
- A slow disk on a node no longer holds up all of its chats: what the deck-server writes at the end of a worker's turn is written while the others go on. MAIN is told of a result after it was written; should the write fail, that is in the log and MAIN is told all the same. Needs the updated deck-server (#149).
- An older Deck or a plugin that reads a chat too slowly no longer fills the memory of the deck-server: above 1 MB its stream ends, and it goes on from where it was. Needs the updated deck-server (#149).
- ABORT right after a message stops that message, and not what is sent after it. It could come too early and do nothing, and the message ran. Needs the updated deck-server (#152).
- A run keeps its model and permission mode also when its node goes back to an older deck-server, or its server was killed. Except BYPASS: then it asks again. ADR 0017 says what else a way back costs. Needs the updated deck-server (#152).
- A chat whose Claude ended before its first answer starts again; until now it could stay stuck, as Claude refused to create a session that was there. Needs the updated deck-server.
- Chats open with their newest messages and read older ones as you scroll. A long text loads with a click, a picture when it comes into view. Needs the updated deck-server. Deck keeps its copy of the history in a new form, so each chat is read from its node once more.
- CONSTRUCTS: after the update a deck-server looks through the bots you have, once and by itself. It copies them first, gives each one a life (standing duty, until a result, for a time) as far as its text and its sources prove it, joins exact copies and ends what is proven done. In doubt a bot stays as it is, a paused one stays paused, and none gets more rights. The report in CONSTRUCTS says what became of each and why, and undoes it bot by bot. Needs the updated deck-server.
- Going back to an older deck-server: the bots are made ready for it on PREVIEW too, where older code comes as a newer version. UPDATES and `deck-server update` name the bots that stand still there, bots that cannot be opened no longer stop the way back, and Deck waits long enough for it. Needs the updated deck-server (#122).
- Bots that live until something is done end by themselves again when Claude is the one who looks: that it worded the state of the thing anew in each round kept them alive for ever (#115). Needs the updated deck-server.
- CONSTRUCTS: the card of a bot no longer says that it goes on after your answer when the task that asked was cancelled (#118). Needs the updated deck-server.
- `deck-server update` no longer stops half way when the session that ran it is closed: the running server does the update itself, the command only watches. docs/constructs.md says how to update nodes one after the other, check them and go back (#122).
- + NEW and a free request in a MAIN chat now lead to the same bot, or to none: one text decides whether one look is enough, what starts the bot, where it runs and when it ends. A wish said twice makes no second bot, also when the first runs on another node (one that is offline is named as not checked), and one that a bot already serves extends that one. A new bot without a life is refused with the choices; bots you have go on as they are. Needs the updated deck-server (#119).
- Workers: no fixed number at once any more (it was 8). Above eight a new one starts only while the node is not overloaded; a number you set with `deck-server work limits` still counts (`--workers 0` takes it away). If you ever set any limit, `--cycles` or `--depth` too, the version before wrote down the 8 as well, and it still counts: `deck-server work limits` shows it, `deck-server work limits --workers 0` takes it away. Builds and whole test sets take turns with `deck-server work heavy -- CMD`, and `deck-server work wait --any` returns with the first result. A bot's task shows the end of each of its workers as its last step. Needs the updated deck-server (#118).
- Bots: what ICE would ask you about during a bot's round, or in a session the bot opened, is no longer refused and forgotten. That one call is held and waits for your answer, however long; the rest of the work goes on. After your answer the bot goes on once, also over a restart, and a call you allowed runs at most once. Needs the updated deck-server (#117).
- Bots: in a round of a new bot, a command that ICE forbids locks the round until it ends, a `claude` that skips permissions cannot be started, and what the round started ends with it. Bots you have work on as they did, also after the update has given them a life: a forbidden command fails alone and the round goes on. What such a bot would write in the server's own files about bots, or answer in your name, is refused to it too. A version written later follows the new rules (#117).
- A session that a bot opened is your chat once you write in it: ICE and the session ask you there, also when the bot is gone. A yes you gave the bot does not count there (#117).
- `deck-server work start` no longer fails now and then with "the session has no id yet", which left an empty session behind.
- CONSTRUCTS: a node copies its bots and their ledger once a day and keeps 14 copies; `deck-server construct backup list|now|verify|restore` looks at them and brings back what is missing or broken, also while no server runs. `construct context` gives a next session all that is known of a bot or a task, `construct postmortem` looks back on what went wrong. The ledger shrinks above 256 MB and keeps results, decisions and open work. Needs the updated deck-server (#116).
- CONSTRUCTS › YOUR CALL: what the bots of every node ask you, in one list, the most urgent first. Opened, it shows the exact call and its folder, what it is for, what the agent advises (marked as its own words) and what your yes covers: ALLOW ONCE, DECLINE with words, ANSWER or LATER. More rights and unknown writes stand there too. A new one raises an alert (#121). Needs the updated deck-server.
- CONSTRUCTS: a card says when the bot's life ends, what it does next and how its queue stands; the details have its tasks (pause, cancel, priority), what it noted and a postmortem. Ended bots are in the archive with reason and result, and can be brought back. After an update a report says what changed for each bot, with a way back (#121). Needs the updated deck-server.
- CONSTRUCTS: a menu, an open dialog or a double click acts only on the bot, version and question you saw; what changed meanwhile is said instead (#106).
- CONSTRUCTS: a node that hangs no longer keeps the others from hearing of each other, and an older telling cannot overtake a newer one (#110).
- Bookmarks show a run's state as the ACTIVITY MATRIX does: FAILED has its cross, a run that waits for you its exclamation mark, UNKNOWN a dashed frame. The tooltip and what a screen reader says name the same state (#103).
- Tabs: the tab of the run on screen stays in view when the window gets narrower, when BACK or an offered run appears and when the theme changes; where you scrolled the strip yourself, it stays. Scroll it with the wheel. + is always in reach, and the strip works from the keyboard: arrows, Home and End move, Enter opens (#105).
- Enter held down no longer confirms the dialog that it has just opened (#105).
- CONSTRUCTS: records that a node could not load are listed with their reason; the node no longer looks empty (#101).
- CONSTRUCTS: removing a node while a command runs, or linking it again, no longer lets an old answer into the new list (#100).
- `slack-tasks`: a note to the thread ("no MAIN is open", "an agent waits for you", "done without an answer") counts as said only when Slack has taken it. One that Slack refuses for now is tried again, up to four times in a little over an hour; one that may have arrived is not repeated, and CYBERWARE › LOG has the reason (#99).
- `slack-tasks` no longer reads every finished task every five seconds (#102). Bookmarks and run names are looked up without going through every run again for each of them (#104).
- AUTO-SWITCH keeps to the order you set: when an identity higher in it has room again, the node goes back to it, not only when the current one is used up. It asks at the moment of the reset and switches only when fresh figures show room in both the 5h and the 7d quota; runs under way finish first, and constructs move along. An identity you switch to by hand is kept for 2 minutes, then the order counts again: to stay on it, move it up or switch AUTO-SWITCH off. On a node where you never set an order nothing goes back: there AUTO-SWITCH still acts only at the limit. An older Deck says of such a return that the identity it left "reached its quota". Needs the updated deck-server.
- A limit reported by a run that still works under the previous identity no longer makes AUTO-SWITCH leave the new one, and a construct refused at the limit goes on under the next identity instead of waiting for the reset of the old one. A run refused at its very first message counts too. Needs the updated deck-server.
- The limit of a single model, or too many requests at once, takes an identity out of AUTO-SWITCH for minutes, not for hours. When no other is left, one whose figures show room is tried again. Runs the limit had cut go on after any switch by AUTO-SWITCH. Several deck-servers of one user on a node switch together. Needs the updated deck-server.
- Bookmarks: ☆ beside the tabs, or BOOKMARK in a run's menu, keeps a run at the top of the sidebar, a MAIN's worker too. Each shows its state and who started it. They are kept over a restart of Deck and find a run again that was closed and restored.
- Deck no longer changes the run on screen by itself. Coming back to its window after a notification opened the run that notification was about; now that run is offered beside the tabs, and opens with a click. When the run on screen is closed, Deck goes to the one you looked at before, not to the one the server has in focus.
- ← BACK beside the tabs goes to the run shown before this one, and on to the ones before that.
- A chat opens at its last message. It could open in the middle when the chat shown before it was scrolled up, or when something in it loaded late. ↓ LATEST over a chat that is scrolled up goes to the end.
- MAIN chats: the message that says work was handed on has ↩ REPLY, OPEN RUN and CLOSE RUN at once, not only the run's first report. When it went to several runs, each has its own row with its name. Needs the updated deck-server; work handed on before the update gets them with its report, as before.
- A construct that is a whole Claude Code has the claude.ai Artifact tools, as chats have. Needs the updated deck-server.
- `deck-server work result` gives a session's last reply after a deck-server update too; it said "no finished turn yet" until the next one. Needs the updated deck-server.
- CONSTRUCTS: a bot that waits for your ALLOW keeps waiting when it is changed meanwhile. A new version counted as allowed if it wanted no more than the one you had not allowed yet. Needs the updated deck-server.
- `slack-send` can be kept to some channels: there agents write as your bot and nothing goes out from your account, everywhere else all stays as it was (`channels` in its `config.json`; for any plugin `only` in `[[deck.replaces]]`). Needs an updated deck-server.
- PERSONA of the Slack bot: in a long message only the parts whose style is late go out plain, not all of it, and a paragraph that begins with a mention or a link gets its style too. Points of a list and headings stay as written: in other words they lost their exact meaning. CYBERWARE says when a persona is saved but switched off. Bold and links that agents write the Slack way (`*bold*`) arrive as such, not in italics.
- CONSTRUCTS also shows runs that wake themselves (`/loop`): bots that live in a chat. The card has the period, the last run, how long it still repeats (Claude Code ends it after 7 days) and OPEN; one that waits for your answer or failed raises the alarm. Needs the updated deck-server.
- A run can start such a bot again, with `deck-server work start --loop`; without `--loop` it is told to make a construct first.
- A construct can be a whole Claude Code (`work.agent.workspace`): it works with your skills, tools and claude.ai connectors such as Slack, on its schedule and without a chat, and does not end after 7 days. It may do what a run in BYPASS may, so it starts only after your ALLOW on its card. Needs the updated deck-server.
- With many long sessions Deck no longer hangs and fills the memory after its start or a deck-server restart. The open chat read and drew itself again at every event of every session, and each session replays all of its events to a new window; now it does so only when another chat is shown, and events that come together are drawn once. KEY VAULT and the other pages no longer wait behind that.
- CYBERWARE: a plugin's switch works at once. Switched on, its startup command starts; switched off or removed, it ends with everything it started, without a restart of the deck-server. One that fails is started again after a pause, and the list shows whether it runs or failed. Needs the updated deck-server.
- Plugins can take the place of an agent's tools while they are on (`[[deck.replaces]]`, `docs/plugins.md`).
- Two Slack plugins in `plugins/`, each with its own switch: `slack-send` (agents write as your bot instead of from your account) and `slack-tasks` (what you write to the bot goes to MAIN, the answer comes back in the thread).
- CYBERWARE › PERSONA: how your Slack bot sounds. Write its character in Markdown, try it with PREVIEW without sending anything, and switch it on: every message the two Slack plugins send as the bot goes out in that voice. It is told the circumstances of each message (whose bot it is, who it writes to, whether it is its first message in the thread), and its text decides what to make of them. Runs, their instructions and the chats in Deck do not change; code, numbers, links, names and quotes stay as they are; a message that gets no style within 5 seconds goes out plain. Constructs do not have it yet. Needs the updated deck-server and Node 22 on the node.
- ORCHESTRATORS: a MAIN stays in the list when RUNS shows ACTIVE only. Before, a MAIN that had finished its turn vanished from it and could be opened only from its tab.
- A run that was open before a deck-server update, or before MAKE MAIN, now gets the current rules when it is continued. Claude Code kept the rules of its first message, so an older MAIN did not know of constructs and made a chat that wakes itself instead of a bot. Needs the updated deck-server.
- A run can no longer hand a worker a `/loop` where a construct is meant: it is told to make a construct, which shows in CONSTRUCTS and goes on without the chat.
- MAIN chats: a task is two messages, that it was handed on and its result. A worker that waits for its subagents or for runs it started no longer reports each time one of them finishes; the result comes once, when all of it is done. Chats from before the update show only the latest report per task, too. Needs the updated deck-server.
- What you ask a worker in its own chat stays there: MAIN hears nothing of it. A REPLY from the MAIN chat, or a new message of MAIN to that worker, brings its result to MAIN as before.
- MAIN chats no longer show the steps in which MAIN deals with its workers, unless one failed.
- A run that is asked to split or delegate work starts one run per independent part, up to the node's limit at once, instead of a few or of subagents hidden inside it.
- deck-server on Linux: a node with very many agents no longer ends its server. It used to break at about 8000, now their connections cost next to nothing; when the system has no room for more, the new pane or request is refused with the reason, and what runs goes on. Needs the updated deck-server (#152).
- deck-server on Linux: above some 500 panes the end of a run was not noticed; now it always is. Needs the updated deck-server (#152).
- deck-server writes its warnings and errors to its log; until now the log stayed empty. Needs the updated deck-server (#152).
- A tab opened while a node's disk was full is saved once there is space again. Needs the updated deck-server (#152).
- After a break of the link, ALLOW, ABORT and messages no longer wait for a connection that stays silent while the other one works (#152).
- Workers: the limits you set for depth, number and rounds also hold for starts and messages right after each other, and after a worker between two others was closed; a message that did not arrive is no round. Needs the updated deck-server (#47).
- COMMS: ↩ REPLY on your own and Claude's messages answers them in the same session with the whole message quoted. In a MAIN it reads REPLY TO MAIN, beside the replies to its runs. Quote, words and attachments stay when sending fails, and an edit or answer stays with its tab (#145).
- TELEMETRY: a new tab shows what the model calls of your nodes cost: tokens, USD, calls and time by day, grouped by node, identity, provider, model, consumer or source, down to the single call. Missing data is named, never hidden. Needs the updated deck-server (#153).
- TELEMETRY says how much of the spend has a known consumer, task and stage, and why the rest lacks one. A message sent before its chat had a name, a note that came during a reading, and reviewers that came with a plugin are no longer lost; a task that nobody can tell stays UNKNOWN. The last call of a finished conversation shows at once, and the period dialog keeps the keyboard's focus. Needs the updated deck-server (#163, #129, #212).
- TELEMETRY → SYSTEM HEALTH shows where it is slow: this computer, the connection, a queue, the node's server, or Deck's own window, with CPU, memory, swap, disk, the parts of a call and the processes that lead. Each node measures itself, also while no Deck is there, and keeps 7 days; so it explains what was, also after a break of the link. It names a side of the network only when that side's own counters show it, and shows what is not known as not known. It asks no model. Needs the updated deck-server; an older one is marked, and Deck's own side shows all the same (#166–#170).
- deck-server records what Claude spends on a node, by account, model, session, task and stage: `deck-server usage`. Only ids, times and numbers are kept, for 400 days or 256 MB (#129).
- Tab stays inside open dialogs, the palette and DECK CONFIG, and the focus returns to where it was. A report's failed CLOSE or RESTORE message goes away once the run did change. LOADOUT counts use the singular.
- Zen: SEND shows hover and press, the kind of the selected run and the 100 % quota figure are readable, and RUNS tabs no longer cut their names.
- The Slack plugins go on after a slow or busy Slack, lose no task to a write that was cut off, and one refused task no longer blocks the rest (#107–#109).
- FAILED and UNKNOWN are visible in the rows of a MAIN and of single runs. Sessions of a split tab keep their own names everywhere. A double click on + opens one session.
- Bookmarks of closed runs stay for 30 days and can be removed; those on a node that cannot be reached say so (#113).
- CONSTRUCTS: the difference between two versions of a bot, and a link from the chat to a bot's card (#71, #73). Needs the updated deck-server.
- CONSTRUCTS: a new version of a bot that is written but not tried yet is no longer overwritten by the update of older bots (#120). On Windows, `deck-server construct` and `work` wait for a busy server instead of saying it cannot be reached. Room around a task's priority and below a notice; a long name no longer runs under Zen's seal (#121).
- For developers: `scripts/check.mjs` chooses and runs the checks a change needs (docs/testing.md, #146); `scripts/neutral.mjs` looks for private data before it is published (#130); `tools/bots-acceptance` is the acceptance of the bots as a repeatable run (#122).
- Behind switches, all off by default (ADR 0018): tasks that outlive their session. A task waits for an account or a place, goes on by itself, changes hands between providers with a brief from the node's ledger, follows a plan with checked steps and is reviewed against the exact files; what it does outside, such as a pull request, happens once. Codex (ChatGPT plan) and Gemini (Antigravity CLI) can be added as providers, not yet tried with real accounts. A policy (`policy.json`) limits which accounts, models and nodes get a project's text. Roles have versions, runs get only the skills they need, and what a finished task taught can be kept and taken back. Tasks, providers, roles and what was learned have their screens, shown only for a node that has them (#131-#142, #144).
- ICE reads commands inside `$(...)`, backticks and `bash -c`, and asks before an MCP tool writes to Deck's own files. It no longer waits longer than 10 seconds for a deck-server that does not answer, then your rules on that node decide. Under a policy, in a task and in a bot's run, only reading goes on until deck-server answers. Needs the updated deck-server.
- For developers: `tools/orch-check` is the whole scenario of orchestration as one command; it says what is shown, what waits for a run with a server and what only real accounts can show (#143). `tools/usage-scenarios` measures what six fixed pieces of work cost (#129).
- Without a policy, a chat still on an older version does not block LOGIN and AUTO-SWITCH, unless it works on a task.
- Archive descriptions and roles are kept without secrets, and so are the steps of a plan and held calls of a task.

## [0.25.0] — 2026-12-23
- MAIN chats are short. A worker's report shows its outcome in a few sentences, and ▸ DETAILS opens the rest; long messages of the MAIN itself are folded the same way, and one that only tells that work was handed on is one sentence. Old messages in the chat too.
- MAIN chats: the MAIN's retelling of a report no longer stands under it as a second message. It is in the report's DETAILS; only a question to you, or a note with something new, is shown. Runs that a MAIN starts are asked for a short outcome first (needs the updated deck-server).
- CONSTRUCTS (bots; BOTS in Standard, SHIKIGAMI in Zen): small automatic workers that a deck-server runs by itself, without an open chat or Deck (#67–#73, #76). A construct looks at a source on a schedule or all the time, lets Claude think only when there is something new, and writes only where you allowed it. Say what you want in a MAIN chat or with + NEW: a worker builds it, tries it without writing anything, and starts it. The panel on the right shows the constructs of every linked node by state, with PAUSE, RESUME, RETRY, the period, the history, versions, a move to another node and delete. One that wants more rights than you gave waits for ALLOW on its card. Needs the updated deck-server. How they are made and what holds their programs: `docs/constructs.md`.
- Constructs do not repeat themselves: an event is handled once, also after a restart, a lost answer or a move. When it is unknown whether something was written, the construct looks; if it cannot tell, it asks you and never writes again blindly.
- The programs of a construct are locked in by the system, on Linux (5.13 or newer) by the kernel, on Windows in an AppContainer: own files only, no home folder, no other processes, limits on time, memory and Claude calls. macOS cannot do this yet: a node there runs only constructs that consist of Claude alone.
- `deck-server construct` lets a run make and manage constructs, on another node too while Deck is open.
- One right side for QUICKHACKS and CONSTRUCTS (#74): a narrow strip of tabs with counts and alarms opens and closes the panels, and a pin keeps one open. DAEMONS is a panel of its run.
- New words for constructs, background tasks and Zen's talismans in every lexicon (#75).

## [0.24.0] — 2026-12-23
- MAIN runs (orchestrators): MAKE MAIN in a run's menu makes it an orchestrator of its node, UNSET MAIN takes that back; a node can have several. A MAIN hands the work to worker runs. A worker's report shows in its chat as it is; the MAIN adds a message only when there is more to say than the report does. RUNS › ORCHESTRATORS shows them with their workers (below). Needs the updated deck-server; older servers look as before.
- A MAIN hands every task and question that needs a look at something to a worker, small ones too; it only answers itself what the conversation already says, or when you ask it to do something itself. A MAIN that runs already takes this up when its node is updated.
- A run that started workers is told by its deck-server, in one line, when a worker finishes a turn, waits for you, fails or is closed; it no longer has to block in `work wait`. The signals are kept on disk: none is lost or repeated when the run is busy, or when the server restarts. `deck-server work result ID --turn N` prints the reply of any turn.
- `deck-server work start --worktree`: the worker gets its own git branch and worktree, so parallel workers do not touch each other's files. Nothing is merged on its own; `work clean` removes a finished worktree and refuses while it holds uncommitted changes or commits found nowhere else. `--key` now means the caller's own run of that key.
- Limits on automatic work, per node (`deck-server work limits`): 10 messages in a row from a run to one worker without you, workers at most 3 deep, 8 workers working at once. At a limit the run stops and tells you; your next message lets it go on.
- A message one run writes into another run's worker is marked with its sender.
- What a worker run asks you (a permission, a question) is also shown in the chat of the run at the top of its chain, marked INPUT REQUIRED · its name; answer it there, the answer goes to the worker. A worker that finishes no longer raises an alert or makes Deck jump to it: its starter is told. The lines deck-server writes into a chat itself (worker signals, a message from another run) show as notes, not as your messages.
- Windows: a deck-server started without `HOME` (by Windows itself) now finds the chat history. Before, such a server sent none: your message stayed RECEIVED under the reply and the reply kept flickering. Deck also reads the history itself when a server on this PC sends none, so chats on a not yet updated local deck-server are right too.
- RUNS has two tabs, ORCHESTRATORS and REPOSITORIES (#50). REPOSITORIES is the usual tree of repositories, worktrees, runs and terminals, every run at its own place. ORCHESTRATORS shows per node a MAIN header (how many MAIN runs, how many workers wait for you or failed), one compact row per MAIN with "working / all" of the runs under it at every level and a !N alarm, then + NEW MAIN, then STANDALONE RUNS (runs nobody started) and + NEW RUN (#51). The arrow of a MAIN opens its ACTIVITY MATRIX: one cell per worker (filled working, hollow standby, marked input required, crossed failed), a legend with counts that is also a filter, a search by name or path for large groups, and the runs that wait for you or failed (first five, + N MORE); a click on a cell or a row opens that run (#52). The tab you picked is kept; tabs appear only when a linked deck-server knows orchestrators. Workers whose starter is gone are grouped under NO OWNER. The MAIN group above the tree and the workers nested in the tree are gone.
- ORCHESTRATORS: STANDALONE RUNS folds and unfolds with a click on its header, like MAIN. The header shows how many runs there are and, while folded, how many wait for you or failed. + NEW RUN stays in view; the fold is kept per node after a restart.
- MAIN chats: every report of a worker run stands in the chat with the name of its task, `CLAUDE · task`, and the time at the right (#63). MAIN names each task itself in one to three words; your own name for the tab wins and shows in the old messages too. Needs the updated deck-server; reports from before the update get their name and buttons too, where the server can tell for certain whose they are.
- MAIN chats: REPLY under a report answers that worker run without leaving MAIN (#58). REPLY TO · task and the quoted message stand above the input; × lets go of them and keeps your text. The answer goes only to the run the report came from, once, and shows in the MAIN chat as your message, YOU ↩ task, at the time you sent it; if it could not be delivered, the text and the reply stay with the reason. Needs the updated deck-server.
- MAIN chats: OPEN RUN goes to that run's tab, CLOSE RUN closes only that run, with a question first while it works; its worktree stays (#59). A closed run keeps ✓ CLOSED and RESTORE RUN in the chat, which brings it back with its conversation, name and place. A run that has open workers of its own is not closed. Needs the updated deck-server.
- QUICKHACKS: every slot has an icon; CHANGE ICON in its menu picks one of twenty, drawn in the theme's own style (#60). Existing slots start with the report icon.
- QUICKHACKS: three views next to + SLOT: icons, icons and names (default), names (#61). The choice is kept. The slots are one line each; a slot whose skill is missing on its node is marked with !.
- QUICKHACKS: pointing at a slot or reaching it with Tab shows what it does, where it is from and its parameters (#62). The slot's menu also has MOVE UP, MOVE DOWN and COPY PATH; its rows can be picked with the arrow keys and Enter.
- Chat: messages in a long chat are no longer squeezed so that their last lines are cut off.
- deck-server tells Deck when a run's last turn ended on an error (FAILED in ORCHESTRATORS); the mark goes when the run starts a new turn. Needs the updated deck-server.
- Zen: new backgrounds "The ronin's way" in Light and Dark: bamboo on the left, the ronin before the mountains in the middle (sun by day, moon by night), a pagoda among pines on the right (its windows lit at night). They sit in the window like Netrunner's pictures; the old landscape and its mist are gone.
- Zen, "Path of the Ronin" (#54): the titles of RUNS, IDENTITIES and ACTIVITY MATRIX lie on a horizontal stroke of ink about two thirds of the panel wide (milky letters on black ink in Light, dark letters on a pale stroke in Dark), in a calligraphic face with Cyrillic, each with its own small seal; the line between the columns is thinner.
- Zen (#55): the selected run is a wide vermilion stroke with a dry right end, in REPOSITORIES and ORCHESTRATORS; the current tab, view and matrix filter get a short vermilion underline; the chat field is a sheet of paper with a thin brush line round it; SEND is a short vermilion stroke with ENTER as a paper seal.
- Zen (#56): each identity in IDENTITIES has an ensō left of its bars, its arc the 5H figure in the bars' colours, the percent in the middle, "—" when there is no figure; it hides in a narrow panel. Other themes are unchanged.
- Zen: the chat bubbles in a terminal no longer cover their text with a solid colour.

## [0.23.0] — 2026-12-18
- New theme Classic (DECK CONFIG › OPTICS / PREFERENCES › APPEARANCE): a calm IDE look in Light (white work area, light grey panels, blue accent) and Dark (dark work area, graphite panels, muted blue). Light and Dark switch on their own, System follows the OS, the choice is kept after a restart. Thin borders, small radii, outline icons for the views, chevrons for folding, no textures, glow or animation. Session states have their own shape (● working, ▲ input required, ◆ active, ○ idle, □ shell) in the tree, the map and its legend. With Classic, Deck speaks Standard words unless you picked a terminology yourself; a picked one is never reset by a theme or mode switch. Existing settings do not change.
- Chat: scrolling up no longer leaves blank gaps where Claude's replies were; the earlier messages show at once. A long new reply is no longer cut off after it slides in.

## [0.22.0] — 2026-12-18
- DECK CONFIG › OPTICS: theme, colour mode and lexicon are three separate settings. New theme Zen (Dark and Light) with its own Zen lexicon; Netrunner Dark with the Netrunner lexicon looks as before. A Standard lexicon uses plain words.
- ARCHIVES: the scan waits long enough on a busy node, and a timeout names the server, not herdr.
- Sidebar: RUNS, IDENTITIES and ACTIVITY MATRIX are separate panels, each with its header, contents and actions on one backing. Netrunner: a red title plate with a slanted edge and a thin red line to the arrow, an open frame with red corner strokes and a cut corner, a dark wine backing; the active identity has a turquoise frame; the side lines of OPEN REPOSITORY and ADD IDENTITY are quieter. Zen: one sheet of paper per section, closed by a brush line. A folded section keeps only its header and its short summary. The ACTIVITY MATRIX legend wraps instead of being cut off.
- Chat: an [ENTER] SEND button at the right of the input. It sends exactly like Enter (attachments too, and while the run is busy the message is queued as before), is dimmed while there is nothing to send, and puts the cursor back into the input. The "Enter send" hint under the input is gone.
- IDENTITIES: an identity whose stored sign-in no longer works shows SIGN-IN LOST · SIGN IN AGAIN on its card. It opens the sign-in for that identity; the new sign-in replaces the old one, and its name and place stay. Before, this took + ADD IDENTITY.
- IDENTITIES: switching to an identity sticks. A chat still running under the previous identity could renew that sign-in and write it over the chosen one; deck-server then stored it under the wrong name, both cards showed the same figures, and the machine fell back to the other identity. Such a sign-in now goes back to its own identity and the chosen one stays. An identity whose stored sign-in got mixed up this way asks for a new sign-in instead of switching. After a switch by hand, AUTO-SWITCH waits 2 minutes before it may switch again.
- Zen: the four views carry their own vermilion seals instead of ▞; fold arrows, the worktree lines and the + NEW RUN / NEW WORKTREE / OPEN REPOSITORY / ADD ACCOUNT buttons are brush strokes and open outlines.
- Zen: labels on coloured marks and buttons are readable in both modes (ACTIVE on an account card, NEW WORKTREE, buttons and tags on hover and when pressed, inactive accounts, placeholders).
- Zen: SESSION MAP states have their own shapes (working, input required, active, idle, shell), the same in the map and its legend; the current session is marked with a stroke under its cell.
- Zen: tabs no longer overlap and are parted by a short stroke; message and step backgrounds are an even soft wash under the text, dry brush only at the edges.
- Zen: the 5H / 7D bars are separate flat-brush prints; the colour goes sage → moss → ochre → vermilion with a calmer or stronger pulse by level.
- Zen: dialogs open like an unrolled scroll and roll up when closed; a click while a dialog closes no longer reaches what is underneath (every theme).
- IDENTITIES: an inactive account shows its real usage again. Its figures froze at the moment it was last active once its sign-in token expired (about 8 h after switching away), and REFRESH IDENTITIES did not help. deck-server now renews that token itself. Needs the updated deck-server on the node.
- A switch of account (by hand or AUTO-SWITCH at the limit) no longer resets a chat's permission mode and model to what it started with: the restarted agent keeps the mode chosen in the chat, BYPASS included. Needs the updated deck-server on the node.
- A sent message shows in the chat at once, dimmed: TRANSMITTING, then QUEUED while the run is busy, RECEIVED once the run took it (also between two steps of a turn), and then as a normal message. One sent while the run worked is now shown where the run took it; before, it was not shown at all. A message that did not get through says NOT DELIVERED, with RESEND and EDIT.
- Edit a sent message: ✎ EDIT on any of your messages (hover), or ABORT / Esc during a turn puts the message it answers back into the input. Enter sends the changed text in its place: the conversation goes back to before it and what followed is dropped, so nothing is repeated. Files the run changed meanwhile stay changed. Needs the updated deck-server.
- `deck-server work close ID...` / `work close --done`: a run closes the tabs of the runs it started (only its own; the ones waiting for you stay). Runs now split work into parallel runs on their own when it has independent parts, and close those runs once they have their results.

## [0.21.1] — 2026-12-15
- ARCHIVES: some closed runs were missing, and REFRESH did not bring them back. It depended on where a long transcript with non-English text was cut when it was read. Such runs are listed again, earlier ones included; their node needs the updated deck-server.
- ARCHIVES: a closed run is listed once. Before, it came back once for every set of tabs its space had ever had.
- ARCHIVES: closing a tab or pane updates the list by itself.

## [0.21.0] — 2026-12-15
- ICE (DECK CONFIG › ICE): each deck-server checks every command of its runs before it executes, in every permission mode, BYPASS included. Deleting a disk root or the home folder is refused, and the run is locked to reading until you write in it. Merging a PR, force push, deleting on the remote, releases, deploys, the GitHub sign-in and secrets wait for your ALLOW. Rules can be switched off one by one; own rules go in the node's guards.json.
- `deck-server work start --key K`: work under a key already running goes to that run instead of a second one. `deck-server work task` prints the task a run was started with, word for word, for after its context was compacted.
- A run whose turn ended on a passing API or network error (overload, 5xx, timeout, lost connection) continues by itself after 30 s, up to three times in a row, unless you write first.
- CYBERWARE (DECK CONFIG › CYBERWARE): each node's plugins, in Herdr's plugin format: install from a folder on that machine, switch on and off, remove, read their log. How to write one: docs/plugins.md.
- Windows: closing a tab, pane or space now ends its run on the node. Before, its processes stayed behind unseen, and `work start --key` could send work to a closed run. Stopping a deck-server on Windows now ends its runs too.

## [0.20.1] — 2026-12-15
- IDENTITIES: the 5H / 7D bars fit the width they have: the number of segments follows the sidebar, and in a narrow one the bar moves under its figures instead of being squeezed or hidden.
- A segment of a usage bar is always whole, lit or dark, also while the bar fills, empties or glitches. Any use above 0 % lights at least one segment, and only 100 % lights them all. Segments are parallelograms now.
- Chat: the coloured left edge of messages and steps follows the cut corner.

## [0.20.0] — 2026-12-14
- Two release channels, for Deck and deck-server: STABLE (default) and PREVIEW, which also gets early builds. Switch in DECK CONFIG › UPDATES. Back on STABLE, a newer PREVIEW build can be rolled back to the last stable release without reinstalling.
- DECK CONFIG › UPDATES lists this Deck and every linked deck-server with its version, what its channel offers and an UPDATE button. The update note is gone from the title bar; a yellow warning sign on DECK CONFIG says that an update is available.
- deck-server still looks for its updates itself, but no longer installs them on its own: it waits for UPDATE in Deck. Older deck-servers update themselves once more, then join the channel.

## [0.19.0] — 2026-12-14
- ARCHIVES: a NAME column with each run's name (the tab name from NETRUNNER DECK, else the title Claude gave it, else UNIDENTIFIED), and the filter finds runs by it. A name is no longer lost while other runs of the same space are open. Names of runs closed earlier need the updated deck-server on their node.
- A run keeps the name you gave it: Deck remembers it while the run is open, shows it in ARCHIVES, gives it back on RESTORE RUN and takes it along on COPY TO / MOVE TO. Before, a restored run was named after its repository.

## [0.18.0] — 2026-12-13
- One vocabulary everywhere (Netrunner Deck Lexicon v1): sessions are RUNS, accounts IDENTITIES, servers NODES, agents DAEMONS, harness LOADOUT, preferences DECK CONFIG, secrets KEY VAULT, chat COMMS, notifications ALERTS. States read EXECUTING, INPUT REQUIRED, STANDBY, COMPLETE. The old words still find commands in COMMAND INTERFACE. Nothing works differently.
- One set of buttons, tags and badges on every screen: the same shape, size and colours for the same kind of action. The main action is filled, removing is red, closing is grey, and the second click of a deletion keeps the button's width.
- The chat's messages, steps and footer have a new look.
- Paths, dates and small labels use the monospaced font they were designed for; it was not applied before.
- Longer labels no longer push buttons out of view: the window buttons, the chat header, DECK CONFIG › NODES and LOADOUT SYNC fit in a narrower window.

## [0.17.0] — 2026-12-13
- HARNESS › SYNC: compare the personal and repository harness (skills, agents, commands, hooks, settings, instructions, MCP servers) of two machines and sync it both ways. Double-click a row to switch between SYNC and SKIP, or use SYNC ALL / SKIP ALL for a whole section; what you skip is remembered for that pair of machines. Nothing is written before you confirm APPLY.
- SYNC also covers the own files of Codex, Copilot and Gemini, and can make those clients' files from the synced harness. This computer can be one side even without a deck-server on it.
- Secrets stay where they are: local settings, credentials, accounts, transcripts, and the env and headers of MCP servers are never copied.
- After a sync Deck offers to reboot the server, so that open chats pick up the new harness: REBOOT NOW or LATER. A yellow warning sign stays on PREFERENCES until it is done. PREFERENCES › RIG CONTROL reboots any connected deck-server at any time; chats continue where they were. On Windows a running turn is interrupted. Needs the updated deck-server.
- HARNESS: right-click an item of the personal harness to delete it from that machine. New look for repositories and files, a divider you can drag, and a file's frontmatter shown as a short table.
- ARCHIVE and UPLINK redesigned to match the session tree. HARNESS and ARCHIVE each remember their own hidden groups.
- UPLINK also lists pulls made in a terminal or by an agent, from the last two weeks. Needs the updated deck-server.
- Sidebar: clearer section headers with a fold arrow and a mode badge, and a matching ADD ACCOUNT button.

## [0.16.0] — 2026-12-10
- Sidebar redesign: the session tree has new repository headers, session indicators and NEW SESSION / WORKTREE / OPEN REPOSITORY buttons; each repository and worktree remembers whether it shows all sessions, active ones only or none.
- ACCOUNTS cards show 5H and 7D usage as segmented bars coloured by level (cyan, green, yellow, red). Bars breathe softly in cyan and green, glitch now and then in yellow and red, glow and scan on hover, and fill or empty smoothly when the figures change. Animations follow the system's reduced-motion setting.
- Collapsed ACCOUNTS is one compact line: the active account's name and small 5H / 7D bars with their percentages, with the same colours and effects. In a narrow sidebar the name and percentages stay readable.
- SESSION MAP restyled to match.

## [0.15.1] — 2026-12-09
- Account usage no longer runs into "too many requests": when the usage service refuses, deck-server waits as long as it asks (or longer after each refusal) and keeps showing the last known figures, marked stale, also after a restart. AUTO-SWITCH still reacts at once when a session reports the limit.
- deck-server no longer refreshes the sign-in of an account that is not active. Refreshing it replaced the token that Claude Code or another account tool on the same machine still held, so that account then needed a new sign-in. An inactive account whose sign-in has expired shows its last figures until it becomes active again.
- Windows: after deck-server restarts (also when it updates itself), the agent of a chat that ran before ends on its own. Before, it kept running next to the new one, and Claude processes piled up on the same session.

## [0.15.0] — 2026-12-09
- Agents organize their own work: in a deck-server chat, Claude can run `deck-server work` to open other sessions on its server, give them a task, wait for them, read their answer, send more or stop them. Workers are ordinary chats in the tree; their permission questions come to you. Each agent gets a short note about this and about its limits; nothing else is added to what it sees.
- `deck-server work meter` shows the server's accounts with their 5-hour and weekly use, and the agent's own context. In the chat, each finished turn shows how long it took and how much context it used; the last one also shows the active account's 5-hour use.
- Account AUTO-SWITCH runs on each deck-server, also while Deck is closed: it checks every 30 seconds and at once when a session hits the limit, switches to the next account in your order, and sends one "continue" to each turn the limit cut. Each server keeps its own order and exclusions; Deck sends its old settings to each server once. Switching by hand works as before.
- PREFERENCES › ACCOUNTS lists every connected server with its accounts, whichever session is selected. A deck-server that has not updated yet is switched by Deck with the settings kept in Deck, until it updates.
- Agents on deck-server never use an API key from the environment: `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN` and similar are removed for Claude Code, so it always runs on the subscription.
- Documentation brought up to date; old plans removed.

## [0.14.0] — 2026-12-07
- SESSIONS: its button cycles collapsed → active sessions only → everything; a click on a branch on screen folds it, another branch opens its session. Panels, lists and menus open and close smoothly; windows (PREFERENCES, dialogs, the palette) boot up from a dot.
- Chat: an **AGENTS** panel on the right (button **◇ AGENTS** in the chat header shows/hides it) lists the session's sub-agents and background shells: running ones first, type, how long, and for deck-server chats what each is doing now (last tool, tool count, tokens), nested agents too. Click a row for the task it was given and its result. Read from the transcript and the session's live stream, so it works for local and remote servers without a server update.
- Chat on deck-server: attach any file with **+**, by dropping it on the chat, or by pasting a file copied in Explorer. It goes to the session's server over the same connection as everything else (local or remote), and Claude gets the saved path; sent files show as chips under the message. Needs the updated deck-server.
- Chat history: **↑ earlier messages** (or scrolling to the top) loads older messages, **from the start** the whole conversation, including what came before a context compaction. Deck keeps a local copy of each transcript, so this is quick on remote servers too.
- Accounts can be renamed (RENAME in an account's menu); the name is kept on this computer and follows the account to every server.
- SESSION MAP: tiles are grouped by status in the legend's order (working, waiting, active, idle, shell), freshest first within each group.
- Fix: images pasted earlier show in the chat history instead of a broken picture.
- Fix: right after sending a message, the agent's previous reply no longer shows a second time for a moment.

## [0.13.0] — 2026-12-01
- The AFTER LIFE title glitches: torn slices, an RGB split with a green fringe, random bursts and scanline noise.
- A pasted image in chat no longer vanishes on the next tree refresh.
- PREFERENCES › SECRETS no longer resets what you are typing when the server list refreshes.
- Chats on deck-server have the claude.ai Artifact tool again (deck-server sets `CLAUDE_CODE_ARTIFACT=1` unless the environment sets it).

## [0.12.1] — 2026-11-27
(0.12.0 was tagged but never published: its build failed a formatting check. Everything below is new since 0.11.1.)
- PREFERENCES › SERVERS: STOP on a server on this computer (Herdr or deck-server) shuts it down after a second click (STOP SERVER?); its sessions and terminals end. Remote servers have no STOP.
- A chat reopened by COPY TO / MOVE TO or RESTORE no longer shows WORKING forever: what a slash command such as `/model` printed, echoed back after a resume, is not a new turn (Deck and deck-server).
- Windows notifications come from Netrunner Deck, with its name and icon, not from "Windows PowerShell" (also in a dev build).
- COPY TO / UPLINK work in checkouts made by an elevated Herdr (owned by Administrators): git no longer refuses them as "dubious ownership", and a git failure shows its `fatal:` line instead of a usage dump.
- The title bar no longer shows the active account and its quota; ACCOUNTS in the sidebar has it.
- Sidebar tags (ROOT, ⎇, ↓/↑ commits) are one height.

## [0.11.1] — 2026-11-27
- COPY TO / MOVE TO of a whole repository no longer stops on a worktree that is not on a branch: detached, missing and scratch worktrees (an agent's throwaway checkout under the temp folder) are left out, and the rest is transferred.
- deck-server names repositories right when its session file holds Windows paths.
- QUICKHACKS: a hack copied or moved to another server stays there. An older Deck running on the same data used to drop the hack's server, so copies fell back to this computer; Deck now keeps fields it does not know, and pins each old hack to this computer's deck-server once.

## [0.11.0] — 2026-11-27
- HARNESS, UPLINK, ARCHIVE and QUICKHACKS follow the server picked on the deck tab: what they show comes from that server's machine (its `~/.claude`, its checkouts, its closed sessions), labelled DECK or HERDR. With ALL, each server is its own section that folds like the server sections of SESSIONS. Pulls and pinned hacks are kept per server; RESTORE, DELETE and WRITE act on the entry's own server.
- QUICKHACKS: right-click a hack → COPY TO / MOVE TO another server. A hack whose skill or command that server's harness does not have is marked NOT IN THIS HARNESS.
- A view whose server cannot answer shows why (an older deck-server says to update it) instead of SCANNING… forever.
- SERVERS shows a non-default deck-server session's name next to the server (`deck@localhost · try`), so two sessions on one machine never look alike.
- PREFERENCES › CHAT: default permission mode and model for every new chat (CLI DEFAULT leaves them to Claude Code).
- PREFERENCES › NOTIFICATIONS: a Windows notification when an agent on any server needs you or finishes its turn, unless you are looking at that session; Herdr's sounds, each switch on its own. Coming back to Deck right after opens that session.
- Chats keep their conversation after the page reloads (they showed "new session — nothing said yet").
- Tidier chat: no blank lines inside lists, inline `code` shows as a chip while you type too, rounded image thumbnails, no `[Image #N]` chip in chat-only sessions.
- Deck looks for a new release every 10 minutes and when its window comes back to the front.

## [0.10.1] — 2026-11-25
- SECRETS lists every machine with a connected server, remote ones too (it showed only this PC), as tabs at the top; it opens on the selected session's machine. CONNECTIONS lists the same machines.
- SECRETS: COPY TO ▾ merges the shown `.env` into another machine's by key (same keys replaced, new keys appended, the rest kept) after a confirmation "N new, M replaced on <machine>".
- PREFERENCES keeps one size for every section; the SECRETS list has room below its last row.
- Esc, ✕ or a click outside no longer drop unsaved SECRETS edits: the panel stays and asks to SAVE or RELOAD.

## [0.10.0] — 2026-11-25
- PREFERENCES › SECRETS: `~/.claude/.env` of each machine (its deck-server) as a KEY / VALUE table — values masked with a reveal button per row, edit, + ADD, delete, SAVE, RELOAD. Comments, blank lines, order, `export`, quoting and CRLF are kept; Deck holds the values only while the panel is open. The server writes only that one file (atomically, 0600 on Unix).
- Installer with three kinds: client and server (default), client only, or server only. deck-server is installed windowless, starts when you sign in and updates itself; the choice is remembered and kept by updates. See docs/adr/0006-installer-kinds.md.
- deck-server on Windows never opens a console window (typed in a terminal it still prints there).
- COPY TO / MOVE TO between any connected servers, Herdr or deck-server, either way. The files are the work of Deck's bridge on each machine (built into Deck here, `deck-server bridge` there), so a machine with only Herdr works too and Herdr is not changed. On Herdr a branch arrives as a worktree in Herdr's own worktrees folder (it shows in its "open worktree"), joining the same repository when it is already there, and the session opens in a tab with `claude --resume`. Between two servers on one machine nothing is copied: the other server opens the same checkouts.
- Clone and GitHub sign-in are the bridge's work too, so they work on any machine Deck reaches.
- SESSIONS: a server's section folds and unfolds with a click on its header (▾/▸); the choice is remembered per server.

## [0.9.0] — 2026-11-25
- The chat header is taller; its labels and the mode and model buttons are 1.3× taller and sit on one centre line.
- Fix: a chat no longer blinks (the history vanishing for a moment, only the last reply left, then coming back). Showing a session again, or its id dropping for a moment while the live link to the server reconnects, now keeps the chat already read instead of emptying it and reading the transcript anew; the reply being written is not shown on its own before the history has loaded.
- deck-server on Windows updates itself like on Linux: CI publishes a Windows build to `deck-server-latest`; a running server downloads it (checksum verified), moves its own binary aside, puts the new one in place and restarts without a window, its sessions coming back from the snapshot.
- SERVERS shows each deck-server's build commit and marks one built by hand (or too old to say) as "LOCAL BUILD · NO UPDATES".
- The bottom bar shows this build (Deck version and commit, `dev` for a dev build) and the version of the selected session's server.

## [0.8.0] — 2026-11-25
- Clone from OPEN REPOSITORY: paste a git URL (https, ssh, `git@host:…`) and the server of that machine clones it into `~/{name}` (editable; a new or empty folder) with its own git and credentials, showing the phase and percent, then opens it as a new space. The clone goes on if the dialog is closed.
- GitHub sign-in per machine with the official GitHub CLI: when a github.com clone is refused, the dialog offers "Sign in to GitHub on {machine}". The server gets `gh` if the machine has none (official release, checksum verified, in its own data dir), runs `gh auth login --web`; Deck shows the one-time code and opens the link, you approve as your GitHub user, `gh` becomes git's credential helper there and the clone retries by itself. Claude's own git commands on that machine work too. PREFERENCES › CONNECTIONS shows per machine who it is signed in to GitHub as, with SIGN IN / SIGN OUT.
- Claude in a chat never waits for a git login prompt (`GIT_TERMINAL_PROMPT=0`): git fails at once with its reason.
- COPY TO / MOVE TO another server: right-click a repository (everything or chosen branches and sessions), a branch (it and all or some of its sessions) or a session. The repository arrives in `~/{name}` there with its full history, the chosen worktrees, uncommitted and untracked changes and its own harness; the Claude sessions arrive with their paths rewritten and resume there. MOVE removes them from the source only after the target has them. Busy sessions refuse; progress is shown and the work goes on when the dialog closes.
- HARNESS: PERSONAL and its items have COPY TO / MOVE TO as well (everything or chosen items; overwrite, skip or keep both on a name clash). Only instructions, skills, agents, commands and rules travel — never credentials, accounts, settings or transcripts.
- Fix: OPEN REPOSITORY on another machine said "not a directory" after CREATE · OPEN (Deck checked the folder on its own disk instead of leaving it to the server); quickhack launch and session restore no longer look at this PC's disk for a server's folders either.
- See docs/adr/0005-clone-and-transfer.md.

## [0.7.0] — 2026-11-25
- A new deck-server tab opens as a chat at once (it showed the agent's terminal until the tree caught up).
- Permission modes: bypass can be switched on; a mode or model change Claude refuses shows in the chat; modes are no longer checked against a built-in list, and after a server update a tab's agent replaces itself with the new binary on the same conversation.
- OPEN REPOSITORY on a server machine: lists the folders Claude Code knows there (not this PC's); a typed folder is always inside the server user's home (`repos`, `/repos`, `~/repos` → `<home>/repos`), the resolved path shows as you type, a missing folder is offered to be created ("Create folder …? CREATE · OPEN"); errors stay in the dialog.
- An empty chat says which machine and folder Claude works in. Errors name the server instead of "herdr".

## [0.6.0] — 2026-11-24
- deck-server: every pane is a Claude chat from the start. The server spawns each pane (default space, new space, tab, split, opened repository or worktree, restore after a restart) as its own `deck-server agent`, with no shell and nothing typed; Deck's typing path for deck-server is gone. See docs/adr/0004-chat-only-panes-and-accounts.md.
- ARCHIVE sees headless sessions: their Claude session id is in the tree (`agent_session`) and in the server's session snapshot; restore opens a tab and resumes the conversation in it (`deck.agent.resume`).
- Accounts per machine: deck-server keeps its machine's Claude accounts (list with 5h/7d usage, switch, remove; claude-swap's model in Rust) as `deck.accounts.*`. ACCOUNTS, the account badge and F1 show the accounts of the server that owns the selected session; a stock Herdr says accounts are not managed there. Deck no longer runs `cswap`.
- Sign in without a console: a chat on a machine with no Claude login shows a sign-in card; the server starts Claude's OAuth sign-in, Deck opens the link, you paste the code, the server keeps the account. ACCOUNTS' `+` adds another account the same way. After a switch or sign-in the machine's agents restart Claude when idle.
- The chat's mode button offers every Claude Code permission mode: manual, accept edits, plan, auto, don't ask, bypass.
- Fixes: the bridge no longer keeps a socket for every answered one-shot call (a long-lived remote bridge ran out of file descriptors, "os error 24", and its server showed OFFLINE); deck-server raises its open-files limit at start. The sign-in card keeps its code field while you sign in, and goes away once Claude runs signed in. Tidier chat header, narrower session tabs, no help text under SERVERS' + ADD.

## [0.5.0] — 2026-11-24
- SERVERS: + ADD opens a dialog (user, host, port) whose CHECK lists the machine's servers and pings each through its bridge; only the ones that answer are offered, with kind and version, to connect in one go. Non-default SSH ports work.
- SERVERS: ✕ removes a machine with all its servers (disconnects them, closes its bridge, stops scanning it); manually added addresses can be removed too.
- The periodic scan pings remote servers through the bridge and offers only those that answer; a machine that cannot be reached shows as one grey row with the reason instead of its old rows.
- deck-server runs Claude Code headless: `deck-server agent` in a pane starts Claude on the stream-json control protocol, without a terminal, and serves it as `deck.agent.*` (subscribe with replay, send, permission answers, interrupt, model and mode). See docs/adr/0003-headless-claude.md.
- Deck shows a Claude tab on deck-server only as a chat, with no console: new tabs, Quickhacks and archive restore start `deck-server agent`; the reply streams in as it is written; permission requests, AskUserQuestion and plan approval are cards in the chat; permission mode, model and stop are in the header; pasted images go with the message.

## [0.4.0] — 2026-11-24
- Several servers in one Deck: SERVERS preferences with discovery, connect/disconnect, rename; panes of all servers in one tree.
- Remote servers over SSH: type `user@host` in SERVERS to add a machine. Every server, local or remote, is reached the same way, through a bridge on its machine (inside Deck for this one, `deck-server bridge` over ssh for another); addresses read `machine:socket`.
- Chat view for remote panes: deck-server serves Claude Code transcripts (`deck.transcript.read` / `deck.transcript.stat`).
- deck-server lives in this repo (`server/`), builds for Linux in CI and updates itself from the `deck-server-latest` release with a live handoff.
- Fixes: the unsent chat draft is kept per tab; crisp tool-step markers; chamfered frames keep their edge.

## [0.3.0] — 2026-11-20
- Chat mode built from the Claude Code transcript: dialogue as chat bubbles, browser-style text selection.
- Session archive: close a space to cold storage, restore with `claude --resume`, delete with its worktree; tree by repo › worktree › session.
- Harness, Quickhacks and Uplink panels.
- Sessions and Archive trees restyled; no blinking while the agent works.

## [0.2.0] — 2026-11-04
- Incremental pane rendering without full repaint; cursor from the fork's `pane.read`.
- Tree actions and hotkeys: context menus, `+` buttons, F1 account picker, F2 next waiting agent, Ctrl+K palette.
- One sidebar tree: repo › space › tab › session, pane split, WAITING strip.
- OS notification when an agent starts waiting; window state and selected pane remembered.
- Release by tag with signed installer and in-app updater; bundled Rajdhani font.
- Input box pinned below the chat; Shift+Enter, clipboard paste.

## [0.1.0] — 2026-10-24
- Tauri 2 + Solid + xterm.js client for the Herdr JSON API.
- Async commands with deadlines, OFFLINE banner, visible errors.
- Event routing with debounced tree refresh; output events from the fork.
- Terminal input mapped to Herdr key names; dialogue frames for Claude Code.
- CI: typecheck, vitest, cargo test, clippy, Windows build; CSP.
