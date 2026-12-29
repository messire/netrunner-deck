#!/usr/bin/env python3
"""The acceptance of the bots (docs/adr/0016-construct-life.md): real servers, made-up everything else.

  accept.py path/to/deck-server [--before path/to/an/older/deck-server] [--out results.json] [scenario ...]

README.md says what to build and what each scenario shows. Linux. Every server has a home of its own below a temporary
folder; no Claude, no network but 127.0.0.1. Prints a line per check; exit code 1 when one failed.
"""
import http.server
import json
import os
import random
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import traceback
import urllib.parse

HERE = os.path.dirname(os.path.abspath(__file__))


def text_of(*path):
    with open(os.path.join(*path), encoding="utf-8") as f:
        return f.read()


SPECS = json.loads(text_of(HERE, "bots.json"))
PROGRAMS = {n: text_of(HERE, "programs", n) for n in ("check.py", "act.py", "verify.py")}
# How long a wait lasts at most, times this.
PATIENCE = float(os.environ.get("ACCEPT_PATIENCE", "1"))
results = []


def check(name, ok, detail=""):
    results.append({"check": name, "ok": bool(ok), **({} if ok else {"detail": str(detail)[:2000]})})
    print(("ok    " if ok else "FAIL  ") + name + ("" if ok else f"  {detail}"), flush=True)
    return ok


def until(name, test, seconds=60, tell=None):
    """Waits for `test` and says whether it came."""
    end = time.monotonic() + seconds * PATIENCE
    while True:
        try:
            if test():
                return check(name, True)
        except (Refused, OSError, KeyError, TypeError, IndexError):
            pass
        if time.monotonic() > end:
            break
        time.sleep(0.25)
    try:
        return check(name, False, json.dumps(tell()) if tell else "it did not come")
    except (Refused, OSError, KeyError, TypeError, IndexError) as e:
        return check(name, False, f"it did not come, nor what is there instead: {type(e).__name__}: {e}")


class Refused(Exception):
    pass


class Skipped(Exception):
    """This run has not what the scenario needs: it showed nothing."""


class World:
    """The source of every bot, and the place they write to."""

    def __init__(self):
        world, self.feeds, self.writes, self.away, self.lock = self, {}, [], False, threading.Lock()

        class Handler(http.server.BaseHTTPRequestHandler):
            def reply(self, v, code=200):
                body = json.dumps(v).encode()
                self.send_response(code)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def do_GET(self):
                at = urllib.parse.urlparse(self.path)
                q = dict(urllib.parse.parse_qsl(at.query))
                if world.away:
                    return self.reply({}, 503)
                with world.lock:
                    if at.path == "/written":
                        return self.reply([w for w in world.writes if (w["key"], w["by"]) == (q["key"], q["by"])])
                    items = world.feeds.get(at.path[len("/feed/"):], [])
                    self.reply([i for i in items if i["n"] > int(q["after"])])

            def do_POST(self):
                w = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                with world.lock:
                    world.writes.append({"key": w["key"], "by": w["by"], "at": time.time()})
                    n = len(world.writes)
                self.reply(f"w-{n}")

            def log_message(self, *_):
                pass

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.server.server_port}"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def add(self, feed, key, text="A change."):
        with self.lock:
            items = self.feeds.setdefault(feed, [])
            items.append({"n": len(items) + 1, "key": key, "text": text})

    def wrote(self, key):
        """Who wrote it, one entry a time."""
        with self.lock:
            return [w["by"] for w in self.writes if w["key"] == key]

    def twice(self):
        """What one bot wrote more than once."""
        with self.lock:
            all_ = [(w["key"], w["by"]) for w in self.writes]
        return sorted({w for w in all_ if all_.count(w) > 1})


class Node:
    """A server with a home of its own."""

    def __init__(self, world, binary, work, name="node", migrates=True):
        self.world, self.name, self.work, self.process = world, name, os.path.join(work, name), None
        self.claude = os.path.join(self.work, "claude")
        self.clock = os.path.join(self.work, "ahead")
        bin_ = os.path.join(self.work, "bin")
        for d in ("home", "claude", "bin", "config", "state"):
            os.makedirs(os.path.join(self.work, d))
        shutil.copy(os.path.join(HERE, "claude.py"), os.path.join(bin_, "claude"))
        os.chmod(os.path.join(bin_, "claude"), 0o755)
        # A clean environment: a server takes one that carries a pane or a run for an agent's, and refuses it the user's own words.
        self.env = {
            "HOME": os.path.join(self.work, "home"), "PATH": bin_ + ":/usr/bin:/bin", "LANG": "C.UTF-8", "SHELL": "/bin/sh", "USER": "tester",
            "XDG_CONFIG_HOME": os.path.join(self.work, "config"), "XDG_STATE_HOME": os.path.join(self.work, "state"),
            "ACCEPT_DIR": self.claude, "ACCEPT_URL": world.url, "DECK_TEST_AHEAD": self.clock,
        }
        self.use(binary, migrates)

    def use(self, binary, migrates=True):
        """The binary the next start takes. `migrates=False`: a server from before the migration."""
        to = os.path.join(self.work, "bin", "deck-server")
        shutil.copy(binary, to + ".new")
        os.chmod(to + ".new", 0o755)
        os.replace(to + ".new", to)
        self.env.pop("DECK_TEST_MIGRATION", None)
        if not migrates:
            self.env["DECK_TEST_MIGRATION"] = "0"
        return self

    def start(self):
        with open(os.path.join(self.work, "server.log"), "a") as log:
            self.process = subprocess.Popen([os.path.join(self.work, "bin", "deck-server"), "--foreground"], cwd=self.work, env=self.env,
                                            stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)
        end = time.monotonic() + 60
        while time.monotonic() < end:
            # (A debug build has a folder of its own.)
            for d in ("deck-server-dev", "deck-server"):
                self.folder = os.path.join(self.work, "config", d)
                try:
                    self.call("list")
                    return self
                except (OSError, Refused):
                    pass
            if self.process.poll() is not None:
                break
            time.sleep(0.1)
        raise SystemExit(f"{self.name}: the server did not start: " + text_of(self.work, "server.log")[-2000:])

    def stop(self, hard=False):
        if self.process and self.process.poll() is None:
            self.process.send_signal(signal.SIGKILL if hard else signal.SIGTERM)
            try:
                self.process.wait(70)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()
        self.process = None
        return self

    def ahead(self, seconds):
        had = int(text_of(self.clock)) if os.path.exists(self.clock) else 0
        with open(self.clock + ".new", "w") as f:
            f.write(str(had + seconds * 1000))
        os.replace(self.clock + ".new", self.clock)

    def call(self, method, **params):
        """A new connection each time: nobody stays connected."""
        with socket.socket(socket.AF_UNIX) as s:
            s.settimeout(120)
            s.connect(os.path.join(self.folder, "herdr.sock"))
            s.sendall(json.dumps({"id": "a", "method": "deck.construct." + method, "params": params}).encode() + b"\n")
            got = b""
            while not got.endswith(b"\n"):
                more = s.recv(1 << 16)
                if not more:
                    raise ConnectionError(method)
                got += more
        reply = json.loads(got)
        if "error" in reply:
            raise Refused(f"{method}: {reply['error'].get('code')}: {reply['error'].get('message')}")
        return reply["result"]

    def spec(self, kind, change):
        text = json.dumps(SPECS[kind]).replace("@URL", self.world.url)
        spec = json.loads(text.replace("@FOLDER", os.path.join(self.work, "home", change.pop("folder", "work"))))
        for path, v in change.items():
            at = spec
            *way, last = path.split("__")
            for part in way:
                at = at[part]
            at[last] = v
        if folder := spec["work"].get("agent", {}).get("workspace"):
            os.makedirs(folder, exist_ok=True)
        return spec

    def bot(self, kind, start=True, **change):
        """Made as an agent and the user make it: created, allowed, tried, started."""
        spec = self.spec(kind, change)
        files = {} if "workspace" in spec["work"].get("agent", {}) else PROGRAMS
        made = self.call("create", request_id=spec["name"], spec=spec, files=files)
        id_ = made["id"]
        if not start:
            return id_
        if made.get("asks"):
            self.call("approve", id=id_, version=1)
        else:
            self.call("trial", id=id_)
        until(f"{self.name}: {spec['name']} passes its trial", lambda: self.get(id_)["trial"]["state"] == "ok", tell=lambda: self.get(id_)["trial"])
        self.call("start", id=id_)
        return id_

    def get(self, id_):
        return self.call("get", id=id_)

    def begun(self, *ids):
        """They have read their source once: from here on what is new there is theirs."""
        return until(f"{self.name}: the bots have looked once", lambda: all(self.state(i)["begun"] for i in ids))

    def state(self, id_):
        return json.loads(text_of(self.folder, "constructs", id_, "state.json"))

    def ledger(self, **q):
        return self.call("ledger.search", limit=1000, **q)["records"]

    def calls(self, kind=None):
        try:
            all_ = [json.loads(line) for line in text_of(self.claude, "calls.jsonl").splitlines()]
        except FileNotFoundError:
            return []
        return [c for c in all_ if kind in (None, c["kind"])]

    def owes(self):
        """By name: what each bot has to do, may do and where it has read to. The migration may change none of it."""
        out = {}
        for b in self.call("list")["bots"]:
            spec, state = self.get(b["id"])["spec"], self.state(b["id"])
            out[b["name"]] = {"id": b["id"], "desired": state["desired"], "cursor": state["cursor"], "contract": spec["contract"],
                              "same": {k: spec.get(k) for k in ("trigger", "work", "permissions", "secrets", "limits", "retry", "config", "backfill")}}
        return out

    def through(self, seconds=120):
        """The migration is over; it waits for the clock where it has to."""
        def is_():
            m = self.call("migration.get")
            return m["version"] >= 1 and m["state"] == ""
        return until(f"{self.name}: the migration is through", is_, seconds, lambda: self.call("migration.get"))


class Deck(threading.Thread):
    """What Deck does between nodes that do not know each other (src/constructStore.ts), and nothing else."""

    def __init__(self, *nodes):
        super().__init__(daemon=True)
        self.nodes, self.away, self.open = nodes, set(), True

    def run(self):
        while self.open:
            told = []
            for n in self.nodes:
                try:
                    if n.name in self.away:
                        raise OSError
                    told.append({"name": n.name, "online": True, "node": n.call("node")})
                except (OSError, Refused):
                    told.append({"name": n.name, "online": False})
            for n in self.nodes:
                try:
                    if n.name not in self.away:
                        n.call("nodes", nodes=[{**t, "here": t["name"] == n.name} for t in told])
                        for job in n.call("list", relay=True).get("relays", []):
                            self.carry(n, job)
                except (OSError, Refused):
                    pass
            time.sleep(0.5)

    def carry(self, source, job):
        if not source.call("relay.take", relay_id=job["id"], deck="accept")["taken"]:
            return
        try:
            to = next(n for n in self.nodes if n.name == job["node"] and n.name not in self.away)
            answer = {"result": to.call(job["method"], **job["params"])}
        except (StopIteration, OSError, Refused) as e:
            answer = {"error": {"code": "offline", "message": str(e)}}
        source.call("relay.answer", relay_id=job["id"], **answer)


# ---- the scenarios ----

def review(run):
    """#67: one review a revision, whatever happens in between; the calls of Claude are counted."""
    n, w = run.node(), run.world
    w.add("reviews", "pr1@a")
    bot = n.bot("review")
    n.begun(bot)
    before = len(n.calls("answer"))
    w.add("reviews", "pr1@b")
    until("a new revision has its review", lambda: w.wrote("reviews/pr1@b"))
    n.call("event", id=bot, event={"key": "reviews/pr1@b", "target": "acme/app", "data": {}})
    w.add("reviews", "pr1@b")
    n.stop().start()
    w.add("reviews", "pr1@c")
    until("after a restart it goes on", lambda: w.wrote("reviews/pr1@c"))
    n.call("pause", id=bot)
    w.add("reviews", "pr1@d")
    time.sleep(15 * PATIENCE)
    check("paused it writes nothing", not w.wrote("reviews/pr1@d"))
    n.call("start", id=bot)
    until("resumed it catches up", lambda: w.wrote("reviews/pr1@d"))
    check("what was there before it began has none", not w.wrote("reviews/pr1@a"))
    check("no revision has two", not w.twice(), w.twice())
    check("one call of Claude a revision", len(n.calls("answer")) - before == 3, n.calls("answer"))


def watch(run):
    """#67: a standing look at a channel; its source goes away for a while. Nobody is connected."""
    n, w = run.node(), run.world
    bot = n.bot("watch")
    n.begun(bot)
    before = len(n.calls("answer"))
    w.add("channel", "m1", "Lunch is here.")
    w.add("channel", "m2", "Where is the key?")
    until("a question is answered", lambda: w.wrote("channel/m2"))
    w.away = True
    w.add("channel", "m3", "Who has the key now?")
    until("the bot says that its source is away", lambda: n.get(bot)["failures"] > 0)
    w.away = False
    n.ahead(120)
    until("back again, the question of meanwhile is answered", lambda: w.wrote("channel/m3"))
    check("what is no question has no answer", not w.wrote("channel/m1"))
    check("no question has two", not w.twice(), w.twice())
    check("Claude was asked for the questions only", len(n.calls("answer")) - before == 2, n.calls("answer"))


def fleet(n):
    """Eight bots of before."""
    ids = {
        "standing": n.bot("old-claude", name="Rounds", folder="rounds"),
        "waits": n.bot("old-claude", name="Rollout", folder="rollout", work__agent__prompt="Look whether ACME-12 is done and answer there."),
        "over": n.bot("old-watch", name="Launch", about="Leads the work on ACME-40.", config__feed="launch",
                      permissions__actions=[{"kind": "test.write", "target": "acme/launch"}]),
        "paused": n.bot("old-claude", name="Resting", folder="resting"),
        "asks": n.bot("old-claude", start=False, name="Not allowed", folder="asks"),
        "elder": n.bot("old-watch"),
        "same": n.bot("old-watch", name="Watch again"),
        "partly": n.bot("old-watch", name="Watch and tell", work__agent={"prompt": "Review it, and tell the others."}),
    }
    n.call("pause", id=ids["paused"])
    n.begun(*(ids[k] for k in ("elder", "same", "partly")))
    n.world.add("old", "before")
    until("every bot of before does its work", lambda: len(n.world.wrote("old/before")) == 3)
    return ids


def compare(n, ids, had):
    """Nothing is lost, done twice or allowed more: what each owed before and owes now."""
    now = n.owes()
    entries = {b["id"]: b for b in n.call("migration.get")["bots"]}
    for name, was in had.items():
        if was["id"] in (ids["same"], ids["over"]):
            continue
        is_ = now.get(name) or {}
        same = is_.get("same") == was["same"] and is_.get("desired") == was["desired"]
        check(f"{name}: the same duties, rights and state", same, {"was": was, "is": is_})
        check(f"{name}: its cursor did not go back", (is_.get("cursor") or 0) >= (was["cursor"] or 0), {"was": was["cursor"], "is": is_.get("cursor")})
    of = {k: entries.get(i, {}).get("class") for k, i in ids.items()}
    check("each was taken for what it is", [of[k] for k in ("standing", "waits", "over", "same")] == ["permanent", "waiting", "finished", "duplicate"], of)
    check("the one nobody allowed stays as it was", entries.get(ids["asks"], {}).get("step") == "kept", entries.get(ids["asks"]))
    told = [r.get("bot") for r in n.ledger(kind="migration") if r.get("bot")]
    check("each is told of once", all(told.count(i) == 1 for k, i in ids.items() if k != "over"), told)
    n.world.add("old", "after")
    until("what is new is done by the elder and by the one that differs", lambda: sorted(n.world.wrote("old/after")) == sorted([ids["elder"], ids["partly"]]),
          tell=lambda: n.world.wrote("old/after"))
    # What came while no server ran.
    writers = n.world.wrote("old/between")
    check("what came in between was done, by none twice", ids["elder"] in writers and ids["partly"] in writers, writers)
    check("nothing is written twice", not n.world.twice(), n.world.twice())


def upgrade(run):
    """#120, #122: the bots of an older server under a new one, and the second start."""
    n = run.node(before=True)
    ids = fleet(n)
    had = n.owes()
    n.stop()
    n.world.add("old", "between")
    n.use(run.now).start().through()
    n.ahead(400)
    until("the one whose task is done ends after a second look", lambda: n.get(ids["over"])["life"]["ended"]["outcome"] == "succeeded",
          tell=lambda: n.get(ids["over"])["life"])
    compare(n, ids, had)
    copies = n.call("backup.list")
    check("there is a copy from before", "migration" in json.dumps(copies), copies)
    sorts, was = len(n.calls("sort")), {k: n.get(i)["version"] for k, i in ids.items()}
    n.stop().start()
    time.sleep(15 * PATIENCE)
    check("a second start looks at none anew", len(n.calls("sort")) == sorts and {k: n.get(i)["version"] for k, i in ids.items()} == was)
    n.call("migration.undo", id=ids["standing"])
    check("one can be given back", n.get(ids["standing"])["spec"]["contract"] == 1, n.get(ids["standing"])["spec"])


def killed(run):
    """#120, #122: kill -9 again and again while the bots are migrated."""
    n = run.node(before=True)
    ids = fleet(n)
    had = n.owes()
    n.stop()
    n.world.add("old", "between")
    n.use(run.now)
    chance, met = random.Random(122), []
    for _ in range(8):
        n.start()
        time.sleep(chance.uniform(0.2, 3) * PATIENCE)
        m = n.call("migration.get")
        n.stop(hard=True)
        met.append((m["version"], m["state"]))
    check("at least one kill met the migration at work", any(version < 1 and state for version, state in met), met)
    n.start().through()
    n.ahead(400)
    until("the one whose task is done ends", lambda: n.get(ids["over"])["life"]["ended"]["outcome"] == "succeeded")
    compare(n, ids, had)
    versions = {k: n.get(i)["last_version"] for k, i in ids.items()}
    check("none has more than one new version", all(v <= 2 for v in versions.values()), versions)


def back(run):
    """#122: back to the older server, and forward again. Needs --before."""
    if not run.older:
        raise Skipped("needs --before")
    n = run.node(before=True)
    ids = fleet(n)
    n.stop()
    n.use(run.now).start().through()
    went = n.call("update.back", version="0.0.1", bot_contract=1)
    check("the bots are made ready for the older server", "Watch" in went["went_back"], went)
    n.stop()
    n.world.add("old", "older")
    n.use(run.before).start()
    listed = n.call("list")
    check("the older server reads every bot", not listed.get("broken"), listed.get("broken"))
    until("they work there, from where they were", lambda: ids["elder"] in n.world.wrote("old/older") and ids["partly"] in n.world.wrote("old/older"))
    n.stop()
    sorts = len(n.calls("sort"))
    n.use(run.now).start()
    until("the newer server gives each its newer version back", lambda: n.get(ids["elder"])["spec"]["contract"] == 2)
    n.world.add("old", "newer")
    until("and they go on", lambda: ids["elder"] in n.world.wrote("old/newer"))
    check("none is looked at anew", len(n.calls("sort")) == sorts)
    check("nothing is written twice", not n.world.twice(), n.world.twice())


def night(run):
    """#122: a night without the user. Three tasks at a time, one call that waits for a yes, a restart, the answer in the morning."""
    n, w = run.node(), run.world
    standing, queue = n.bot("review"), n.bot("queue")
    w.add("report", "r1")
    once = n.bot("once")
    n.begun(standing)

    def task(key, does=""):
        n.call("event", id=queue, event={"key": key, "data": {"does": does}})

    def states():
        return {t["key"]: t["state"] for t in n.call("task.list", id=queue)["tasks"]}

    for key, does in (("slow1", "slow"), ("slow2", "slow"), ("merge", "merge"), ("work1", ""), ("work2", ""), ("work3", "")):
        task(key, does)
    until("the call that needs a yes is held", lambda: states()["merge"] == "held", tell=states)
    until("the others go on beside it", lambda: all(states()[k] == "done" for k in ("work1", "work2", "work3")), tell=states)
    check("the slow ones are still at work", [states()[k] for k in ("slow1", "slow2")] == ["running"] * 2, states())
    until("the one for one report wrote it and is put away", lambda: w.wrote("report/r1") and once in json.dumps(n.call("archive.list")))
    n.stop()
    cut = len(n.calls("task"))
    n.start()
    until("after a restart the slow ones are at work again", lambda: [states()[k] for k in ("slow1", "slow2")] == ["running"] * 2, tell=states)
    n.ahead(8 * 3600)
    w.add("reviews", "night")
    until("the standing one still listens", lambda: w.wrote("reviews/night"))
    check("nothing was merged overnight", not w.wrote("merge") and states()["merge"] == "held", states())
    holds = n.call("hold.list")["holds"]
    if check("one question waits", len(holds) == 1, holds):
        h = holds[0]
        answer = {"id": h["bot"], "hold": h["id"], "seq": h["seq"], "version": h["bot_version"], "answer": "allow_once"}
        n.call("hold.answer", **answer)
        try:
            n.call("hold.answer", **answer)
            check("a second answer does not count", False)
        except Refused as e:
            check("a second answer does not count", "already_answered" in str(e), e)
    until("the call is made", lambda: w.wrote("merge"))
    for key in ("slow1", "slow2"):
        open(os.path.join(n.claude, "go-" + key), "w").close()
    until("every task is done", lambda: set(states().values()) == {"done"}, tell=states)
    time.sleep(5 * PATIENCE)
    starts = [c["key"] for c in n.calls("task") if c["does"] == "start"]
    check("what was held went on once", starts.count("merge") == 2, starts)
    check("nothing is done twice", not w.twice(), w.twice())
    # What the restart cut never said that it ended: after it the count begins anew.
    for when, calls in (("before the restart", n.calls("task")[:cut]), ("after it", n.calls("task")[cut:])):
        at = most = 0
        for c in calls:
            at += 1 if c["does"] == "start" else -1
            most = max(most, at)
        check(f"never more than three at a time {when}", most <= 3, most)
    n.call("postmortem", id=once)
    until("what was put away can still be looked back on", lambda: n.ledger(kind="postmortem", bot=once), 120)


def nodes(run):
    """#120, #122: the same bot on two nodes, one of which cannot be reached at first."""
    w = run.world
    far, here = run.node("far", before=True), run.node("here", before=True)
    elder = far.bot("old-watch")
    time.sleep(1 * PATIENCE)
    younger, partly = here.bot("old-watch"), here.bot("old-watch", name="Watch and tell",
                                                                 work__agent={"prompt": "Review it, and tell the others."})
    far.begun(elder)
    here.begun(younger, partly)
    had = {**far.owes(), **{f"here: {k}": v for k, v in here.owes().items()}}
    for n in (far, here):
        n.stop()
        n.use(run.now).start()
    deck = Deck(far, here)
    deck.away.add("far")
    deck.start()
    try:
        far.through()
        here.through()
        here.ahead(700)
        w.add("old", "alone")
        until("while the other node is away both go on", lambda: sorted(w.wrote("old/alone")) == sorted([elder, younger, partly]), tell=lambda: w.wrote("old/alone"))
        check("a node that is away is not taken for an empty one", here.get(younger)["state"] == "active", here.get(younger)["state"])
        deck.away.clear()
        time.sleep(3 * PATIENCE)
        here.ahead(700)
        until("once it answers, the younger one ends", lambda: here.get(younger)["life"]["ended"]["outcome"] == "replaced", 120, lambda: here.call("migration.get"))
        w.add("old", "both")
        until("from then on it is done by the elder and by the one that differs", lambda: sorted(w.wrote("old/both")) == sorted([elder, partly]), tell=lambda: w.wrote("old/both"))
        time.sleep(15 * PATIENCE)
        check("and by nobody else, once each", sorted(w.wrote("old/both")) == sorted([elder, partly]) and not w.twice(), w.writes)
        now = {**far.owes(), **{f"here: {k}": v for k, v in here.owes().items()}}
        for name, was in had.items():
            if was["id"] != younger:
                check(f"{name}: the same duties and rights", (now.get(name) or {}).get("same") == was["same"], {"was": was, "is": now.get(name)})
    finally:
        deck.open = False
        deck.join(130)


def mixed(run):
    """#122: a bot of contract 2 and an older server. Needs --before."""
    if not run.older:
        raise Skipped("needs --before")
    n = run.node(before=True)
    try:
        n.bot("review", start=False)
        check("an older server refuses a bot it cannot read", False)
    except Refused as e:
        check("an older server refuses a bot it cannot read", "contract" in str(e), e)
    bot = n.bot("old-watch")
    n.begun(bot)
    n.world.add("old", "mixed")
    until("and does those it can", lambda: n.world.wrote("old/mixed") == [bot])


SCENARIOS = {f.__name__: f for f in (review, watch, upgrade, killed, back, night, nodes, mixed)}


class Run:
    def __init__(self, now, before=None):
        self.now, self.before, self.older = now, before or now, before is not None
        self.world, self.work, self.nodes = World(), tempfile.mkdtemp(prefix="deck-bots."), []

    def node(self, name="node", before=False):
        n = Node(self.world, self.before if before else self.now, self.work, name, migrates=not before)
        self.nodes.append(n)
        return n.start()

    def close(self, keep):
        for n in self.nodes:
            n.stop()
        self.world.server.shutdown()
        self.world.server.server_close()
        if keep:
            print(f"      kept: {self.work}")
        else:
            shutil.rmtree(self.work, ignore_errors=True)


def play(name, now, before=None, keep=True):
    """One scenario; what it found is in `results`. The folder of one that failed stays."""
    print(f"== {name}", flush=True)
    first, run, skipped = len(results), Run(now, before), None
    try:
        SCENARIOS[name](run)
    except Skipped as e:
        skipped = str(e)
    except (Exception, SystemExit) as e:
        check(f"{name} came to its end", False, f"{type(e).__name__}: {e}\n{traceback.format_exc()}")
    finally:
        ok = all(r["ok"] for r in results[first:])
        calls = {n.name: {k: len(n.calls(k)) for k in ("answer", "round", "task", "sort", "postmortem")} for n in run.nodes}
        run.close(keep and not ok)
    if skipped:
        print(f"skip  {name}: {skipped}", flush=True)
        return {"scenario": name, "skipped": True, "why": skipped}
    print(f"      calls of Claude: {json.dumps(calls)}", flush=True)
    return {"scenario": name, "ok": ok, "calls": calls, "checks": results[first:]}


def main():
    args, given = sys.argv[1:], {}
    for name in ("--before", "--out"):
        if name in args:
            at = args.index(name)
            given[name] = os.path.abspath(args[at + 1])
            del args[at:at + 2]
    unknown = [a for a in args[1:] if a not in SCENARIOS]
    if not args or unknown or args[0].startswith("-"):
        print(__doc__ + "\n" + "\n".join(f"  {n:9}{f.__doc__}" for n, f in SCENARIOS.items()))
        return 2
    done = [play(name, os.path.abspath(args[0]), given.get("--before")) for name in args[1:] or SCENARIOS]
    if "--out" in given:
        with open(given["--out"], "w") as f:
            json.dump(done, f, indent=1)
    return int(not all(d.get("ok") or d.get("skipped") for d in done))


if __name__ == "__main__":
    sys.exit(main())
