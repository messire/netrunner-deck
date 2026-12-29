#!/usr/bin/env python3
"""The orchestra as a whole (#143): one JSON line for each criterion, with ok true, false, or skipped and why.

  check.py [--server] [--real HOME]

Without a switch: made-up providers in one process; no window, no network, no account. --server: also real servers of its own on the
provider `demo`, one of which is killed (it wants Zig, as every build of deck-server). --real: looks for signed in programs below HOME
and says what is to be done with them by hand; it starts no turn. README.md says what each criterion proves. Exit code 1: one is not ok.
"""
import json
import os
import subprocess
import sys

SERVER = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))), "server")
HERE = ["cargo", "test", "-p", "deck-work", "--test", "scenario", "--", "--nocapture", "--test-threads=1"]
PROGRAM = ["cargo", "build", "-p", "deck-agent", "--example", "fake_agent"]
TASKS = ["cargo", "test", "-p", "deck-server", "--test", "tasks", "--", "--include-ignored", "--test-threads=1"]

# What the whole scenario says itself, in lines `ORCH {...}`.
SAID = ["A1.contract", "A2.change-of-provider", "A2.no-double-actions", "A2.goes-on-by-itself", "A2.no-questions", "A3.role-used-again",
        "A3.item-used-again", "A3.control-case", "A3.rollback", "A4.costs-apart", "E2E.independent-review"]
# By the names of tests: all of them passed.
LEAK = {
    "LEAK.secret": ("leak::a_planted_secret_is_in_nothing_that_is_kept_shown_or_handed_on", "leak::a_call_with_a_token_in_it_is_not_held",
                    "leak::a_call_with_a_value_of_the_servers_list_is_not_held",
                    "leak::what_is_said_about_a_question_is_kept_without_the_servers_secrets",
                    "leak::an_address_without_an_owner_keeps_its_password_to_itself",
                    "leak::a_role_and_an_excerpt_without_a_secret_are_kept_as_they_were_said"),
    "LEAK.transfer-and-sync": ("leak::a_transfer_and_sync_leave_the_keys_where_they_are",),
    "LEAK.private-project": ("leak::a_private_project_is_in_nothing_of_another_one",),
}
# What a line that is ok does not say by its name.
WHAT = {
    "LEAK.transfer-and-sync": "keys of the home folder and an ignored .env stay. Exceptions: a repository's own .claude settings travel with it, keys included: the owner's decision is open; "
                              "by design committed history, uncommitted work, chosen transcripts and addresses of remotes go as they are, "
                              "and a secret in those goes with them",
    "LEAK.private-project": "the rules: what the policy decides and what the files have; what a server really answers is SERVER.private-project",
}
ON_SERVER = {
    "SERVER.change-of-hands": ("a_chat_becomes_a_task_and_changes_hands",),
    "SERVER.reports-once": ("both_reports_come_once_over_a_change_of_hands",),
    "SERVER.killed": ("a_push_cut_by_a_killed_server_is_not_made_twice",),
    "SERVER.private-project": ("no_reply_to_another_project_has_a_word_of_a_private_one",),
}
REAL = {
    "REAL.contract": "one task through a signed in Claude and Codex",
    "REAL.limit": "a real limit of a subscription: the other provider goes on, and the task resumes after the reset",
    "REAL.control-case": "a model that is given the learned item keeps from the wrong conclusion on the control case",
    "REAL.quality-and-cost": "quality, cost and user interventions of the same work with and without the orchestra",
}
# The folder each program keeps its login in. Only whether it is there is looked at, never what it says.
LOGINS = {"claude": ".claude/.credentials.json", "codex": ".codex/auth.json"}


def line(criterion, ok=None, why="", with_="fake"):
    out = {"criterion": criterion, "with": with_}
    return {**out, "skipped": True, "why": why} if ok is None else {**out, "ok": ok, **({"what": why} if why else {})}


def tests(text):
    """Of `cargo test`: each test and how it ended. With --nocapture its own words stand between the two."""
    ends, now = {}, None
    for row in text.splitlines():
        if row.startswith("test ") and " ... " in row:
            now, row = row[5:].split(" ... ", 1)
        word = row.strip().split(",")[0]
        if now and word in ("ok", "FAILED", "ignored"):
            ends[now], now = word, None
    return ends


def by_name(groups, ends):
    for criterion, names in groups.items():
        bad = [f"{n}: {ends.get(n, 'it was not run')}" for n in names if ends.get(n) != "ok"]
        yield line(criterion, not bad, "; ".join(bad) or WHAT.get(criterion, ""))


def in_process(text):
    said = {}
    for row in text.splitlines():
        at = row.find("ORCH {")
        if at >= 0:
            v = json.loads(row[at + 5:])
            said[v["criterion"]] = v
    for criterion in SAID:
        yield said.get(criterion) or line(criterion, False, "the test ended before it came to this")
    ends = tests(text)
    yield from by_name(LEAK, ends)
    # A gap that is known and open is no pass.
    for name in sorted(n for n, end in ends.items() if end == "ignored"):
        yield line("OPEN." + name.split("::")[-1], None, "a known gap: the test is there and is not met yet")


def report(text):
    return next((json.loads(r.split("ORCH-REPORT ", 1)[1]) for r in text.splitlines() if "ORCH-REPORT {" in r), None)


def run(command):
    done = subprocess.run(command, cwd=SERVER, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace")
    if done.returncode:
        print(done.stdout[-6000:], file=sys.stderr)
    return done.stdout


def real(home):
    for criterion, what in REAL.items():
        if home is None:
            yield line(criterion, None, f"{what}: only with real accounts (--real HOME)", "real")
            continue
        out = [name for name, file in LOGINS.items() if not os.path.exists(os.path.join(home, file))]
        why = f"not signed in there: {', '.join(out)}" if out else "signed in; the steps are done by hand, README.md"
        yield line(criterion, None, f"{what}: {why}", "real")


def main(args):
    home, server = None, "--server" in args
    rest = [a for a in args if a != "--server"]
    if rest[:1] == ["--real"] and len(rest) == 2:
        home, rest = rest[1], []
    if rest:
        print(__doc__)
        return 2
    text, lines = run(HERE), []

    def tell(rows):
        for row in rows:
            lines.append(row)
            print(json.dumps(row), flush=True)

    tell(in_process(text))
    if server:
        run(PROGRAM)
        tell(by_name(ON_SERVER, tests(run(TASKS))))
    else:
        tell(line(c, None, "starts real servers: --server") for c in ON_SERVER)
    tell(real(home))
    if numbers := report(text):
        print(json.dumps({"report": numbers}))
    return int(any(row.get("ok") is False for row in lines))


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
