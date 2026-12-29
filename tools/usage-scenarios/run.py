#!/usr/bin/env python3
"""What six fixed pieces of work cost on a real deck-server, with a made-up `claude` (docs/adr/0019-usage.md).

  run.py path/to/deck-server [--out result.json] [S1 ... S6]   run them, print the result as JSON
  run.py compare before.json after.json                        two results beside each other; exit code 1 when one is worse

README.md says what each shows and what it cannot. Linux. Each has a server and a home of its own below a temporary folder; no
Claude, no Slack, no network but 127.0.0.1.
"""
import json
import os
import shutil
import socket
import subprocess
import sys
import time
import traceback

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path[:0] = [HERE, os.path.join(HERE, "..", "bots-acceptance")]
import accept  # noqa: E402
import count  # noqa: E402

ROUNDS = 20
QUARTER = 900_000


class Trouble(Exception):
    pass


def now():
    return int(time.time() * 1000)


class Feeds(dict):
    """Counts how often each was read."""

    def __init__(self):
        super().__init__()
        self.reads = {}

    def get(self, name, default=None):
        self.reads[name] = self.reads.get(name, 0) + 1
        return super().get(name, default)


class Place:
    """A server, a project and the made-up `claude`."""

    def __init__(self, binary):
        self.run = accept.Run(binary)
        self.run.world.feeds = Feeds()
        try:
            self.up(binary)
        except (Exception, SystemExit):
            self.close(keep=True)
            raise

    def up(self, binary):
        self.node = n = accept.Node(self.run.world, binary, self.run.work)
        self.run.nodes.append(n)
        shutil.copy(os.path.join(HERE, "claude.py"), os.path.join(n.work, "bin", "claude"))
        home = n.env["HOME"]
        # A login nobody has, and no way to ask about it.
        n.env.update(https_proxy="http://127.0.0.1:9", HTTPS_PROXY="http://127.0.0.1:9")
        os.makedirs(os.path.join(home, ".claude"))
        self.put(home, ".claude/.credentials.json", json.dumps({"claudeAiOauth": {
            "accessToken": "made-up", "refreshToken": "made-up", "expiresAt": now() + 86_400_000 * 30, "scopes": ["user:inference"], "subscriptionType": "max"}}))
        self.put(home, ".claude.json", json.dumps({"oauthAccount": {
            "accountUuid": "00000000-0000-4000-8000-00000000000a", "emailAddress": "demo@example.invalid", "organizationName": "Demo"}}))
        self.project = os.path.join(home, "project")
        os.makedirs(self.project)
        for i in range(6):
            self.put(self.project, f"part-{i}.txt", "".join(f"line {k} of part {i}, which says nothing\n" for k in range(200)))
        git = ["git", "-c", "user.name=demo", "-c", "user.email=demo@example.invalid"]
        for args in (["init", "-q"], ["add", "-A"], ["commit", "-qm", "start"]):
            subprocess.run([*git, *args], cwd=self.project, env=n.env, check=True)
        n.start()
        self.since = now()

    @staticmethod
    def put(folder, name, text):
        with open(os.path.join(folder, name), "w") as f:
            f.write(text)

    def call(self, method, **params):
        with socket.socket(socket.AF_UNIX) as s:
            s.settimeout(120)
            s.connect(os.path.join(self.node.folder, "herdr.sock"))
            s.sendall(json.dumps({"id": "u", "method": method, "params": params}).encode() + b"\n")
            got = b""
            while not got.endswith(b"\n"):
                more = s.recv(1 << 16)
                if not more:
                    raise ConnectionError(method)
                got += more
        reply = json.loads(got)
        if "error" in reply:
            raise Trouble(f"{method}: {reply['error'].get('message')}")
        return reply["result"]

    def until(self, what, test, seconds=120):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            try:
                if test():
                    return
            except (OSError, Trouble, accept.Refused, KeyError, TypeError, IndexError):
                pass
            time.sleep(0.25)
        raise Trouble(f"it did not come: {what}")

    def agents(self):
        return {a["pane_id"]: a for a in self.call("deck.agent.list")["agents"]}

    def chat(self, main=False):
        pane = self.call("workspace.create", cwd=self.project, label="project", focus=False)["root_pane"]["pane_id"]
        self.until("the chat", lambda: self.agents()[pane]["session_id"])
        if main:
            self.call("deck.agent.main", pane_id=pane, on=True)
            # (Its `claude` is started again with the words of a MAIN.)
            time.sleep(6)
        return pane

    def written(self):
        """Every transcript, and what the made-up `claude` wrote down itself."""
        files = []
        for folder, _, names in os.walk(os.path.join(self.node.env["HOME"], ".claude", "projects")):
            files += [os.path.join(folder, n) for n in names if n.endswith(".jsonl")]
        log = os.path.join(self.node.claude, "calls.jsonl")
        return [count.rows(accept.text_of(f)) for f in sorted(files)], count.rows(accept.text_of(log)) if os.path.exists(log) else []

    def so_far(self):
        return count.count(*self.written(), self.since)

    def settled(self, **want):
        """So many of each are there, every chat is idle, and nothing more comes."""
        def there():
            s = self.so_far()
            return all(s[k] >= n for k, n in want.items()) and all(a["status"] == "idle" for a in self.agents().values())
        self.until(f"{want}, there is {self.so_far()}", there, 240)
        had = self.so_far()["calls"]
        until = now()
        time.sleep(8)
        if self.so_far()["calls"] != had:
            self.until("rest", there)
            until = now()
        wrong = [v["what"] for v in self.written()[1] if v.get("k") == "wrong"]
        if wrong:
            raise Trouble(f"a command of an agent failed: {wrong[0]}")
        got = self.so_far()
        if any(got[k] != n for k, n in want.items()):
            raise Trouble(f"there should be {want}, there is {got}")
        return until

    def close(self, keep):
        self.run.close(keep)


# ---- the scenarios: each returns when it was over, and what else it has to say ----

def s1(p):
    """MAIN with three workers: one has two subagents, one fails."""
    main = p.chat(main=True)
    p.since = now()
    p.call("deck.agent.send", pane_id=main, origin="desktop",
           text="Three things.\npart Parts: helpers: look at both parts\npart Look: look at the third\npart Break: break: build it")
    return p.settled(events_seen=3), {}


def s2(p):
    """A change with its review, the fixes and the recheck."""
    main = p.chat(main=True)
    p.since = now()
    p.call("deck.agent.send", pane_id=main, origin="desktop", text="One change.\npart Builder: build: change the first three parts")
    return p.settled(events_seen=4, reviews=2), {}


def s3(p):
    """A task out of Slack, its answer in the bot's voice: the calls the plugins make, without Slack."""
    main = p.chat(main=True)
    p.since = now()
    p.call("deck.agent.send", pane_id=main, origin="slack", text="From Slack.\npart Look: look at the third")
    p.settled(events_seen=1)
    p.call("deck.ask", system="You put a text into the voice of a persona. " + "It is calm. " * 100, prompt="The third part is all right.",
           model="sonnet", within_ms=20000, component="slack", origin="slack", **{"for": "styling"})
    return now(), {}


def rounds(p, feed, n):
    had = p.run.world.feeds.reads.get(feed, 0)
    p.until(f"{n} rounds", lambda: p.run.world.feeds.reads.get(feed, 0) >= had + n, 20 * n)


def watch(p, about):
    bot = p.node.bot("watch")
    p.node.begun(bot)
    p.since = now()
    about(p.run.world)
    rounds(p, "channel", ROUNDS)
    return bot


def s4(p):
    """A bot looks 20 times and there is no news."""
    watch(p, lambda world: None)
    return p.settled(events_seen=0), {"rounds": ROUNDS}


def s5(p):
    """The same with one event."""
    watch(p, lambda world: world.add("channel", "m1", "Where is the key?"))
    wrote = len(p.run.world.wrote("channel/m1"))
    if wrote != 1:
        raise Trouble(f"the event was answered {wrote} times")
    return p.settled(events_seen=1), {"rounds": ROUNDS}


def s6(p):
    """One chat over a restart of the server, a new `claude` (as after a switch), a compaction, a resume and a second copy of it."""
    pane = p.chat()
    session = p.agents()[pane]["session_id"]
    p.since = now()
    done = 0

    def say(text, calls=2):
        nonlocal done
        p.call("deck.agent.send", pane_id=pane, text=text, origin="desktop")
        done += calls
        p.until(f"the answer to {text}", lambda: p.so_far()["calls"] >= done and p.agents()[pane]["status"] == "idle")

    def there():
        p.until("the same conversation", lambda: p.agents()[pane]["session_id"] == session and p.agents()[pane]["connected"])
        time.sleep(6)

    say("look at one")
    p.node.stop().start()
    there()
    say("look at two")
    p.call("deck.agent.restart", pane_id=pane)
    there()
    say("look at three")
    say("/compact", 0)
    say("look at four")
    p.call("deck.agent.resume", pane_id=pane, session_id=session)
    there()
    say("look at five")
    until = p.settled(events_seen=0)
    projects = os.path.join(p.node.env["HOME"], ".claude", "projects")
    here = next(os.path.join(d, session + ".jsonl") for d, _, names in os.walk(projects) if session + ".jsonl" in names)
    os.makedirs(os.path.join(projects, "-another"))
    shutil.copy(here, os.path.join(projects, "-another", session + ".jsonl"))
    # What the server itself counts: neither of them may count a call twice.
    mine, start = p.so_far(), now() // QUARTER * QUARTER
    edges = [start - 4 * QUARTER, start + QUARTER]

    def server():
        r = p.call("deck.usage.report", edges=edges)
        return dict(zip(r["header"], r["total"]))

    p.until("the server has counted them", lambda: (server()["calls"] or 0) >= mine["calls"])
    time.sleep(10)
    r = server()
    of_server = {"calls": r["calls"], "tokens": {k: r[k] for k in count.CLASSES}}
    if of_server["calls"] != mine["calls"]:
        raise Trouble(f"the server counts {of_server}, there are {mine}")
    return until, {"server": of_server}


SCENARIOS = {"S1": s1, "S2": s2, "S3": s3, "S4": s4, "S5": s5, "S6": s6}


def play(name, binary):
    print(f"== {name}: {SCENARIOS[name].__doc__}", file=sys.stderr, flush=True)
    place, why, more, until = None, "", {}, 0
    try:
        place = Place(binary)
        until, more = SCENARIOS[name](place)
    except (Exception, SystemExit) as e:
        why = f"{type(e).__name__}: {e}"
        print(traceback.format_exc(), file=sys.stderr, flush=True)
    if place is None:
        return {"ok": False, "why": why, **count.count([], [])}
    try:
        return {"ok": not why, **({"why": why} if why else {}), **count.count(*place.written(), place.since, until), **more}
    finally:
        place.close(keep=bool(why))


def main(args):
    if args[:1] == ["compare"] and len(args) == 3:
        files = [json.loads(accept.text_of(f)) for f in args[1:]]
        table, wrong = count.compare(*files)
        print("\n".join([f"{'':4} {'':14} {'before':>12} {'after':>12}", *table, *(f"WORSE {w}" for w in wrong)]))
        return int(bool(wrong))
    out = None
    if "--out" in args:
        at = args.index("--out")
        out = args[at + 1]
        del args[at:at + 2]
    if not args or args[0].startswith("-") or any(a not in SCENARIOS for a in args[1:]):
        print(__doc__ + "\n" + "\n".join(f"  {n}  {f.__doc__}" for n, f in SCENARIOS.items()), file=sys.stderr)
        return 2
    # What accept.py prints of its own checks is not the result.
    real, sys.stdout = sys.stdout, sys.stderr
    done = {"v": 1, "scenarios": {n: play(n, os.path.abspath(args[0])) for n in args[1:] or SCENARIOS}}
    sys.stdout = real
    text = json.dumps(done, indent=1)
    print(text)
    if out:
        with open(out, "w") as f:
            f.write(text + "\n")
    return int(not all(s["ok"] for s in done["scenarios"].values()))


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
