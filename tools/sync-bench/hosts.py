#!/usr/bin/env python3
"""Fake headless agent hosts for the node-sync bench.

Plays N `deck-server agent` processes from one process: for each agent it
opens `deck.agent.host` (events) and `deck.agent.inbox` (operations) at a
running server, sends a synthetic session of the wanted size, answers `send`
with a short turn and closes a request on `respond`. No Claude, no terminal,
no real data: every text is generated.

The `live` profile has the shape measured on a busy node: 127 agents hold
about 56 MB, most of it repeated `commands_changed` lists.

  hosts.py --socket S --agents 127 --profile live --log facts.jsonl

Prints one line `ready {...}` when every agent is linked and sent. Each event
that must never be lost (a request, a turn's end) is written to --log with
its id, so a client's view can be compared with it. SIGTERM ends it.
"""
import argparse
import asyncio
import json
import os
import random
import resource
import signal
import sys
import time
import uuid

# Sizes of one event, in bytes of JSON.
COMMANDS = 64_000
INITIALIZE = 79_000
INIT = 12_000


def filler(size, item):
    """A list of generated entries, about `size` bytes as JSON."""
    out, used, i = [], 0, 0
    while used < size:
        entry = item(i)
        out.append(entry)
        used += len(json.dumps(entry)) + 2
        i += 1
    return out


def command(i):
    return {"name": f"skill-{i}", "description": f"Generated command {i}. " + "x" * 120, "argumentHint": ""}


def dumps(v):
    return json.dumps(v, separators=(",", ":"))


COMMANDS_CHANGED = dumps({"type": "system", "subtype": "commands_changed", "commands": filler(COMMANDS, command)})
INITIALIZE_REPLY = dumps({
    "type": "control_response",
    "response": {"subtype": "success", "request_id": "deck-init",
                 "response": {"commands": filler(INITIALIZE, command), "models": [], "account": {}}},
})
TOOLS = [f"tool-{i}-" + "y" * 40 for i in range(INIT // 52)]


def copies(profile, i, n):
    """How many `commands_changed` agent `i` has kept since its last turn."""
    if profile == "idle":
        return 0
    # Measured shape: most agents hold a few, some tens, one per node ~90.
    if i % 127 == 0:
        return 88
    if i % 127 <= 5:
        return 20
    return 4


class Agent:
    def __init__(self, args, i, log):
        self.args, self.i, self.log = args, i, log
        self.pane = f"bench{i // 100}:p{i}"
        self.session = str(uuid.uuid5(uuid.NAMESPACE_URL, f"https://example.com/bench/{i}"))
        self.epoch = f"{os.getpid()}-{int(time.time() * 1000)}"
        self.seq = 0
        self.kept = []  # (seq, text): what a server that restarts is sent again
        self.out = None
        self.turn = 0
        self.requests = {}
        self.linked = asyncio.Event()
        full = args.profile != "idle"
        self.keep(dumps({"type": "deck_host", "state": "running"}))
        self.keep(dumps({
            "type": "system", "subtype": "init", "session_id": self.session, "cwd": "/srv/bench",
            "model": "bench-model", "permissionMode": "default", "claude_code_version": "0.0.0",
            "tools": TOOLS if full else [], "slash_commands": [], "mcp_servers": [],
        }))
        if full:
            self.keep(INITIALIZE_REPLY)
        for _ in range(copies(args.profile, i, args.agents)):
            self.keep(COMMANDS_CHANGED)
        if i < args.holds:
            self.ask()

    def keep(self, text):
        self.seq += 1
        self.kept.append((self.seq, text))
        return self.seq, text

    def emit(self, msg):
        seq, text = self.keep(dumps(msg))
        if msg["type"] == "result":
            self.kept = [k for k in self.kept if self.pinned(k[1])] + [(seq, text)]
        self.write(seq, text)
        return seq

    def pinned(self, text):
        return (text is INITIALIZE_REPLY or text.startswith('{"type":"deck_host"')
                or text.startswith('{"type":"system","subtype":"init"')
                or text.startswith('{"type":"control_request"') and any(r in text for r in self.requests))

    def write(self, seq, text):
        if self.out is not None:
            self.out.write(f'{{"seq":{seq},"msg":{text}}}\n'.encode())

    def fact(self, kind, ident):
        self.log({"kind": kind, "pane": self.pane, "id": ident, "seq": self.seq, "ms": int(time.time() * 1000)})

    def ask(self):
        rid = f"req-{self.i}-{self.seq + 1}"
        self.requests[rid] = True
        self.emit({"type": "control_request", "request_id": rid,
                   "request": {"subtype": "can_use_tool", "tool_name": "Bash", "tool_use_id": f"toolu-{rid}",
                               "input": {"command": "echo generated"}}})
        self.fact("ask", rid)

    def run_turn(self, prompt):
        self.turn += 1
        t = f"{self.i}-{self.turn}"
        self.emit({"type": "user", "session_id": self.session, "uuid": str(uuid.uuid4()),
                   "message": {"role": "user", "content": [{"type": "text", "text": prompt}]}})
        self.emit({"type": "assistant", "session_id": self.session, "uuid": str(uuid.uuid4()),
                   "message": {"id": f"msg-{t}", "role": "assistant", "model": "bench-model",
                               "content": [{"type": "text", "text": f"Generated answer {t}. " + "z" * 600}],
                               "usage": {"input_tokens": 1000, "output_tokens": 200}}})
        ident = str(uuid.uuid4())
        self.emit({"type": "result", "subtype": "success", "is_error": False, "session_id": self.session,
                   "uuid": ident, "num_turns": self.turn, "duration_ms": 10, "result": f"done {t}",
                   "usage": {"input_tokens": 1000, "output_tokens": 200}})
        self.fact("result", ident)

    def apply(self, op):
        kind = op.get("op")
        if kind == "send":
            self.run_turn(op.get("text") or "")
        elif kind == "respond" and op.get("request_id") in self.requests:
            rid = op["request_id"]
            del self.requests[rid]
            self.emit({"type": "deck_resolved", "request_id": rid})
            self.fact("answered", rid)

    async def open(self, method):
        r, w = await asyncio.open_unix_connection(self.args.socket, limit=64 << 20)
        params = {"pane_id": self.pane, "epoch": self.epoch, "sent_seq": 0, "build": self.args.build}
        w.write(dumps({"id": method, "method": method, "params": params}).encode() + b"\n")
        reply = json.loads(await r.readline() or b"{}")
        if "result" not in reply:
            raise OSError(f"{method}: {reply.get('error') or 'closed'}")
        return r, w

    async def link(self, gate):
        while True:
            try:
                async with gate:
                    r, w = await self.open("deck.agent.host")
                    for seq, text in list(self.kept):
                        w.write(f'{{"seq":{seq},"msg":{text}}}\n'.encode())
                        await w.drain()
                    self.out = w
                    self.linked.set()
                await r.read()
            except OSError as err:
                print(f"{self.pane}: {err}", file=sys.stderr)
            self.out = None
            await asyncio.sleep(1)

    async def inbox(self):
        while True:
            try:
                r, _ = await self.open("deck.agent.inbox")
                while True:
                    line = await r.readline()
                    if not line:
                        break
                    self.apply(json.loads(line))
            except OSError:
                pass
            await asyncio.sleep(1)


async def background(agents, rate):
    """Turns that end by themselves on random agents, `rate` a second."""
    rnd = random.Random(1)
    while True:
        await asyncio.sleep(1 / rate)
        rnd.choice(agents).run_turn("generated background work")


def transcripts(root, agents, size):
    """A generated transcript of about `size` bytes for each agent."""
    folder = os.path.join(root, "projects", "-srv-bench")
    os.makedirs(folder, exist_ok=True)
    for a in agents:
        with open(os.path.join(folder, a.session + ".jsonl"), "w") as f:
            used, n = 0, 0
            while used < size:
                n += 1
                line = dumps({
                    "type": "assistant" if n % 2 == 0 else "user", "sessionId": a.session, "cwd": "/srv/bench",
                    "uuid": f"{a.session[:24]}{n:012d}", "timestamp": "2026-01-01T00:00:00.000Z",
                    "message": {"role": "assistant" if n % 2 == 0 else "user",
                                "content": [{"type": "text", "text": f"line {n} " + "t" * 1500}]},
                })
                f.write(line + "\n")
                used += len(line) + 1


async def main():
    p = argparse.ArgumentParser()
    p.add_argument("--socket", required=True)
    p.add_argument("--agents", type=int, default=127)
    p.add_argument("--profile", choices=["live", "idle"], default="live")
    p.add_argument("--holds", type=int, default=0, help="agents that start with an open request")
    p.add_argument("--rate", type=float, default=0, help="background turns per second, all agents together")
    p.add_argument("--build", default="", help="the server's build id: else it asks each host to upgrade")
    p.add_argument("--claude-dir", help="write a transcript for the first --chats agents here")
    p.add_argument("--chats", type=int, default=4)
    p.add_argument("--chat-bytes", type=int, default=5_000_000)
    p.add_argument("--state", help="JSON: each agent's pane, session and last event, for the client")
    p.add_argument("--log", help="JSON lines: the facts a client must not lose")
    args = p.parse_args()
    _, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    resource.setrlimit(resource.RLIMIT_NOFILE, (hard, hard))
    out = open(args.log, "a", buffering=1) if args.log else None

    def log(record):
        if out:
            out.write(dumps(record) + "\n")

    agents = [Agent(args, i, log) for i in range(args.agents)]
    if args.claude_dir:
        transcripts(args.claude_dir, agents[: args.chats], args.chat_bytes)
    loop = asyncio.get_running_loop()
    stop = asyncio.Event()
    loop.add_signal_handler(signal.SIGTERM, stop.set)
    loop.add_signal_handler(signal.SIGINT, stop.set)
    gate = asyncio.Semaphore(32)
    began = time.monotonic()
    tasks = [asyncio.ensure_future(c) for a in agents for c in (a.link(gate), a.inbox())]
    for a in agents:
        await a.linked.wait()
    if args.state:
        with open(args.state, "w") as f:
            json.dump([{"pane": a.pane, "session": a.session, "seq": a.seq} for a in agents], f)
    kept = sum(len(t) + 30 for a in agents for _, t in a.kept)
    print("ready " + dumps({"agents": len(agents), "kept_bytes": kept,
                            "seconds": round(time.monotonic() - began, 2)}), flush=True)
    if args.rate:
        tasks.append(asyncio.ensure_future(background(agents, args.rate)))
    await stop.wait()
    for t in tasks:
        t.cancel()


if __name__ == "__main__":
    asyncio.run(main())
