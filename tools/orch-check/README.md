# The orchestra as a whole (#143)

One command, again and again, on made-up providers:

    python3 tools/orch-check/check.py                # one process: no window, no network, no account
    python3 tools/orch-check/check.py --server       # also real servers of its own on the provider `demo`; one of them is killed
    python3 tools/orch-check/check.py --real HOME    # also: are Claude and Codex signed in below HOME? It starts no turn

It prints one JSON line for each criterion: `ok` true or false, or `skipped` and `why`; `with` says `fake` or `real`. The last line is the report of
the run: figures alone. `--server` builds deck-server, so it wants Zig, and is started from a terminal outside Deck.
`python3 tools/orch-check/test_check.py` checks without cargo that nothing passes by silence.

The case: a queue stands still, and the cause is not the one everybody guesses. The program dies while it makes a pull request, the server is new, an
account is used up, another provider finishes, a third session reviews. Then a like case, and one that only looks like it. The tasks, the ledger, the
router, the policy, the catalogue, the translators and the transcripts are the real ones; what the programs and the learning model say is written in the test
(`server/crates/deck-work/tests/scenario`).

| Criterion | What it proves | What it does not |
|---|---|---|
| `A1.contract` | the translators of Claude, Codex, Gemini and the demo keep one contract on recorded and made-up lines; a conversation of before is opened again | that the programs of today still write such lines |
| `A2.change-of-provider` | the next provider goes on by a brief: facts, ways, the wrong guess; not the talk | that a model makes good use of it |
| `A2.no-double-actions` | a pull request cut in the middle is made once; the attempt of before changes nothing any more | that every way to act outside is recognised |
| `A2.goes-on-by-itself` | with all accounts used up the task waits until the time the limit names, then begins | that a provider names that time, and rightly |
| `A2.no-questions` | what the policy allows is asked of nobody | a program that asks by itself |
| `A3.role-used-again`, `A3.item-used-again` | a role the user took and an item that was checked reach the next task | that they help |
| `A3.control-case` | with another cause the item is named as only similar, with what is missing | that a model then keeps from the wrong conclusion |
| `A3.rollback` | two failures take the item back; the role of before is the same to the byte | |
| `A4.costs-apart` | the report of #129 has review, learning and curator apart from the work | any saving: the figures are made up |
| `E2E.independent-review`, `E2E.report` | done only when another session passed that very state of the files; a report without a name, path or word | the quality of a review |
| `LEAK.secret`, `LEAK.transfer-and-sync`, `LEAK.private-project` | a planted secret and a planted private project are in no file, brief, kit, item, reply, pack or SYNC they must not be in; the secret stays in the session's own transcript and in the kit of the one server that needs it | a secret that Deck does not know and that has no known shape |
| `SERVER.change-of-hands`, `SERVER.reports-once` | the same over real panes, hosts and programs of the demo | |
| `SERVER.killed` | a push begun when the server was killed is not made again | a machine that loses its power |
| `OPEN.*` | nothing: a gap that is known, with its test beside it | |
| `REAL.*` | nothing by itself, always `skipped` | |

## Only with real accounts

The issue is not closed by what is made up. With Claude and Codex signed in, by hand, on a made-up project with a policy of its own:

1. `REAL.contract`: one small task through each of them, and a chat from before the update opened again.
2. `REAL.limit`: a task over a real limit. The other provider goes on; with both used up it resumes after the reset, and nobody was asked.
3. `REAL.control-case`: the unusual case, a like one, and the control with another cause: is the wrong conclusion drawn again?
4. `REAL.quality-and-cost`: the same work with and without the orchestra; quality, cost by the usage report (curator and reviews included) and how often the
   user had to step in. The report goes to the issue without names, paths and texts.
