#!/usr/bin/env python3
"""What stands for `claude` in run.py. It decides nothing: it follows fixed rules, so a run costs the same each time.

What it "spends" is computed from the length of the conversation, 4 characters a token: what was there before is read from
the cache, what is new is written to it. Every step is one call. As a chat it writes a transcript like Claude Code does.

ACCEPT_DIR: `calls.jsonl` gets the calls of runs without a transcript, and the reviews."""
import datetime
import json
import os
import queue
import re
import subprocess
import sys
import threading
import time
import uuid

HERE = os.environ["ACCEPT_DIR"]
MODEL = "claude-haiku-5-5"
STEP_S = 0.2
ARGS = sys.argv[1:]
END = "END OF REPORT"
SIGNAL = "[deck:worker-events]"
OF_TURN = re.compile(r"(\S+)(?: \[[^\]]*\])? turn (\d+) (completed|failed) \(event [^)\s]+\)")


def option(name):
    return ARGS[ARGS.index(name) + 1] if name in ARGS else ""


lock = threading.Lock()


def say(**v):
    with lock:
        print(json.dumps(v), flush=True)


def note(**v):
    with open(os.path.join(HERE, "calls.jsonl"), "a") as f:
        f.write(json.dumps({"at": int(time.time() * 1000), **v}) + "\n")


def tokens(text):
    return (len(text) + 3) // 4


def usage(before, new, out):
    return {"input_tokens": 1, "output_tokens": tokens(out), "cache_read_input_tokens": before, "cache_creation_input_tokens": tokens(new)}


def totals(spent):
    return {MODEL: {"inputTokens": spent["input_tokens"], "outputTokens": spent["output_tokens"], "cacheReadInputTokens": spent["cache_read_input_tokens"],
                    "cacheCreationInputTokens": spent["cache_creation_input_tokens"]}}


def once():
    """A question without tools: deck.ask, a bot's agent."""
    prompt, system = sys.stdin.read(), option("--system-prompt")
    say(type="system", subtype="init", session_id="once", claude_code_version="0.0.0", slash_commands=[], mcp_servers=[])
    if option("--permission-mode") == "plan":
        text = "OK"
    elif "postmortem" in system:
        text = "Nothing to learn."
    else:
        text = "Looks right."
    spent, id_ = usage(0, system + prompt, text), "msg_" + uuid.uuid4().hex
    event = re.search(r"BEGIN EVENT \w+\n(.*)\nEND EVENT", prompt, re.S)
    if event:
        note(k="event", id=json.loads(event.group(1))["key"], by=id_)
    say(type="stream_event", event={"type": "message_start", "message": {"id": id_, "model": MODEL, "usage": {**spent, "output_tokens": 1}}})
    say(type="stream_event", event={"type": "message_delta", "usage": {"output_tokens": spent["output_tokens"]}})
    say(type="assistant", message={"id": id_, "model": MODEL, "role": "assistant", "content": [{"type": "text", "text": text}], "usage": spent})
    note(k="call", id=id_, model=MODEL, usage=spent)
    say(type="result", subtype="success", is_error=False, result=text, num_turns=1, duration_api_ms=200, usage=spent, modelUsage=totals(spent))


class Chat:
    def __init__(self):
        self.new, resumed = option("--session-id"), option("--resume")
        self.id = self.new or resumed
        projects = os.path.join(os.environ["HOME"], ".claude", "projects")
        self.folder = os.path.join(projects, re.sub(r"[^A-Za-z0-9]", "-", os.getcwd()))
        self.file = os.path.join(self.folder, self.id + ".jsonl")
        self.keep = os.path.join(HERE, self.id + ".json")
        self.system = option("--append-system-prompt")
        # What the conversation has, over every `claude` that runs it.
        self.state = {"ctx": 0, "unread": "", "spent": {}, "taken": [], "workers": {}, "review": None, "fixed": False}
        if not self.new and not os.path.exists(self.file):
            sys.exit(f"No conversation found with session ID: {self.id}")
        if os.path.exists(self.keep):
            with open(self.keep) as f:
                self.state = json.load(f)
        else:
            self.state["unread"] = self.system
        self.main = "You are a MAIN session" in self.system

    def save(self):
        with open(self.keep + ".new", "w") as f:
            json.dump(self.state, f)
        os.replace(self.keep + ".new", self.keep)

    def write(self, file=None, **v):
        file = file or self.file
        os.makedirs(os.path.dirname(file), exist_ok=True)
        at = datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")
        with open(file, "a") as f:
            f.write(json.dumps({"sessionId": self.id, "timestamp": at, **v}, separators=(",", ":")) + "\n")

    def spend(self, u):
        for k, n in u.items():
            self.state["spent"][k] = self.state["spent"].get(k, 0) + n

    def call(self, text, tool=None):
        """One request. `tool`: what it asks to be run; what that gives is the caller's to add."""
        ref, id_ = str(uuid.uuid4()), "msg_" + uuid.uuid4().hex
        self.write(type="api-request", id=ref, querySource="sdk")
        time.sleep(STEP_S)
        out = text + (json.dumps(tool) if tool else "")
        u = usage(self.state["ctx"], self.state["unread"], out)
        self.state["ctx"] += tokens(self.state["unread"]) + tokens(out)
        self.state["unread"] = ""
        self.spend(u)
        content = [{"type": "text", "text": text}] if text else []
        if tool:
            content.append({"type": "tool_use", "id": "toolu_" + ref, "name": "Bash", "input": tool})
        message = {"id": id_, "model": MODEL, "role": "assistant", "content": content, "stop_reason": "tool_use" if tool else "end_turn", "usage": u}
        self.write(type="assistant", uuid=str(uuid.uuid4()), requestRef=ref, isSidechain=False, message=message)
        say(type="assistant", message=message, parent_tool_use_id=None)
        return "toolu_" + ref

    def runs(self, what, text=None):
        """A call that has something run, and its output in the conversation. `text`: that output, when nothing really runs."""
        id_ = self.call("", {"command": what if isinstance(what, str) else " ".join(what)[:200]})
        given = text
        if text is None:
            done = subprocess.run(what, capture_output=True, text=True, timeout=300)
            text, given = done.stdout + done.stderr, done.stdout
            if done.returncode:
                note(k="wrong", what=text[-500:])
        self.state["unread"] += text
        message = {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id_, "content": text}]}
        self.write(type="user", uuid=str(uuid.uuid4()), isSidechain=False, message=message)
        say(type="user", message=message, parent_tool_use_id=None)
        return given

    # ---- the rules ----

    def work(self, *args):
        return self.runs(["deck-server", "work", *args])

    def as_main(self, text):
        workers = self.state["workers"]
        if not text.startswith(SIGNAL):
            for title, task in re.findall(r"^part ([^:]+): (.*)$", text, re.M):
                done = json.loads(self.work("start", "--title", title, "--json", task))
                workers[done["id"]] = title
            return "Handed on."
        for id_, turn, how in OF_TURN.findall(text.split("\n", 1)[0]):
            # It wants the outcome and to know that nothing follows. Only what the signal does not say is fetched.
            told = re.search(rf"^{re.escape(id_)} turn {turn}, .*\n((?:>.*\n?)+)", text, re.M)
            if not (told and "VERDICT" in told.group(1) and END in told.group(1)):
                self.work("result", id_, "--turn", turn)
            role = workers.get(id_)
            if role == "Builder" and how == "completed":
                if not self.state["review"]:
                    done = json.loads(self.work("start", "--title", "Critic", "--for", "review", "--cwd", os.getcwd(), "--json",
                                                "review: the change has to keep every name, and each file has its header."))
                    self.state["review"] = done["id"]
                    workers[done["id"]] = "Critic"
                else:
                    self.work("send", self.state["review"], "recheck: exactly your findings 1 and 2, nothing new.")
            elif role == "Critic" and not self.state["fixed"]:
                self.state["fixed"] = True
                builder = next(i for i, r in workers.items() if r == "Builder")
                self.work("send", builder, "fix: findings 1 and 2 of the review: a name was lost, a header is missing.")
        return "[deck:nothing-to-add]"

    def files(self):
        return sorted(f for f in os.listdir(".") if f.endswith(".txt"))

    def read(self, names):
        def text(name):
            with open(name) as f:
                return f.read()
        self.runs("cat " + " ".join(names), "\n".join(text(n) for n in names))

    def edit(self, names, line):
        for name in names:
            with open(name, "a") as f:
                f.write(line + "\n")
        self.runs("edit " + " ".join(names), "edited")

    def report(self, verdict, length):
        body = "\n".join(f"Checked point {n}: it is as it should be." for n in range(length // 44))
        return f"VERDICT: {verdict}\n[deck:details]\n{body}\n{END}"

    def helper(self, n):
        """A subagent: its calls are in a file of its own."""
        file = os.path.join(self.folder, self.id, "subagents", f"agent-{n}.jsonl")
        say(type="system", subtype="task_started", task_id=f"h{n}", task_type="local_agent")
        self.write(file, type="user", uuid=str(uuid.uuid4()), isSidechain=True, message={"role": "user", "content": "look at one part"})
        ctx, new = 0, "x" * 8000
        for step in range(2):
            ref, out = str(uuid.uuid4()), "looked"
            self.write(file, type="api-request", id=ref, querySource="sdk")
            time.sleep(STEP_S)
            u = usage(ctx, new, out)
            ctx, new = ctx + tokens(new), "y" * 4000
            self.spend(u)
            message = {"id": "msg_" + uuid.uuid4().hex, "model": MODEL, "role": "assistant", "content": [{"type": "text", "text": out}],
                       "stop_reason": "end_turn", "usage": u}
            self.write(file, type="assistant", uuid=str(uuid.uuid4()), requestRef=ref, isSidechain=True, attributionAgent="general-purpose", message=message)
        say(type="system", subtype="task_notification", task_id=f"h{n}", status="completed")

    def as_worker(self, text):
        """(its reply, whether it failed)"""
        if text.startswith("recheck:"):
            note(k="review", id=f"{self.id}/{len(self.state['taken'])}", first=False)
            # With the change at hand there is nothing to look for.
            if "\n```diff\n" not in text:
                self.read(self.files())
            return self.report("both findings are fixed.", 400), False
        if text.startswith("review:"):
            note(k="review", id=f"{self.id}/{len(self.state['taken'])}", first=True)
            self.read(self.files())
            return self.report("two findings: 1. a name was lost. 2. a header is missing.", 3000), False
        if text.startswith("fix:"):
            self.edit(self.files()[:2], "the name and the header")
            return self.report("both findings are fixed.", 600), False
        if text.startswith("build:"):
            self.read(self.files()[:3])
            self.edit(self.files()[:3], "a new line")
            return self.report("the change is made.", 3000), False
        if text.startswith("helpers:"):
            for n in (1, 2):
                self.helper(n)
            return self.report("both parts were looked at.", 3000), False
        if text.startswith("break:"):
            self.runs("make", "error")
            return self.report("it does not build.", 600), True
        self.runs("look", "z" * 4000)
        return self.report("looked at it, all is well.", 3000), False

    def turn(self, msg):
        text, ident = msg["message"]["content"], msg.get("uuid")
        if not isinstance(text, str):
            text = "\n".join(p.get("text", "") for p in text)
        of = lambda state: say(type="command_lifecycle", command_uuid=ident, state=state)
        echo = lambda: say(type="user", isReplay=True, parent_tool_use_id=None, message=msg["message"], uuid=ident)
        if ident in self.state["taken"]:
            echo()
            return of("completed")
        of("started")
        say(type="system", subtype="init", session_id=self.id, model=MODEL, permissionMode="default")
        self.write(type="user", uuid=ident, promptId=str(uuid.uuid4()), isSidechain=False, message={"role": "user", "content": text})
        self.state["taken"].append(ident)
        self.state["unread"] += text
        echo()
        failed = False
        if text.strip() == "/compact":
            self.write(type="system", subtype="compact_boundary", uuid=str(uuid.uuid4()), content="Conversation compacted")
            self.state.update(ctx=0, unread=self.system + "s" * 2000)
            reply = "Compacted."
        elif self.main:
            reply = self.as_main(text)
        else:
            reply, failed = self.as_worker(text)
        if reply != "Compacted.":
            self.call(reply)
        self.save()
        say(type="result", subtype="error_during_execution" if failed else "success", is_error=failed, result=reply, num_turns=1,
            duration_api_ms=200, modelUsage=totals(self.state["spent"]) if self.state["spent"] else {})
        of("completed")

    def run(self):
        todo = queue.Queue()

        def read():
            for line in sys.stdin:
                msg = json.loads(line)
                if msg["type"] == "control_request":
                    say(type="control_response", response={"subtype": "success", "request_id": msg["request_id"], "response": {}})
                if msg["type"] == "user":
                    say(type="command_lifecycle", command_uuid=msg.get("uuid"), state="queued")
                    todo.put(msg)
            todo.put(None)

        threading.Thread(target=read, daemon=True).start()
        while (msg := todo.get()) is not None:
            self.turn(msg)
        # A clean end: what it spent is in the file, and the next one goes on from there.
        if self.state["spent"]:
            self.write(type="cost-state", modelUsage=totals(self.state["spent"]))


if __name__ == "__main__":
    if "--version" in ARGS:
        print("0.0.0 (made up)")
    elif option("--input-format") == "stream-json":
        Chat().run()
    else:
        once()
