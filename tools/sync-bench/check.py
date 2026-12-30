#!/usr/bin/env python3
"""Checks the node stream of a real deck-server (docs/adr/0017-node-sync.md).

What the tests of the crate `deck-agent` cannot reach: sockets, threads, the
app's tree, a restart. Starts an isolated server and hosts.py, stops both, and
writes only below a temporary folder. Linux; no Claude, no network.

  check.py path/to/deck-server [case]

The cases mostly wait, so all run beside each other, each with its own server.
Prints a line per check; exit code 1 when one failed.
"""
import json
import os
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
AGENTS = 40
OLDER = "an older build"
# What stands for `claude` below a real `deck-server agent`, as the real one was
# measured (2.1.354): it says of a message by its uuid that it has read it, that
# it began, that it is done, and echoes it once it has written it down. It takes
# no uuid twice, also when it is started again. A hook may block one: no echo.
# One that is interrupted before its echo is `cancelled`. An interrupt it reads
# while no turn runs does nothing (not measured: the worst that could be).
# It makes the session's file when it reads the first message, and refuses to
# make that session again; one without a file it does not resume.
# `down`, `older` in its folder: it does not start; it names no message.
CLAUDE = r"""#!/usr/bin/python3
import json, os, queue, sys, threading, time
HERE = os.environ["CHECK_CLAUDE"]
there = lambda name: os.path.exists(os.path.join(HERE, name))
path = os.path.join(HERE, "taken.jsonl")
if there("down"):
    sys.exit(1)
older = there("older")
def option(name):
    return sys.argv[sys.argv.index(name) + 1] if name in sys.argv else None
new, resumed = option("--session-id"), option("--resume")
session = new or resumed
folder = os.path.join(os.environ["HOME"], ".claude", "projects", "-check")
file = os.path.join(folder, session + ".jsonl")
if new and os.path.exists(file):
    sys.exit(f"Error: Session ID {new} is already in use.")
if resumed and not os.path.exists(file):
    sys.exit(f"No conversation found with session ID: {resumed}")
with open(os.path.join(HERE, "began.jsonl"), "a") as f:
    f.write(json.dumps(sys.argv[1:]) + "\n")
lock, todo = threading.Lock(), queue.Queue()
stop = threading.Event()
def say(**msg):
    with lock:
        print(json.dumps(msg), flush=True)
def of(msg, state):
    if not older:
        say(type="command_lifecycle", command_uuid=msg.get("uuid"), state=state)
def echo(msg):
    say(type="user", isReplay=True, parent_tool_use_id=None, message=msg["message"],
        uuid="its-own" if older else msg.get("uuid"))
def read():
    for line in sys.stdin:
        msg = json.loads(line)
        if msg["type"] == "control_request":
            if msg["request"]["subtype"] == "interrupt":
                stop.set()
            say(type="control_response",
                response={"subtype": "success", "request_id": msg["request_id"], "response": {}})
        if msg["type"] == "user":
            os.makedirs(folder, exist_ok=True)
            with open(file, "a") as f:
                f.write(json.dumps({"type": "queue-operation", "operation": "enqueue", "sessionId": session}) + "\n")
            of(msg, "queued")
            todo.put(msg)
    os._exit(0)
before = {json.loads(line)[2] for line in open(path)} if os.path.exists(path) else set()
known = set(before)
threading.Thread(target=read, daemon=True).start()
n = 0
later = []
alone = ("crash early", "crash", "interrupted", "blocked")
def joins(msg):
    return msg["message"]["content"] not in alone and (older or msg.get("uuid") not in known)
while True:
    msg = later.pop() if later else todo.get()
    n += 1
    text, ident = msg["message"]["content"], msg.get("uuid")
    if ident in known and not older:
        echo(msg)
        if ident in before:
            of(msg, "completed")
        continue
    time.sleep(0.3)
    stop.clear()
    of(msg, "started")
    if text == "crash early" and not there("crashed"):
        open(os.path.join(HERE, "crashed"), "w").close()
        os._exit(1)
    if text == "interrupted":
        of(msg, "cancelled")
        continue
    # What waits by now goes into the same turn, as one line with the uuid of the last.
    turn = [msg]
    while joins(msg) and not later and not todo.empty():
        more = todo.get()
        if joins(more):
            turn.append(more)
            of(more, "started")
        else:
            later.append(more)
    for one in turn:
        known.add(one.get("uuid"))
        with open(path, "a") as f:
            f.write(json.dumps([os.getpid(), one["message"]["content"], one.get("uuid")]) + "\n")
    say(type="system", subtype="init", session_id=session, model="bench-model",
        permissionMode="default")
    if text != "blocked":
        with open(file, "a") as f:
            f.write(json.dumps({"type": "user", "uuid": turn[-1].get("uuid")}, separators=(",", ":")) + "\n")
        for one in turn:
            echo(one)
        if text == "crash":
            os._exit(1)
        if stop.wait(5 if any("slow" in one["message"]["content"] for one in turn) else 0.1):
            with open(os.path.join(HERE, "cut.jsonl"), "a") as f:
                f.writelines(json.dumps(one["message"]["content"]) + "\n" for one in turn)
            say(type="result", subtype="error_during_execution", is_error=True)
            for one in turn:
                of(one, "completed")
            continue
        say(type="assistant", message={"id": f"msg-{os.getpid()}-{n}", "role": "assistant",
            "content": [{"type": "text", "text": "done"}]})
    say(type="result", subtype="success", is_error=False, result="done")
    for one in turn:
        of(one, "completed")
"""
BATCH = 32 * 1024
failed = 0


def check(name, ok, detail=""):
    global failed
    failed += not ok
    print(("ok    " if ok else "FAIL  ") + name + ("" if ok else f"  {detail}"), flush=True)


class Lines:
    """A connection that is read line by line."""

    def __init__(self, path, method, params, timeout=20):
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.settimeout(timeout)
        self.sock.connect(path)
        self.sock.sendall(json.dumps({"id": "c", "method": method, "params": params}).encode() + b"\n")
        self.rest = b""

    def read(self):
        while b"\n" not in self.rest:
            got = self.sock.recv(1 << 16)
            if not got:
                raise EOFError
            self.rest += got
        line, self.rest = self.rest.split(b"\n", 1)
        return json.loads(line), len(line)

    def close(self):
        self.sock.close()


class Client:
    """The records as Deck keeps them."""

    def __init__(self, path):
        self.path, self.epoch, self.cursor, self.records = path, None, 0, {}

    def digest(self):
        sums = [0] * 256
        for _, h, _ in self.records.values():
            sums[int(h[:2], 16)] ^= int(h[2:], 16)
        return [f"{s:014x}" for s in sums]

    def connect(self):
        params = {"protocol": 1}
        if self.epoch:
            params.update(epoch=self.epoch, cursor=self.cursor, digest=self.digest())
        self.line = Lines(self.path, "deck.agent.node", params)
        self.head = self.line.read()[0]["result"]
        if self.head["mode"] != "delta":
            # Their revs are of another count, or too old to compare.
            self.records = {k: (0, h, v) for k, (_, h, v) in self.records.items()}
        self.came, self.items, self.live, self.longest = set(), [], False, 0
        return self

    def step(self):
        msg, size = self.line.read()
        data = msg["data"]
        if msg["event"] == "deck.node.batch":
            self.longest = max(self.longest, size)
            for item in data["items"]:
                self.apply(item)
        elif msg["event"] == "deck.node.live":
            if not self.live and self.head["mode"] == "snapshot":
                self.records = {k: v for k, v in self.records.items() if k in self.came}
            self.epoch, self.cursor, self.live = self.head["epoch"], data["rev"], True
        return msg["event"]

    def apply(self, item):
        kind = item["kind"]
        if "ids" in item:
            panes = {i for k, i in self.records if k == "pane"}
            for key in [k for k in self.records if k[0] == kind and k[1] not in item["ids"]]:
                if self.records[key][1][:2] == item["bucket"] and not (kind == "agent" and key[1] in panes):
                    del self.records[key]
            return
        key = (kind, item["id"])
        self.items.append(key)
        known = self.records.get(key)
        if known and known[0] > item["rev"] and (self.live or self.head["epoch"] == self.epoch or key in self.came):
            return
        self.came.add(key)
        if item.get("gone"):
            self.records.pop(key, None)
        else:
            self.records[key] = (item["rev"], item["h"], item["set"])

    def sync(self):
        while self.step() != "deck.node.live":
            pass
        return self

    def until(self, test, seconds=10):
        """Reads until `test`; says whether it came."""
        end = time.monotonic() + seconds
        while not test():
            left = end - time.monotonic()
            if left <= 0:
                return False
            self.line.sock.settimeout(left)
            try:
                self.step()
            except (TimeoutError, socket.timeout):
                return bool(test())
        self.line.sock.settimeout(20)
        return True

    def agent(self, pane):
        record = self.records.get(("agent", pane))
        return record and record[2]

    def of(self, kind):
        return {i: v[2] for (k, i), v in self.records.items() if k == kind}


class Bench:
    def __init__(self, binary):
        self.work = tempfile.mkdtemp(prefix="deck-node-check.")
        self.bin = os.path.join(self.work, "bin")
        os.makedirs(self.bin)
        # The server must never find a real agent.
        with open(os.path.join(self.bin, "claude"), "w") as f:
            f.write(CLAUDE)
        shutil.copy(binary, os.path.join(self.bin, "deck-server"))
        for name in os.listdir(self.bin):
            os.chmod(os.path.join(self.bin, name), 0o755)
        self.stats = os.path.join(self.work, "stats.json")
        self.claude = os.path.join(self.work, "claude")
        os.makedirs(self.claude)
        self.env = {
            "CHECK_CLAUDE": self.claude,
            "HOME": os.path.join(self.work, "home"), "LANG": "C.UTF-8", "SHELL": "/bin/sh",
            "PATH": self.bin + ":/usr/bin:/bin", "DECK_SYNC_STATS": self.stats,
            "XDG_CONFIG_HOME": os.path.join(self.work, "config"), "XDG_STATE_HOME": os.path.join(self.work, "state"),
        }
        os.makedirs(self.env["HOME"])
        self.server = self.hosts = self.agent = None
        self.agents = []

    def start_server(self):
        log = open(os.path.join(self.work, "server.log"), "a")
        self.server = subprocess.Popen([os.path.join(self.bin, "deck-server"), "--foreground"], cwd=self.work,
                                       env=self.env, stdout=log, stderr=log, start_new_session=True)
        # (A debug build has a folder of its own.)
        paths = [os.path.join(self.work, "config", d, "herdr.sock") for d in ("deck-server", "deck-server-dev")]
        for _ in range(200):
            for path in paths:
                try:
                    socket.socket(socket.AF_UNIX).connect(path)
                    self.socket = path
                    return
                except OSError:
                    pass
            time.sleep(0.1)
        raise SystemExit("the server did not start")

    def start_hosts(self, build):
        self.facts = os.path.join(self.work, "facts.jsonl")
        out = open(os.path.join(self.work, "hosts.out"), "w")
        self.hosts = subprocess.Popen(
            [sys.executable, os.path.join(HERE, "hosts.py"), "--socket", self.socket, "--agents", str(AGENTS),
             "--holds", "2", "--build", build, "--log", self.facts, "--state", os.path.join(self.work, "agents.json")],
            env=self.env, stdout=out, start_new_session=True)
        for _ in range(300):
            if "ready" in open(out.name).read():
                return
            time.sleep(0.1)
        raise SystemExit("the hosts did not link")

    def start_agent(self, pane, *args):
        """A real host, with the made-up `claude`."""
        log = open(os.path.join(self.work, "agent.log"), "a")
        self.agent = subprocess.Popen([os.path.join(self.bin, "deck-server"), "agent", *args], cwd=self.work, stdout=log,
                                      stderr=log, stdin=subprocess.DEVNULL, start_new_session=True,
                                      env={**self.env, "HERDR_PANE_ID": pane, "HERDR_SOCKET_PATH": self.socket})
        self.agents.append(self.agent)

    def takes(self):
        """What the made-up `claude`s took: (process, text, uuid)."""
        try:
            return [tuple(json.loads(line)) for line in open(os.path.join(self.claude, "taken.jsonl"))]
        except FileNotFoundError:
            return []

    def set_claude(self, name, on):
        path = os.path.join(self.claude, name)
        if on:
            open(path, "w").close()
        elif os.path.exists(path):
            os.remove(path)

    def wait_for_hosts(self):
        """Their panes are made up: a server cannot know that they are coming."""
        first = Client(self.socket).connect().sync()
        there = first.until(lambda: len(first.of("agent")) == AGENTS, 30)
        # (One that links for the first time is shown while it still says what it has.)
        first.until(lambda: False, 2)
        first.line.close()
        check("the hosts are there", there, len(first.of("agent")))

    def call(self, method, **params):
        line = Lines(self.socket, method, params)
        try:
            return line.read()[0]
        finally:
            line.close()

    @staticmethod
    def stop(process):
        if process is None or process.poll() is not None:
            return
        process.terminate()
        try:
            process.wait(10)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()

    def close(self):
        for process in (*self.agents, self.hosts, self.server):
            self.stop(process)
            # What it started (shells of the panes) goes with its session.
            if process:
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
        shutil.rmtree(self.work, ignore_errors=True)


def threads(pid):
    return len(os.listdir(f"/proc/{pid}/task"))


def agents_and_requests(b, client):
    agents = client.of("agent")
    check("every agent is there", len(agents) == AGENTS, len(agents))
    check("a batch is at most 32 KB", client.longest <= BATCH, client.longest)
    asks = [a for a in agents.values() if a["asks"]]
    check("open requests are in the records, first", len(asks) == 2 and {k for k, _ in client.items[:2]} == {"agent"},
          client.items[:3])
    pane = "bench0:p0"
    agent = agents[pane]
    check("one directory of commands for all", len({a["dirs"]["commands"] for a in agents.values()}) == 1)
    got = b.call("deck.agent.dir", hash=agent["dirs"]["commands"])
    check("deck.agent.dir gives it", got.get("result", {}).get("kind") == "commands" and got["result"]["items"], str(got)[:200])
    request = agent["asks"][0]["request_id"]
    whole = b.call("deck.agent.ask", pane_id=pane, request_id=request)
    check("deck.agent.ask gives the request", whole.get("result", {}).get("input") == {"command": "echo generated"}, whole)

    # A client that does not read, beside one that does.
    slow = Client(b.socket).connect()
    command = {"id": "op-1", "epoch": client.head["epoch"], "ops": client.head["ops"]}
    answer = {"pane_id": pane, "request_id": request,
              "response": {"behavior": "allow", "updatedInput": {}}, "op": command}
    first = b.call("deck.agent.respond", **answer)
    check("respond says rev and ops", {"rev", "ops", "queued"} <= set(first.get("result", {})), first)
    again = b.call("deck.agent.respond", **answer)
    check("the same command again gives the same reply",
          again.get("result", {}).get("rev") == first.get("result", {}).get("rev"), again)
    seen = b.call("deck.agent.op", **command)
    check("deck.agent.op says done", seen.get("result", {}).get("state") == "done", seen)
    lost = {"id": "op-2", "epoch": command["epoch"], "ops": seen["result"]["ops"]}
    check("a command that did not arrive is refused", b.call("deck.agent.op", **lost)["result"]["state"] == "refused")
    late = b.call("deck.agent.send", pane_id=pane, text="late", op=lost)
    check("and does not run when it comes after all", late.get("error", {}).get("code") == "op_refused", late)
    other = b.call("deck.agent.op", id="op-3", epoch="another", ops=0)
    check("another epoch is told", other.get("error", {}).get("code") == "other_epoch", other)
    check("the request closes on the stream", client.until(lambda: not client.agent(pane)["asks"]))
    # (Not one that waits for an answer: it takes no message.)
    for i in range(300):
        b.call("deck.agent.send", pane_id="bench0:p3", text=f"turn {i}")
    done = client.until(lambda: (client.agent("bench0:p3").get("last_reply") or {}).get("id") == "msg-3-300", 20)
    check("the fast client is up to date while the slow one does not read", done, client.agent("bench0:p3"))
    slow.sync()
    ok = slow.until(lambda: slow.records == client.records)
    check("the slow one ends with the same records", ok)
    check("and was not sent every state between", len(slow.items) < 300, len(slow.items))
    slow.line.close()


def restart(b, client):
    client.until(lambda: False, 1)
    client.line.close()
    before = {i: r[1] for (k, i), r in client.records.items() if k == "agent"}
    old = client.head
    b.stop(b.server)
    b.start_server()
    b.wait_for_hosts()
    client.connect().sync()
    check("a new server: another epoch, the same node, reconcile",
          client.head["mode"] == "reconcile" and client.head["epoch"] != old["epoch"]
          and client.head["node_id"] == old["node_id"], client.head)
    after = {i: r[1] for (k, i), r in client.records.items() if k == "agent"}
    check("the records of the agents are the same after the replay", before == after,
          [i for i in before if before[i] != after.get(i)][:5])
    check("so none was sent again", not [i for i in client.items if i[0] == "agent"],
          [i for i in client.items if i[0] == "agent"][:5])


def chat(b, client):
    pane = "bench0:p2"
    line = Lines(b.socket, "deck.agent.chat", {"pane_id": pane})
    head = line.read()[0]
    check("chat: a head", head.get("result", {}).get("pane_id") == pane, head)
    snapshot = line.read()[0]
    check("chat: a snapshot", snapshot["event"] == "deck.chat.snapshot" and not snapshot["data"]["resumed"])
    b.call("deck.agent.send", pane_id=pane, text="hello")
    events = [line.read()[0] for _ in range(3)]
    kinds = [e["data"]["msg"]["type"] for e in events]
    check("chat: the events of a turn", kinds == ["user", "assistant", "result"], kinds)
    seqs = [snapshot["data"]["seq"]] + [e["data"]["seq"] for e in events]
    # (What the chat does not draw has a number too.)
    check("chat: in order", seqs == sorted(set(seqs)), seqs)
    line.close()
    line = Lines(b.socket, "deck.agent.chat",
                 {"pane_id": pane, "epoch": snapshot["data"]["epoch"], "after_seq": seqs[-1]})
    line.read()
    data = line.read()[0]["data"]
    check("chat: goes on where it was", data["resumed"] and data["events"] == [], str(data)[:200])
    line.close()


class Host:
    """One agent's host, step by step."""

    def __init__(self, b, pane, build, started_by=None, epoch=1):
        self.b, self.pane, self.seq = b, pane, 0
        self.params = {"pane_id": pane, "epoch": f"{os.getpid()}-{int(time.time() * 1000) + epoch}",
                       "build": build, "sent_seq": 0, "started_by": started_by, "whole_lines": build != OLDER}
        self.open_events()
        # (The host after it goes on with the conversation.)
        session = f"00000001-{abs(hash(pane)) % 10000:04d}-4000-8000-000000000000"
        self.emit({"type": "deck_host", "state": "running", "session_id": session})
        self.open_inbox()

    def open_events(self):
        self.params["sent_seq"] = self.seq
        self.events = Lines(self.b.socket, "deck.agent.host", self.params)
        self.events.read()

    def open_inbox(self):
        self.inbox = Lines(self.b.socket, "deck.agent.inbox", self.params)
        self.whole = self.inbox.read()[0]["result"].get("whole_lines")

    def emit(self, msg):
        self.seq += 1
        self.events.sock.sendall(json.dumps({"seq": self.seq, "msg": msg}).encode() + b"\n")

    def begin(self, text):
        self.emit({"type": "user", "isReplay": True, "parent_tool_use_id": None,
                   "message": {"role": "user", "content": text}})

    def helper(self):
        """A subagent works and ends in the turn: one more turn may follow, so the result is held."""
        self.emit({"type": "system", "subtype": "task_started", "task_id": "h", "task_type": "local_agent"})
        self.emit({"type": "system", "subtype": "task_notification", "task_id": "h"})

    def fail(self):
        self.emit({"type": "result", "subtype": "success", "is_error": True, "api_error_status": 529,
                   "result": "API Error: 529 overloaded"})

    def end(self, text):
        ident = f"msg-{self.pane}-{self.seq}"
        self.emit({"type": "assistant", "message": {"id": ident, "role": "assistant", "content": [{"type": "text", "text": text}]}})
        self.emit({"type": "result", "subtype": "success", "is_error": False, "result": text})

    def orders(self, seconds, count=None):
        """The orders that come within `seconds`, or the first `count`."""
        out, end = [], time.monotonic() + seconds
        while (count is None or len(out) < count) and (left := end - time.monotonic()) > 0:
            self.inbox.sock.settimeout(left)
            try:
                out.append(self.inbox.read()[0])
            except (TimeoutError, socket.timeout, EOFError):
                break
        return out

    def close(self):
        self.inbox.close()
        self.events.close()


def inboxes(b, build):
    client = Client(b.socket).connect().sync()
    host = Host(b, "check:p1", build)
    check("the server says that it knows of whole lines", host.whole is True, host.whole)
    texts = ["b" * 600_000, "one", "two", "three"]
    # Nobody reads: the first is cut off in the middle, the others wait.
    for text in texts:
        b.call("deck.agent.send", pane_id=host.pane, text=text)
    time.sleep(0.5)
    host.inbox.close()
    time.sleep(1)
    host.open_inbox()
    got = [o.get("text") for o in host.orders(8, 4)] + [o.get("text") for o in host.orders(1)]
    check("what a broken inbox had not sent comes once, in order", got == texts, [(t or "")[:9] for t in got])

    # An answer that was written, but not read before both connections broke.
    host.emit({"type": "control_request", "request_id": "lost",
               "request": {"subtype": "can_use_tool", "tool_name": "Bash", "tool_use_id": "t", "input": {"command": "echo"}}})
    asks = lambda: [a["request_id"] for a in (client.agent(host.pane) or {"asks": []})["asks"]]
    check("a request is shown", client.until(lambda: asks() == ["lost"]), asks())
    b.call("deck.agent.respond", pane_id=host.pane, request_id="lost", response={"behavior": "deny", "message": ""})
    check("and closed with its answer", client.until(lambda: asks() == []), asks())
    host.close()
    time.sleep(1)
    host.open_events()
    host.open_inbox()
    check("it comes back when the host has not got the answer", client.until(lambda: asks() == ["lost"]), asks())
    host.close()

    busy = Host(b, "check:p4", OLDER)
    busy.begin("a turn")
    b.call("deck.agent.send", pane_id=busy.pane, text="during")
    got = [o.get("text") for o in busy.orders(5, 1)]
    check("an older host gets a message during a turn", got == ["during"], got)
    busy.end("done")
    got = busy.orders(7)
    check("and is not asked to upgrade before claude took it", got == [], got)
    busy.begin("during")
    got = busy.orders(5)
    check("nor while that turn runs", got == [], got)
    busy.end("done too")
    got = [o["op"] for o in busy.orders(10, 1)]
    check("but then", got == ["upgrade"], got)
    busy.close()
    after = Host(b, busy.pane, build, epoch=2)
    got = after.orders(3)
    check("the message is not sent twice", got == [], got)
    after.close()

    old = Host(b, "check:p2", OLDER)
    asked = old.orders(10, 1)
    check("an idle host of another build is asked to upgrade", [o["op"] for o in asked] == ["upgrade"], asked)
    b.call("deck.agent.send", pane_id=old.pane, text="kept")
    check("an order waits for the host that comes after it", old.orders(1) == [])
    old.close()
    new = Host(b, old.pane, build, epoch=2)
    got = [o.get("text") for o in new.orders(8, 1)]
    check("and that one gets it", got == ["kept"], got)
    new.close()

    stays = Host(b, "check:p3", OLDER)
    stays.orders(10, 1)
    b.call("deck.agent.send", pane_id=stays.pane, text="soon")
    got = [o.get("text") for o in stays.orders(6, 1)]
    check("a host that cannot upgrade gets its orders soon", got == ["soon"], got)
    stays.close()

    none = b.call("deck.agent.chat", pane_id="check:none")
    check("chat: a pane without an agent is told", none.get("error", {}).get("code") == "agent_not_found", none)
    listed = {a["pane_id"] for a in b.call("deck.agent.list")["result"]["agents"]}
    check("and leaves nothing behind", "check:none" not in listed)


def missing_echo(b, build):
    # One whose echo never comes: two minutes of rest are enough.
    never = Host(b, "check:p5", OLDER)
    never.begin("a turn")
    b.call("deck.agent.send", pane_id=never.pane, text="/never echoed")
    never.orders(5, 1)
    never.end("done")
    got = [o["op"] for o in never.orders(140, 1)]
    check("a missing echo does not hold the upgrade for ever", got == ["upgrade"], got)
    never.close()


def restarted(b, build):
    """A real host whose `claude` is started again, or ends, while messages wait."""
    pane = "check:real"
    b.start_agent(pane)

    def wait(test, seconds=20):
        end = time.monotonic() + seconds
        while not test() and time.monotonic() < end:
            time.sleep(0.1)
        return test()

    def send(*texts):
        for text in texts:
            b.call("deck.agent.send", pane_id=pane, text=text)

    def agent():
        return next((a for a in b.call("deck.agent.list")["result"]["agents"] if a["pane_id"] == pane), None)

    texts = lambda: [t for _, t, _ in b.takes()]
    pid = lambda: b.takes()[-1][0]
    main = lambda on: b.call("deck.agent.main", pane_id=pane, on=on)
    check("a real host links", wait(agent))
    # Its first claude ends after it made the session, before it took anything.
    send("crash early")
    check("a session that was only begun is resumed", wait(lambda: texts() == ["crash early"]), b.takes())
    time.sleep(2)
    send("a slow one")
    check("its claude takes a message", wait(lambda: texts()[1:] == ["a slow one"]), texts())
    # The turn is silent for 5 s; then a message is taken at once.
    send("queued", "queued too")
    main(True)
    want = ["crash early", "a slow one", "queued", "queued too"]
    wait(lambda: len(texts()) >= 4)
    time.sleep(3)
    check("a restart waits until every message is taken, once and in order", texts() == want, b.takes())
    check("by the claude that had them", len({p for p, _, _ in b.takes()[1:]}) == 1, b.takes())

    first = pid()
    send("crash", "after it", "and more")
    want += ["crash", "after it", "and more"]
    wait(lambda: len(texts()) >= 7)
    time.sleep(3)
    check("what a claude that ended had not taken goes to the next, once", texts() == want, b.takes())
    check("which is another one", pid() != first, b.takes())
    check("no uuid is taken twice", len({i for _, _, i in b.takes()}) == len(want) and None not in {i for _, _, i in b.takes()},
          b.takes())

    time.sleep(2)
    last = pid()
    send("blocked")
    want.append("blocked")
    wait(lambda: texts() == want)
    main(False)
    time.sleep(6)
    send("then")
    want.append("then")
    check("a message that a hook blocked does not hold the restart", wait(lambda: texts() == want) and pid() != last,
          b.takes())

    # An older claude: its echo has a uuid of its own.
    b.set_claude("older", True)
    main(True)
    time.sleep(6)
    send("a slow one again", "queued again")
    main(False)
    want += ["a slow one again", "queued again"]
    wait(lambda: texts() == want)
    time.sleep(8)
    send("at last")
    want.append("at last")
    check("a claude that names no message gets each once too", wait(lambda: texts() == want), b.takes())
    b.set_claude("older", False)

    # A worker reports while the claude of its owner does not start.
    b.set_claude("down", True)
    main(True)
    wait(lambda: (agent() or {}).get("status") == "idle")
    worker = Host(b, "check:reporter", build, started_by=pane)
    time.sleep(6)
    worker.begin("the work")
    worker.end("done")
    # (A signal that is not acknowledged was once sent again each minute.)
    time.sleep(140)
    check("nothing is taken while claude is down", texts() == want, b.takes())
    b.set_claude("down", False)
    signals = lambda: [t for t in texts()[len(want):] if t.startswith("[deck:worker-events]")]
    check("then the signal comes", wait(lambda: signals(), 45), b.takes())
    time.sleep(5)
    check("once", len(signals()) == 1, b.takes())
    worker.close()
    b.stop(b.agent)

    # A chat whose first message a hook blocked.
    pane = "check:fresh"
    b.start_agent(pane)
    wait(agent)
    want = texts() + ["blocked"]
    send("blocked")
    wait(lambda: texts() == want)
    main(True)
    time.sleep(6)
    send("after all")
    want.append("after all")
    check("a chat whose first message was blocked starts again", wait(lambda: texts() == want), b.takes())
    b.stop(b.agent)


def interrupted(b, build):
    """An interrupt right after a message, before `claude` has begun with it."""
    pane = "check:interrupted"
    b.start_agent(pane)

    def wait(test, seconds=20):
        end = time.monotonic() + seconds
        while not test() and time.monotonic() < end:
            time.sleep(0.05)
        return test()

    def cut():
        path = os.path.join(b.claude, "cut.jsonl")
        return [json.loads(line) for line in open(path)] if os.path.exists(path) else []

    send = lambda text: b.call("deck.agent.send", pane_id=pane, text=text)
    stop = lambda: b.call("deck.agent.interrupt", pane_id=pane)
    texts = lambda: [t for _, t, _ in b.takes()]
    agent = lambda: next((a for a in b.call("deck.agent.list")["result"]["agents"] if a["pane_id"] == pane), {})
    idle = lambda: agent().get("status") == "idle"
    check("a real host links", wait(agent))
    send("hello")
    wait(lambda: texts() == ["hello"] and idle())
    time.sleep(1)
    want = []
    for n in range(5):
        want.append(f"slow {n}")
        send(want[-1])
        stop()
        # (The turn is over for its host too: an interrupt while one runs is for that one, not for what waits.)
        wait(lambda: cut() == want and idle(), 4)
    check("a message is stopped by an interrupt right after it", cut() == want, cut())
    # Its claude is started again meanwhile.
    b.set_claude("down", True)
    b.call("deck.agent.main", pane_id=pane, on=True)
    time.sleep(6)
    send("slow, while claude is down")
    stop()
    send("then")
    b.set_claude("down", False)
    want.append("slow, while claude is down")
    check("also when the next claude is given it", wait(lambda: cut() == want, 45), cut())
    check("and what was sent after the interrupt runs", wait(lambda: texts()[-1] == "then"), texts())
    time.sleep(1)
    check("to its end", cut() == want, cut())
    b.stop(b.agent)


def owed(b, build):
    """What the server still owes when a host is replaced."""
    owner = Host(b, "check:owner", build)
    held, failed_turn = Host(b, "check:held", OLDER, started_by=owner.pane), Host(b, "check:failed", OLDER)
    for host in (held, failed_turn):
        host.begin("the work")
    # (Nothing is told right after a host connected.)
    time.sleep(6)
    held.helper()
    held.end("done")
    failed_turn.fail()
    crashed = Host(b, "check:crashed", build)
    crashed.begin("the work")
    crashed.fail()
    time.sleep(1)
    crashed.close()
    crashed = Host(b, crashed.pane, build, epoch=2)

    got = [o["op"] for o in held.orders(30, 1)]
    check("a host with a held result is asked to upgrade", got == ["upgrade"], got)
    told = owner.orders(0.5, 1)
    check("after its owner heard of it", len(told) == 1 and held.pane in told[0].get("text", ""), told)
    if told:
        owner.begin(told[0]["text"])
        owner.end("seen")
    held.close()
    held = Host(b, held.pane, build, epoch=2)
    b.call("deck.agent.send", pane_id=held.pane, text="more", **{"from": "agent", "sender": owner.pane})
    held.orders(5, 1)
    held.begin("more")
    held.helper()
    held.end("more is done")
    time.sleep(0.5)
    held.close()
    held = Host(b, held.pane, build, epoch=3)
    told = owner.orders(20, 1)
    check("a held result outlives a host that crashed", len(told) == 1 and held.pane in told[0].get("text", ""), told)

    got = [o.get("text", o["op"]) for o in failed_turn.orders(40, 1)]
    check("a failed turn is tried again before the upgrade", got == ["continue"], got)
    got = [o.get("text", o["op"]) for o in crashed.orders(20, 1)]
    check("and by the host after one that crashed", got == ["continue"], got)
    for host in (held, failed_turn, crashed, owner):
        host.close()


def handed_over(b, build):
    """A second host is started for a pane whose first one still has messages."""
    pane = "check:twice"

    def wait(test, seconds=20):
        end = time.monotonic() + seconds
        while not test() and time.monotonic() < end:
            time.sleep(0.1)
        return test()

    def agent():
        return next((a for a in b.call("deck.agent.list")["result"]["agents"] if a["pane_id"] == pane), None)

    texts = lambda: [t for _, t, _ in b.takes()]
    b.start_agent(pane)
    first = b.agent
    wait(agent)
    b.call("deck.agent.send", pane_id=pane, text="hello")
    wait(lambda: texts() == ["hello"])
    time.sleep(1)
    b.set_claude("down", True)
    b.call("deck.agent.main", pane_id=pane, on=True)
    time.sleep(6)
    for text in ("kept", "kept too"):
        b.call("deck.agent.send", pane_id=pane, text=text)
    time.sleep(1)
    b.start_agent(pane, "--resume", agent()["session_id"])
    check("the first host ends", wait(lambda: first.poll() is not None))
    b.set_claude("down", False)
    want = ["hello", "kept", "kept too"]
    wait(lambda: len(texts()) >= 3, 40)
    time.sleep(3)
    check("the second one gives claude what was left, once and in order", texts() == want, b.takes())
    left = [f for f in os.listdir(os.path.dirname(b.socket)) if ".left-" in f]
    check("and leaves no file", left == [], left)
    b.stop(b.agent)


def workers(b, build):
    """A worker's result is held while a session it started works."""
    owner = Host(b, "check:owner", build)
    worker = Host(b, "check:worker", build, started_by=owner.pane)
    child = Host(b, "check:child", build, started_by=worker.pane)
    # (Nothing is told right after a host connected.)
    time.sleep(6)
    child.begin("a part of it")
    # (Each host has a connection of its own: nothing orders them.)
    status = lambda: {a["pane_id"]: a["status"] for a in b.call("deck.agent.list")["result"]["agents"]}
    end = time.monotonic() + 30
    while status().get(child.pane) != "working" and time.monotonic() < end:
        time.sleep(0.05)
    worker.begin("the work")
    worker.end("so far")
    got = owner.orders(4)
    check("a result is held while a session of the worker works", got == [], got)
    child.end("the part")
    told = worker.orders(15, 1)
    check("the worker is told when that one ends", len(told) == 1 and told[0]["op"] == "send", told)
    if told:
        worker.begin(told[0]["text"])
        worker.end("all of it")
    got = owner.orders(15, 1)
    check("then its owner hears of the result", len(got) == 1 and got[0]["op"] == "send", got)
    for host in (child, worker, owner):
        host.close()


def tree(b, client):
    made = b.call("workspace.create", cwd=b.work, focus=True)
    check("a workspace is made", "result" in made, made)
    check("its workspace, tab and pane come",
          client.until(lambda: all(client.of(k) for k in ("workspace", "tab", "pane"))), client.of("pane"))
    space = next(iter(client.of("workspace")))
    b.call("tab.create", workspace_id=space, focus=True)
    check("a second tab comes, and is focused",
          client.until(lambda: len(client.of("tab")) == 2
                       and client.of("focus")["focus"]["tab"] == max(client.of("tab"), key=lambda t: client.of("tab")[t]["pos"])),
          client.of("focus"))
    tabs = client.of("tab")
    check("tabs have places", sorted(t["pos"] for t in tabs.values()) == [0, 1], tabs)
    # Closed while nobody is subscribed.
    client.line.close()
    time.sleep(1.5)
    gone = next(iter(tabs))
    b.call("tab.close", tab_id=gone)
    client.connect().sync()
    check("a tab closed while nobody was subscribed is gone at live",
          gone not in client.of("tab") and len(client.of("pane")) == 1, client.of("tab"))


def threads_end(b):
    before = threads(b.server.pid)
    more = [Client(b.socket).connect() for _ in range(10)]
    for c in more:
        c.line.close()
    time.sleep(3)
    check("threads of streams end with their clients", threads(b.server.pid) <= before + 1,
          (before, threads(b.server.pid)))


def ends(b):
    stats = json.load(open(b.stats))
    check("the numbers for the bench are written", {"registry", "node", "streams", "queued_bytes"} <= set(stats), stats)
    begun = time.monotonic()
    b.server.terminate()
    b.server.wait(15)
    check("the server stops with a stream open", time.monotonic() - begun < 10)


def fates(b, build):
    """What the server says became of a message, by the uuid a client gave it."""
    pane = "check:fates"
    b.start_agent(pane)
    ids = {n: f"00000000-0000-4000-8000-{i:012d}" for i, n in enumerate(("told", "blocked", "stopped", "slow", "next", "never"))}
    send = lambda name, text: b.call("deck.agent.send", pane_id=pane, text=text, uuid=ids[name])
    fate = lambda name: b.call("deck.agent.op", pane_id=pane, uuid=ids[name]).get("result")

    def wait(name, state, written, seconds=20):
        end = time.monotonic() + seconds
        want = {"state": state, "written": written}
        while fate(name) != want and time.monotonic() < end:
            time.sleep(0.05)
        return fate(name) == want

    linked = lambda: any(a["pane_id"] == pane for a in b.call("deck.agent.list")["result"]["agents"])

    def link():
        end = time.monotonic() + 30
        while not linked() and time.monotonic() < end:
            time.sleep(0.1)
        time.sleep(1)

    link()
    send("told", "hello")
    check("a message that was taken is written", wait("told", "taken", True), fate("told"))
    check("under the uuid it was sent with", [i for _, _, i in b.takes()] == [ids["told"]], b.takes())
    send("blocked", "blocked")
    check("one that a hook blocked was passed over", wait("blocked", "passed", False), fate("blocked"))
    send("stopped", "interrupted")
    check("one that was interrupted before its echo too", wait("stopped", "passed", False), fate("stopped"))
    send("slow", "a slow one")
    wait("slow", "taken", True)
    send("next", "queued")
    check("one that waits for the turn is with claude", wait("next", "begun", False, 4), fate("next"))
    check("and is taken after it", wait("next", "taken", True), fate("next"))
    check("one that never came is not known", fate("never") == {"state": "unknown", "written": False}, fate("never"))
    # (Its host leaves with the server; a pane that is restored starts the next
    # one with the same conversation.)
    session = next(a for a in b.call("deck.agent.list")["result"]["agents"] if a["pane_id"] == pane)["session_id"]
    b.stop(b.server)
    b.start_server()
    b.start_agent(pane, "--resume", session)
    link()
    check("a new server finds it in the conversation", (fate("told") or {}).get("written") is True, fate("told"))
    old = Host(b, "check:older", OLDER)
    old.begin("a turn")
    pane = old.pane
    send("never", "hello")
    got = b.call("deck.agent.op", pane_id=pane, uuid=ids["never"])
    check("a host of an older build cannot say", got.get("error", {}).get("code") == "host_older", got)
    old.close()


def killed(b, build):
    """A pane whose server is killed comes back as it was set in the chat."""
    pane = b.call("workspace.create", cwd=b.work, focus=True, label="check")["result"]["root_pane"]["pane_id"]
    saved = os.path.join(os.path.dirname(b.socket), "session.json")

    def wait(test, seconds=30):
        end = time.monotonic() + seconds
        while not test() and time.monotonic() < end:
            time.sleep(0.1)
        return test()

    def began():
        path = os.path.join(b.claude, "began.jsonl")
        return [json.loads(line) for line in open(path)] if os.path.exists(path) else []

    def has(args, *pair):
        return any(tuple(two) == pair for two in zip(args, args[1:]))

    wait(began)
    b.call("deck.agent.send", pane_id=pane, text="hello")
    wait(b.takes)
    time.sleep(1)
    b.call("deck.agent.set", pane_id=pane, permission_mode="plan", model="bench[1m]")
    kept = lambda: os.path.exists(saved) and all(f'"{a}"' in open(saved).read() for a in ("plan", "bench[1m]"))
    check("the saved session has the model and the mode", wait(kept))
    before = len(began())
    b.server.kill()
    b.server.wait()
    b.start_server()
    wait(lambda: len(began()) > before)
    last = began()[-1]
    check("its claude is started again", len(began()) > before and "--resume" in last, last[:20])
    check("with both", has(last, "--permission-mode", "plan") and has(last, "--model", "bench[1m]"), last)


def stream(b, build):
    b.start_hosts(build)
    b.wait_for_hosts()
    client = Client(b.socket).connect().sync()
    agents_and_requests(b, client)
    restart(b, client)
    chat(b, client)
    # (Before the tree: a pane that closes makes the server forget the made-up ones.)
    threads_end(b)
    tree(b, client)
    ends(b)


def update(b, build):
    """A live update that fails when the new server has the panes, then one that does not."""
    b.start_hosts(build)
    b.wait_for_hosts()
    client = Client(b.socket).connect().sync()

    def works(name, pane):
        """An order gets to the host of a pane, and its events to the node's stream."""
        said = (client.agent(pane) or {}).get("last_reply")
        b.call("deck.agent.send", pane_id=pane, text="still there?")
        check(name, client.until(lambda: (client.agent(pane) or {}).get("last_reply") != said, 15), client.agent(pane))

    def serves():
        with socket.socket(socket.AF_UNIX) as s:
            s.connect(b.socket)
            return struct.unpack("3i", s.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))[0]

    def live(exe):
        line = Lines(b.socket, "server.live_handoff", {"import_exe": exe}, 90)
        try:
            return line.read()[0]
        except EOFError:
            return {}
        finally:
            line.close()

    works("before the update", "bench0:p3")
    server = os.path.join(b.bin, "deck-server")
    fails = os.path.join(b.work, "fails")
    with open(fails, "w") as f:
        f.write(f'#!/bin/sh\nHERDR_TEST_HANDOFF_IMPORT_FAIL=after_restored exec {server} "$@"\n')
    os.chmod(fails, 0o755)
    said = live(fails)
    check("a new server that never is ready is refused", "ready" in str(said.get("error")), said)
    check("the old one goes on", serves() == b.server.pid, serves())
    client.connect().sync()
    works("its hosts too", "bench0:p4")
    b.stop(b.hosts)
    b.start_hosts(build)
    time.sleep(2)
    works("and hosts that come new", "bench0:p5")

    client.line.close()
    said = live(server)
    new = None
    for _ in range(200):
        try:
            new = serves()
        except OSError:
            pass
        if new not in (None, b.server.pid):
            break
        time.sleep(0.1)
    try:
        check("the next update brings another server", new not in (None, b.server.pid), (said, new))
        b.wait_for_hosts()
        client.connect().sync()
        works("which has the hosts", "bench0:p6")
        check("the old one ended", b.server.wait(20) == 0, b.server.returncode)
    finally:
        if new not in (None, b.server.pid):
            os.killpg(os.getpgid(new), signal.SIGKILL)


def full_disk(b, build):
    """The disk of the server's own folder is full for a while (a small tmpfs, so only as root)."""
    b.stop(b.server)
    folder = os.path.dirname(b.socket)
    subprocess.check_call(["mount", "-t", "tmpfs", "-o", "size=8m", "tmpfs", folder])
    try:
        b.start_server()
        pane = "check:disk"
        b.start_agent(pane)
        saved, filler = os.path.join(folder, "session.json"), os.path.join(folder, "filler")

        def wait(test, seconds=30):
            end = time.monotonic() + seconds
            while not test() and time.monotonic() < end:
                time.sleep(0.1)
            return test()

        has = lambda label: os.path.exists(saved) and f'"{label}"' in open(saved).read()
        make = lambda label: b.call("workspace.create", cwd=b.work, focus=True, label=label)
        texts = lambda: [t for _, t, _ in b.takes()]
        make("before")
        check("a session is saved", wait(lambda: has("before")))
        wait(lambda: any(a["pane_id"] == pane for a in b.call("deck.agent.list")["result"]["agents"]))
        time.sleep(1)
        with open(filler, "wb", buffering=0) as f:
            try:
                while f.write(b"x" * 4096):
                    pass
            except OSError:
                pass
        check("the disk is full", os.statvfs(folder).f_bavail == 0, os.statvfs(folder).f_bavail)
        make("while full")
        time.sleep(4)
        check("then a change is not saved, and what was saved stays whole",
              has("before") and not has("while full") and json.load(open(saved)))
        b.call("deck.agent.send", pane_id=pane, text="on a full disk")
        check("messages still go to claude", wait(lambda: texts() == ["on a full disk"]), texts())
        os.remove(filler)
        freed = time.monotonic()
        check("with room again it is saved without another change", wait(lambda: has("while full"), 70))
        print(f"     {time.monotonic() - freed:.1f} s after there was room", flush=True)
        b.server.kill()
        b.server.wait()
        b.start_server()
        spaces = lambda: {w.get("label") for w in b.call("workspace.list")["result"]["workspaces"]}
        check("and is there after a kill", wait(lambda: {"before", "while full"} <= spaces()), spaces())
        check("the message was taken once", texts().count("on a full disk") == 1, texts())
    finally:
        b.stop(b.agent)
        b.stop(b.server)
        subprocess.call(["umount", "-l", folder])


CASES = {f.__name__: f for f in (stream, inboxes, missing_echo, restarted, interrupted, owed, handed_over, workers, fates, killed, update)}
if os.geteuid() == 0:
    CASES["full_disk"] = full_disk


def main():
    if len(sys.argv) == 2:
        runs = [subprocess.Popen([sys.executable, __file__, sys.argv[1], name], stdout=subprocess.PIPE,
                                 stderr=subprocess.STDOUT, text=True) for name in CASES]
        for name, run in zip(CASES, runs):
            print(f"--- {name}\n" + run.communicate()[0], end="", flush=True)
        raise SystemExit(any(run.returncode for run in runs))
    if len(sys.argv) != 3 or sys.argv[2] not in CASES:
        raise SystemExit(__doc__)
    b = Bench(sys.argv[1])
    try:
        b.start_server()
        CASES[sys.argv[2]](b, os.environ.get("BUILD", "bench-base"))
    finally:
        b.close()
    raise SystemExit(1 if failed else 0)


if __name__ == "__main__":
    main()
