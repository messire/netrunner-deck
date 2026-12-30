#!/usr/bin/env python3
"""The first update of an older deck-server (#160), with two real binaries.

  first_update.py OLD NEW [case]

OLD: a build from before ADR 0017, for example of 1e8acd6 (v0.26.0-preview.16).
Build both in the same profile, with HERDR_BUILD_COMMIT=old and =new: without a
commit a server does not update itself. Starts isolated servers with the made-up
`claude` of check.py, stops all of them, and writes only below a temporary
folder. Linux; no Claude, no network. Exit code 1 when a check failed.

Each message has an id in its text. In the end each of them was taken by a
`claude` exactly once, or it still waits at the old server, which goes on.

On Linux a server hands its panes over alive, on Windows it stops. The cases
`stops_*` stand for Windows: `ping` of the old server is answered by a relay
that says so, as a Windows server does, and everything else is the old server's
own answer. What only Windows has (named pipes, the installer) is not shown.
"""
import hashlib
import json
import os
import shutil
import signal
import socket
import struct
import subprocess
import sys
import threading
import time

import check as base
from check import Bench, Lines, check

# Beside what check.py's does: "hold ..." asks before it goes on, "long ..." is a
# turn that ends when its folder has the file `end`.
CLAUDE = r"""#!/usr/bin/python3
import json, os, queue, sys, threading, time
HERE = os.environ["CHECK_CLAUDE"]
option = lambda name: sys.argv[sys.argv.index(name) + 1] if name in sys.argv else None
session = option("--session-id") or option("--resume")
folder = os.path.join(os.environ["HOME"], ".claude", "projects", "-check")
file = os.path.join(folder, session + ".jsonl")
lock, todo, answers = threading.Lock(), queue.Queue(), queue.Queue()
def say(**msg):
    with lock:
        print(json.dumps(msg), flush=True)
def note(name, *what):
    with open(os.path.join(HERE, name), "a") as f:
        f.write(json.dumps([os.getpid(), *what]) + "\n")
def read():
    for line in sys.stdin:
        msg = json.loads(line)
        if msg["type"] == "control_request":
            say(type="control_response",
                response={"subtype": "success", "request_id": msg["request_id"], "response": {}})
        elif msg["type"] == "control_response":
            answers.put(msg["response"]["request_id"])
        elif msg["type"] == "user":
            todo.put(msg)
    os._exit(0)
threading.Thread(target=read, daemon=True).start()
n = 0
while True:
    msg = todo.get()
    n += 1
    text = msg["message"]["content"]
    text = text if isinstance(text, str) else "".join(p.get("text", "") for p in text)
    say(type="system", subtype="init", session_id=session, model="bench-model", permissionMode="default")
    say(type="user", isReplay=True, parent_tool_use_id=None, message=msg["message"], uuid=msg.get("uuid") or f"u{os.getpid()}-{n}")
    os.makedirs(folder, exist_ok=True)
    with open(file, "a") as f:
        f.write(json.dumps({"type": "user", "uuid": msg.get("uuid"), "message": msg["message"]}) + "\n")
    note("taken.jsonl", text, msg.get("uuid"))
    if text.startswith("hold"):
        request = f"ask-{os.getpid()}-{n}"
        say(type="control_request", request_id=request,
            request={"subtype": "can_use_tool", "tool_name": "Bash", "tool_use_id": "t", "input": {"command": "echo"}})
        while answers.get() != request:
            pass
        note("answered.jsonl", text)
    while text.startswith("long") and not os.path.exists(os.path.join(HERE, "end")):
        time.sleep(0.05)
    say(type="assistant", session_id=session, parent_tool_use_id=None,
        message={"id": f"m{os.getpid()}-{n}", "role": "assistant", "content": [{"type": "text", "text": "done: " + text}]})
    say(type="result", subtype="success", is_error=False, session_id=session, result="done: " + text)
    note("done.jsonl", text)
"""


def wait(test, seconds=30):
    end = time.monotonic() + seconds
    while not test() and time.monotonic() < end:
        time.sleep(0.05)
    return test()


class Node(Bench):
    """An old server that is offered the new build, and its chats."""

    def __init__(self, old, new):
        super().__init__(old)
        with open(os.path.join(self.bin, "claude"), "w") as f:
            f.write(CLAUDE)
        self.exe = os.path.join(self.bin, "deck-server")
        self.new = os.path.join(self.work, "new-deck-server")
        shutil.copy(new, self.new)
        self.channel = os.path.join(self.work, "channel")
        os.makedirs(self.channel)
        self.publish(self.new, "new")
        for name in ("deck-server", "deck-server-dev"):
            folder = os.path.join(self.work, "config", name)
            os.makedirs(folder)
            with open(os.path.join(folder, "update.json"), "w") as f:
                json.dump({"source": self.channel}, f)
        self.messages, self.last = [], None

    def publish(self, binary, commit, broken=False):
        name = "build-" + commit
        shutil.copy(binary, os.path.join(self.channel, name))
        sha = hashlib.sha256(open(binary, "rb").read()).hexdigest()
        with open(os.path.join(self.channel, "deck-server.json"), "w") as f:
            json.dump({"commit": commit, "version": "9.9.9", "bot_contract": 2,
                       "assets": {os.uname().machine: {"name": name, "sha256": "0" * 64 if broken else sha}}}, f)

    def pane(self, label):
        made = self.call("workspace.create", cwd=self.work, focus=True, label=label)
        pane = made["result"]["root_pane"]["pane_id"]
        wait(lambda: self.agent_of(pane).get("connected"))
        return pane

    def agent_of(self, pane):
        agents = self.call("deck.agent.list")["result"]["agents"]
        return next((a for a in agents if a["pane_id"] == pane), {})

    def send(self, pane, text):
        """Gives a message with an id of its own; says whether the server took it."""
        said = self.call("deck.agent.send", pane_id=pane, text=text)
        if "result" in said:
            self.messages.append(text)
        return "result" in said

    def lines(self, name):
        try:
            return [json.loads(line) for line in open(os.path.join(self.claude, name))]
        except FileNotFoundError:
            return []

    def times(self, text, name="taken.jsonl"):
        return sum(line[1] == text for line in self.lines(name))

    def info(self):
        return self.call("deck.server.info")["result"]

    def update(self, *args, relay=None):
        """`deck-server update` of the new build, as somebody types it on the node."""
        env = {**self.env, **({"XDG_CONFIG_HOME": relay.config} if relay else {})}
        run = subprocess.run([self.new, "update", *args], cwd=self.work, env=env, capture_output=True, text=True, timeout=300)
        self.last = run.stdout + run.stderr
        return run.returncode

    def serves(self):
        with socket.socket(socket.AF_UNIX) as s:
            s.connect(self.socket)
            return struct.unpack("3i", s.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))[0]

    def end(self):
        open(os.path.join(self.claude, "end"), "w").close()

    def each_once(self):
        """Every message that a server took: by which text, and how often."""
        wait(lambda: all(self.times(m) for m in self.messages))
        # (A second time would come with the next host, which the new server starts at rest.)
        time.sleep(8)
        return {m: self.times(m) for m in self.messages if self.times(m) != 1}

    def close(self):
        try:
            now = self.serves()
        except OSError:
            now = None
        if now not in (None, self.server and self.server.pid):
            # The server that took over is no child of this process.
            os.kill(now, signal.SIGTERM)
            wait(lambda: not os.path.exists(f"/proc/{now}"), 90)
            if os.path.exists(f"/proc/{now}"):
                os.kill(now, signal.SIGKILL)
        super().close()
        # What still runs from this folder was started by these servers.
        for pid in filter(str.isdigit, os.listdir("/proc")):
            try:
                if self.work.encode() in open(f"/proc/{pid}/environ", "rb").read():
                    os.kill(int(pid), signal.SIGKILL)
            except OSError:
                pass


class Relay:
    """The old server as a Windows one would answer: it has no live handover.

    `silent`: a method that gets no reply, `cut`: one whose connection ends without
    any. `on`: called when a method comes."""

    def __init__(self, node, silent=None, cut=None, on=None):
        self.node, self.silent, self.cut, self.on, self.asked = node, silent, cut, on or {}, []
        self.config = os.path.join(node.work, "relay")
        folder = os.path.join(self.config, os.path.basename(os.path.dirname(node.socket)))
        os.makedirs(folder)
        self.listener = socket.socket(socket.AF_UNIX)
        self.listener.bind(os.path.join(folder, "herdr.sock"))
        self.listener.listen(16)
        threading.Thread(target=self.serve, daemon=True).start()

    def serve(self):
        while True:
            try:
                peer, _ = self.listener.accept()
            except OSError:
                return
            threading.Thread(target=self.answer, args=(peer,), daemon=True).start()

    def answer(self, peer):
        line = peer.makefile("r").readline()
        if not line:
            return peer.close()
        asked = json.loads(line)
        method = asked["method"]
        self.asked.append(method)
        if method == self.silent:
            time.sleep(60)
        if method in (self.silent, self.cut):
            return peer.close()
        server = Lines(self.node.socket, method, asked.get("params", {}))
        reply, _ = server.read()
        server.close()
        if method == "ping":
            reply["result"]["capabilities"]["live_handoff"] = False
        if method in self.on:
            self.on[method]()
        peer.sendall(json.dumps(reply).encode() + b"\n")
        peer.close()

    def close(self):
        self.listener.close()
        shutil.rmtree(self.config)


def busy(n):
    """A chat with a running turn and messages behind it, one that asks, one at rest."""
    run, hold, rest = n.pane("run"), n.pane("hold"), n.pane("rest")
    n.send(rest, "M1 hello")
    n.send(run, "long M2")
    wait(lambda: n.times("long M2"))
    n.send(run, "M3 waits")
    n.send(run, "M4 waits too")
    n.send(hold, "hold M5")
    wait(lambda: n.agent_of(hold).get("open_requests"))
    n.send(hold, "M6 waits behind the question")
    wait(lambda: n.times("M1 hello") and n.agent_of(rest).get("status") == "idle")
    check("the old server has a running turn, an open question and a chat at rest",
          [n.agent_of(p).get("status") for p in (run, hold, rest)] == ["working", "blocked", "idle"],
          [n.agent_of(p) for p in (run, hold, rest)])
    return run, hold, rest


def finish(n, hold):
    """Lets the turn end and answers the question; every message then went once."""
    n.end()
    asks = wait(lambda: n.agent_of(hold).get("open_requests"))
    check("the question is still open", asks and len(asks) == 1, n.agent_of(hold))
    said = n.call("deck.agent.respond", pane_id=hold, request_id=(asks or ["-"])[0],
                  response={"behavior": "allow", "updatedInput": {}})
    check("its answer is taken", "result" in said, said)
    wrong = n.each_once()
    check(f"each of the {len(n.messages)} messages was taken once", wrong == {}, wrong)
    check("the question was answered once", n.times("hold M5", "answered.jsonl") == 1, n.lines("answered.jsonl"))
    check("the turn that ran came to its end, once", n.times("long M2", "done.jsonl") == 1, n.lines("done.jsonl"))


def handed_over(n):
    return n.info()["commit"] == "new" and n.serves() != n.server.pid


def live_busy(n):
    """Hosts that stay: a queue, a question and a running turn live through the update."""
    _, hold, _ = busy(n)
    check("the update goes through", n.update() == 0, n.last)
    check("another server answers, of the new build", handed_over(n), n.info())
    finish(n, hold)


def live_storm(n):
    """Messages that come while the server looks, installs and hands over."""
    panes = [n.pane(f"p{i}") for i in range(3)]
    stop, refused = threading.Event(), []

    def write(pane, i):
        k = 0
        while not stop.is_set():
            k += 1
            text = f"S{i}-{k}"
            try:
                said = n.call("deck.agent.send", pane_id=pane, text=text)
                # (Said by an error or by a broken connection: whoever wrote it knows.)
                n.messages.append(text) if "result" in said else refused.append(text)
            except (OSError, EOFError):
                refused.append(text)
            time.sleep(0.02)

    writers = [threading.Thread(target=write, args=(p, i)) for i, p in enumerate(panes)]
    for w in writers:
        w.start()
    time.sleep(1)
    code = n.update()
    time.sleep(2)
    stop.set()
    for w in writers:
        w.join()
    check("the update goes through", code == 0 and handed_over(n), n.last)
    wait(lambda: all(n.times(m) for m in n.messages), 60)
    wrong = n.each_once()
    check(f"each of the {len(n.messages)} messages that a server took was taken once", wrong == {}, wrong)
    twice = [m for m in refused if n.times(m) > 1]
    check(f"none of the {len(refused)} refused ones came twice", twice == [], twice)


def live_idle(n):
    """A server at rest is updated."""
    pane = n.pane("rest")
    n.send(pane, "M1 before")
    wait(lambda: n.times("M1 before", "done.jsonl"))
    check("the look says yes", n.update("--check") == 0, n.last)
    check("the update goes through", n.update() == 0 and handed_over(n), n.last)
    wait(lambda: n.agent_of(pane).get("connected"))
    n.send(pane, "M2 after")
    wrong = n.each_once()
    check("a message before and one after it went once", wrong == {}, wrong)


def fails(n):
    """Updates that fail change nothing for the chats, and the next try goes through."""
    _, hold, _ = busy(n)
    n.publish(n.new, "new", broken=True)
    check("a build with a wrong checksum is refused", n.update() != 0 and "checksum" in n.last, n.last)
    check("the old server goes on", n.serves() == n.server.pid and n.info()["commit"] == "old", n.info())
    bad = os.path.join(n.work, "bad")
    with open(bad, "w") as f:
        f.write(f'#!/bin/sh\nHERDR_TEST_HANDOFF_IMPORT_FAIL=after_restored exec {n.new} "$@"\n')
    os.chmod(bad, 0o755)
    n.publish(bad, "bad")
    check("one that starts and never is ready too", n.update() != 0 and "handoff" in n.last, n.last)
    check("the old server still goes on", n.serves() == n.server.pid and n.info()["commit"] == "old", n.info())
    n.send(hold, "M7 between two tries")
    n.publish(n.new, "new")
    # Its hosts link again first; a try before that is postponed.
    linked = lambda: all(a.get("connected") for a in n.call("deck.agent.list")["result"]["agents"])
    check("the hosts link to the old server again", wait(linked))
    check("the next try goes through", n.update() == 0 and handed_over(n), n.last)
    finish(n, hold)


def kept(n, code, *words):
    """The update was not begun, and the old server is as it was."""
    check("the update is postponed", code == 3 and "postponed" in n.last and all(w in n.last for w in words), (code, n.last))
    check("the old server goes on", n.serves() == n.server.pid and n.info()["commit"] == "old"
          and not n.info()["update"]["installing"], n.info())


def stops_busy(n):
    """A server that stops for its update: it is not begun, and all goes on there."""
    run, hold, _ = busy(n)
    relay = Relay(n)
    kept(n, n.update("--check", relay=relay), run, hold, "deck-server stop")
    check("`update` itself does not begin either", n.update(relay=relay) != 0 and "postponed" in n.last, n.last)
    check("the old server was never asked to", "deck.server.update.install" not in relay.asked, relay.asked)
    relay.close()
    check("nothing went to a claude meanwhile", n.times("M3 waits") == 0 and n.times("M6 waits behind the question") == 0)
    finish(n, hold)
    check("all of it at the old server", n.serves() == n.server.pid)


def stops_race(n):
    """A message that comes during the look: nothing is stopped under it."""
    pane = n.pane("rest")
    for method in ("deck.agent.list", "ping", "deck.agent.left"):
        relay = Relay(n, on={method: lambda m=method: n.send(pane, f"R{len(n.messages)} after {m}")})
        kept(n, n.update("--check", relay=relay))
        relay.close()
    wrong = n.each_once()
    # (`ping` is asked twice.)
    check("each message went once, at the old server", len(n.messages) == 4 and wrong == {} and n.serves() == n.server.pid, wrong)


def stops_idle(n):
    """At rest it is not begun either; the way by hand brings the new build."""
    pane = n.pane("rest")
    n.send(pane, "M1 before")
    wait(lambda: n.times("M1 before", "done.jsonl"))
    relay = Relay(n)
    kept(n, n.update("--check", relay=relay), "deck-server stop")
    relay.close()
    by_hand = lambda what: subprocess.run([n.exe, what], cwd=n.work, env=n.env, capture_output=True, text=True, timeout=120)
    for what in ("stop", "update", "start"):
        done = by_hand(what)
        check(f"by hand: deck-server {what}", done.returncode == 0, done.stdout + done.stderr)
        if what == "stop":
            check("the old server ended", wait(lambda: n.server.poll() is not None), n.server.poll())
    check("the new build serves", n.info()["commit"] == "new", n.info())
    wait(lambda: n.agent_of(pane).get("connected"))
    n.send(pane, "M2 after")
    wrong = n.each_once()
    check("a message before and one after it went once", wrong == {}, wrong)


def loses(n):
    """Why: an old server that is stopped with work open does lose it."""
    busy(n)
    for what in ("stop", "update", "start"):
        subprocess.run([n.exe, what], cwd=n.work, env=n.env, capture_output=True, timeout=120)
    n.end()
    time.sleep(15)
    lost = [m for m in n.messages if n.times(m) == 0]
    check("messages that waited are gone", {"M3 waits", "M4 waits too", "M6 waits behind the question"} <= set(lost), lost)


def unknown(n):
    """A server that does not say, or a host without a link: nothing is begun."""
    pane = n.pane("rest")
    for method in ("deck.agent.list", "ping", "deck.agent.left"):
        relay = Relay(n, silent=method)
        kept(n, n.update("--check", relay=relay), "no answer")
        relay.close()
        relay = Relay(n, cut=method)
        kept(n, n.update("--check", relay=relay))
        relay.close()
    # (Linked once, and gone since; its pane is made up.)
    away = Lines(n.socket, "deck.agent.host", {"pane_id": "made:up", "epoch": "1-1", "build": "old"})
    away.read()
    away.close()
    wait(lambda: n.agent_of("made:up").get("connected") is False)
    kept(n, n.update("--check"), "made:up")
    n.send(pane, "M1 after all that")
    check("the chats go on", n.each_once() == {})


CASES = {f.__name__: f for f in (live_busy, live_storm, live_idle, fails, stops_busy, stops_race, stops_idle, loses, unknown)}


def main():
    if len(sys.argv) not in (3, 4) or sys.argv[3:] and sys.argv[3] not in CASES:
        raise SystemExit(__doc__)
    old, new = sys.argv[1:3]
    for name in sys.argv[3:] or CASES:
        print(f"--- {name}", flush=True)
        n = Node(old, new)
        try:
            n.start_server()
            CASES[name](n)
        finally:
            n.close()
    raise SystemExit(1 if base.failed else 0)


if __name__ == "__main__":
    main()
