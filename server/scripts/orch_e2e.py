#!/usr/bin/env python3
"""End-to-end check of deck.orch.* on a real deck-server with a fake agent.

    python3 orch_e2e.py <deck-server> <fake_agent> <scratch-dir>

Starts <deck-server> on its own session with its config and state under
<scratch-dir>, with <fake_agent> (deck-runtime's examples/fake_agent) as
the only `claude` on PATH, opens one workspace (its pane runs `deck-server
agent`, the real host) and drives deck.orch.* through the server's API.
Before anything is sent it checks that the pane runs the fake (its account
and its log): it never talks to a real agent. Exits non-zero on the first
failed check. Needs no account, network or money.
"""
import hashlib
import json
import os
import shutil
import socket
import subprocess
import sys
import time

STARTED = time.time()
# No console window for anything this script starts (Windows would open one
# per process, in Windows Terminal, and keep it after the process ends).
NO_WINDOW = {"creationflags": 0x08000000} if os.name == "nt" else {}

exe, fake, root = (os.path.abspath(a) for a in sys.argv[1:4])
WINDOWS = os.name == "nt"
NL = chr(10)
SESSION = "orch-e2e"
FAKE_ID = "acct-" + hashlib.sha256(b"user@example.com").hexdigest()[:16]

shutil.rmtree(root, ignore_errors=True)
os.makedirs(os.path.join(root, "bin"))
os.makedirs(os.path.join(root, "work"))
claude = os.path.join(root, "bin", "claude.exe" if WINDOWS else "claude")
shutil.copy(fake, claude)
# The server runs as a copy in the scratch folder: stopping its pane
# hosts by path afterwards cannot touch another deck-server.
os.makedirs(os.path.join(root, "server-bin"), exist_ok=True)
exe = shutil.copy(exe, os.path.join(root, "server-bin", os.path.basename(exe)))
log_path = os.path.join(root, "fake.log")
scenario_path = os.path.join(root, "scenario.json")
json.dump({
    "auth_status": {"loggedIn": True, "authMethod": "claude.ai", "apiProvider": "firstParty",
                    "subscriptionType": "pro", "email": "user@example.com",
                    "loginExpiresAt": "2099-01-01T00:00:00.000Z"},
    "account": {"email": "user@example.com", "subscriptionType": "Claude Pro", "apiProvider": "firstParty"},
    "version": "2.1.336",
    "turns": [
        [{"$text": "done"}],
        [{"$text": "working"}, {"$wait_interrupt": True}],
        [{"type": "rate_limit_event", "rate_limit_info": {"status": "allowed_warning", "utilization": 0.9, "overageEnabled": True}},
         {"$text": "almost out"}],
        [{"type": "rate_limit_event", "rate_limit_info": {"status": "rejected", "resetsAt": 4102444800}},
         {"type": "assistant", "error": "rate_limit", "message": {"role": "assistant", "content": [{"type": "text", "text": "You've hit your limit"}]}},
         {"$result": {"subtype": "success", "is_error": True, "api_error_status": 429}}],
        # Tasks (OR-02).
        [{"$tool": "Write"}, {"$text": "task done"}],
        # Deck's tools (OR-04): a granted check, one not granted, a tool
        # not granted.
        [{"$mcp": {"tool": "deck_check", "arguments": {"check_id": "smoke"}}},
         {"$mcp": {"tool": "deck_check", "arguments": {"check_id": "other"}}},
         {"$mcp": {"tool": "deck_artifact_read", "arguments": {"artifact_id": "a-1"}}},
         {"$mcp": {"tool": "deck_check", "arguments": {"check_id": "smoke", "args": ["--all"]}}},
         {"$text": "checked"}],
        # Deck's memory (OR-06): a note, then a search.
        [{"$mcp": {"tool": "deck_memory_note", "arguments": {"text": "E2E-NOTE the build needs zig", "for_project": True}}},
         {"$mcp": {"tool": "deck_memory_search", "arguments": {"query": "build"}}},
         {"$text": "remembered"}],
        # A workflow (OR-05): executor, Deck's check, critic, judge, fixes.
        [{"$write": {"path": "result.txt", "text": "BAD value"}}, {"$text": "EXEC-ANSWER first try"}],
        [{"$write": {"path": "result.txt", "text": "GOOD value BUG"}}, {"$text": "EXEC-ANSWER fixed the check"}],
        [{"$text": "{\"findings\": [{\"claim\": \"a bug is left\", \"evidence\": {\"file\": \"result.txt\", \"quote\": \"BUG\"}}, {\"claim\": \"made up\", \"evidence\": {\"file\": \"result.txt\", \"quote\": \"NOPE\"}}]}"}],
        [{"$verdict": "reject", "$reasons": ["the bug is still there"]}],
        [{"$write": {"path": "result.txt", "text": "GOOD value"}}, {"$text": "EXEC-ANSWER removed the bug"}],
        [{"$text": "{\"findings\": []}"}],
        [{"$verdict": "approve"}],
        # A minimal workflow: one task.
        [{"$text": "minimal done"}],
        # The queue (OR-06): a task the user started holds the workspace;
        # queued jobs follow it by priority, a dependency waits.
        [{"$tool": "Read"}, {"$sleep_ms": 12000}, {"$text": "blocker done"}],
        [{"$text": "high done"}],
        [{"$text": "low done"}],
        [{"$text": "dep done"}],
        [{"$tool": "Read"}, {"$wait_interrupt": True}],
        [{"$tool": "Grep"}, {"$sleep_ms": 8000}, {"$text": "after restart"}],
    ],
}, open(scenario_path, "w"))

env = {k: v for k, v in os.environ.items()
       if not k.startswith(("ANTHROPIC_", "CLAUDE_CODE_USE_"))}
env.update({
    "XDG_CONFIG_HOME": os.path.join(root, "config"),
    "XDG_STATE_HOME": os.path.join(root, "state"),
    "PATH": os.path.join(root, "bin") + os.pathsep + env.get("PATH", ""),
    "FAKE_AGENT_SCENARIO": scenario_path,
    "FAKE_AGENT_LOG": log_path,
})


def sock():
    for d, _, files in os.walk(env["XDG_CONFIG_HOME"]):
        if "herdr.sock" in files and d.endswith(SESSION):
            return os.path.join(d, "herdr.sock")
    return None


n = 0


def call(method, params=None):
    global n
    n += 1
    line = (json.dumps({"id": str(n), "method": method, "params": params or {}}) + "\n").encode()
    for attempt in range(50):
        try:
            if WINDOWS:
                f = open("\\\\.\\pipe\\" + sock(), "r+b", buffering=0)
                f.write(line)
                read = lambda: f.read(1)
            else:
                f = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                f.connect(sock())
                f.sendall(line)
                read = lambda: f.recv(1)
            break
        except OSError:
            # The server's pipe may be busy with another connection.
            if attempt == 49:
                raise
            time.sleep(0.1)
    out = b""
    try:
        while not out.endswith(b"\n"):
            c = read()
            if not c:
                break
            out += c
    finally:
        f.close()
    return json.loads(out)


failures = []


def check(cond, what, detail=None):
    print(("ok   " if cond else "FAIL ") + what + ("" if cond or detail is None else f": {detail}"))
    if not cond:
        failures.append(what)
    return cond

def end_tree(marker, since):
    """Ends every process whose path or command line contains `marker`, all
    their descendants, and the console hosts left without a parent since
    `since` (on Windows each pane's console host outlives its parent and
    would pile up run after run)."""
    if os.name == "nt":
        ps = (
            "$all = Get-CimInstance Win32_Process; "
            "$kids = @{}; $alive = @{}; foreach ($p in $all) { $alive[[int]$p.ProcessId] = 1; "
            "$kids[[int]$p.ParentProcessId] += ,[int]$p.ProcessId }; "
            "$since = [datetime]::FromFileTimeUtc([long]$env:END_SINCE); "
            "$todo = [System.Collections.Generic.Queue[int]]::new(); "
            "foreach ($p in $all) { "
            "if (($p.ExecutablePath -and $p.ExecutablePath.Contains($env:END_MARK)) -or "
            "($p.CommandLine -and $p.CommandLine.Contains($env:END_MARK))) { $todo.Enqueue([int]$p.ProcessId) } "
            "elseif ($p.Name -in 'OpenConsole.exe','conhost.exe' -and -not $alive[[int]$p.ParentProcessId] -and "
            "$p.CreationDate.ToUniversalTime() -ge $since) { $todo.Enqueue([int]$p.ProcessId) } }; "
            "$seen = @{}; while ($todo.Count) { $id = $todo.Dequeue(); if ($seen[$id] -or $id -eq $PID) { continue }; "
            "$seen[$id] = 1; foreach ($c in $kids[$id]) { $todo.Enqueue($c) } }; "
            "foreach ($id in $seen.Keys) { Stop-Process -Id $id -Force -EA 0 }"
        )
        subprocess.run(["powershell", "-NoProfile", "-Command", ps], **NO_WINDOW,
                       env={**os.environ, "END_MARK": marker, "END_SINCE": str(int((since + 11644473600) * 10**7))})
    else:
        # Not this script: its own command line names the folder too.
        found = subprocess.run(["pgrep", "-f", marker], capture_output=True, text=True).stdout.split()
        for pid in found:
            if int(pid) != os.getpid():
                try:
                    os.kill(int(pid), 9)
                except OSError:
                    pass


def user_messages():
    if not os.path.exists(log_path):
        return 0
    return sum(1 for l in open(log_path) if l.startswith("USER "))


def sent_texts():
    out = []
    if os.path.exists(log_path):
        for l in open(log_path):
            if l.startswith("IN "):
                try:
                    m = json.loads(l[3:])
                except ValueError:
                    continue
                if m.get("type") == "user":
                    c = m["message"]["content"]
                    out.append(c if isinstance(c, str) else "".join(p.get("text", "") for p in c))
    return out


def task(method, **params):
    return call("deck.orch.task." + method, params)


def task_until(task_id, cond, wait=20):
    end = time.time() + wait
    t = None
    while time.time() < end:
        r = task("get", task_id=task_id)
        t = r.get("result", {}).get("task")
        if t and cond(t):
            return t
        time.sleep(0.3)
    return t


def start_server():
    return subprocess.Popen([exe, "--foreground", "--session", SESSION], **NO_WINDOW, env=env,
                            stdout=open(os.path.join(root, "server.out"), "a"),
                            stderr=subprocess.STDOUT)


def wait_server():
    for _ in range(120):
        try:
            if sock():
                call("pane.list")
                return
        except OSError:
            pass
        time.sleep(0.5)
    sys.exit("the server did not come up")


def billing(pane):
    return call("deck.orch.billing", {"pane_id": pane})["result"]["billing"]


def turn(pane, text, turn_id, **extra):
    return call("deck.orch.turn", {"pane_id": pane, "text": text, "turn": turn_id, **extra})


def finished(turn_id, wait=15):
    end = time.time() + wait
    while time.time() < end:
        for t in call("deck.orch.turns", {"limit": 200})["result"]["turns"]:
            e = t["entry"]
            if e["type"] == "finished" and e["turn"] == turn_id:
                return e
        time.sleep(0.3)
    return None


server = start_server()
try:
    wait_server()
    call("workspace.create", {"cwd": os.path.join(root, "work")})
    pane = None
    for _ in range(60):
        agents = call("deck.agent.list")["result"]["agents"]
        if agents and agents[0]["connected"] and agents[0]["session_id"]:
            pane = agents[0]["pane_id"]
            # Wait for the agent's account (initialize answer).
            if billing(pane)["agent_version"]:
                break
        time.sleep(0.5)
    if not check(pane is not None, "a headless agent pane is up"):
        sys.exit(1)

    b = billing(pane)
    started_fake = os.path.exists(log_path) and any(
        l.startswith("ARGS ") and not l.startswith("ARGS auth") for l in open(log_path))
    if not (b["identity"] == FAKE_ID and started_fake):
        sys.exit(f"ABORT: the pane does not run the fake agent (identity {b['identity']}); nothing was sent")

    # 1. Unconfirmed usage credits block automation; nothing reaches the agent.
    check(b["mode"] == "unknown", "billing is unknown before the user confirms", b)
    r = turn(pane, "hello", "t-blocked")
    check(r.get("error", {}).get("code") == "billing_blocked", "a turn is refused while unknown", r)
    check(user_messages() == 0, "nothing was sent while refused")

    # 2. Confirmed: a turn through the real host, journaled, without its text.
    call("deck.orch.confirm_credits_off", {"identity": FAKE_ID, "off": True})
    check(billing(pane)["mode"] == "subscription", "billing is subscription after the confirmation")
    r = turn(pane, "hello", "t-a")
    check(r.get("result", {}).get("turn") == "t-a", "the turn starts", r)
    e = finished("t-a")
    check(e and e["outcome"] == {"kind": "completed", "text": "done"}, "the turn completes", e)
    check(user_messages() == 1, "the agent got exactly one message")
    journal = open(os.path.join(env["XDG_CONFIG_HOME"], *(
        [d for d in os.listdir(env["XDG_CONFIG_HOME"]) if d.startswith("deck-server")][:1]),
        "orchestrator", "turns", "journal.jsonl")).read()
    check("hello" not in journal, "the text sent is not journaled")
    check("user@example.com" not in journal, "the account address is not journaled")

    # 3. One orchestrated turn per pane; cancel interrupts it.
    turn(pane, "long job", "t-b")
    time.sleep(1)
    r = turn(pane, "another", "t-c")
    check(r.get("error", {}).get("code") == "busy", "a second turn in the pane is refused", r)
    r = call("deck.orch.cancel", {"pane_id": pane})
    check(r.get("result", {}).get("ok") is True, "cancel is accepted", r)
    e = finished("t-b")
    check(e and e["outcome"]["kind"] == "interrupted" and not e["foreign_input"],
          "the cancelled turn ends interrupted, with no foreign input", e)
    check(user_messages() == 2, "the refused turn sent nothing")

    # 4. Ids are single use; the account is bound.
    r = turn(pane, "again", "t-a")
    check(r.get("error", {}).get("code") == "invalid_params", "a used turn id is refused", r)
    r = turn(pane, "x", "t-d", identity="acct-0000000000000000")
    check(r.get("error", {}).get("code") == "billing_blocked", "another account is refused", r)

    # 5. Usage credits reported on mid-turn: the turn is stopped and the
    #    account stays refused after the stream's buffer dropped the event.
    turn(pane, "work", "t-e")
    e = finished("t-e")
    check(e is not None, "the credits turn ended", e)
    time.sleep(0.5)
    b = billing(pane)
    check(b["mode"] == "refused" and b["extra_usage"] == "on",
          "credits on stays refused after the turn", b)
    r = turn(pane, "more", "t-f")
    check(r.get("error", {}).get("code") == "billing_blocked", "no turn while credits are on", r)
    call("deck.orch.confirm_credits_off", {"identity": FAKE_ID, "off": True})
    check(billing(pane)["mode"] == "subscription", "confirming again after turning credits off allows turns")

    # 6. The limit: held for the account, with its reset time, then cleared.
    turn(pane, "big job", "t-g")
    e = finished("t-g")
    check(e and e["outcome"]["kind"] == "limit_reached", "the limit ends the turn", e)
    b = billing(pane)
    check(b["mode"] == "limit_reached" and b["resets_at_ms"] == 4102444800000,
          "the account is held at the limit with its reset time", b)
    sent = user_messages()
    r = turn(pane, "more", "t-h")
    check(r.get("error", {}).get("code") == "billing_blocked", "no turn at the limit", r)
    check(user_messages() == sent, "nothing was sent at the limit")
    call("deck.orch.clear_limit", {"identity": FAKE_ID})
    check(billing(pane)["mode"] == "subscription", "the user can clear the limit")

    # 7. A second client sees the same journal.
    a = call("deck.orch.turns", {"limit": 200})["result"]["turns"]
    b2 = call("deck.orch.turns", {"limit": 200})["result"]["turns"]
    check(a == b2 and len(a) > 0, "two clients read the same turns")

    # 8. A task (OR-02): create, start, observed work, answer, review.
    flight = lambda t: t["state"]["state"] in ("running", "waiting_permission", "cancelling", "recovering")
    before = len(sent_texts())
    r = task("create", pane_id=pane, goal="write the report", max_turns=2)
    t = r.get("result", {}).get("task")
    check(t and t["state"]["state"] == "queued" and t["spec"]["identity"] == FAKE_ID,
          "a task is created, bound to the session's account", r)
    r = task("start", task_id=t["spec"]["id"], version=t["version"] - 1)
    check(r.get("error", {}).get("code") == "conflict", "a stale version is refused", r)
    r = task("start", task_id=t["spec"]["id"], version=t["version"])
    check(r.get("result", {}).get("task", {}).get("state", {}).get("state") == "running", "the task starts", r)
    r2 = turn(pane, "hello", "t-during-task")
    check(r2.get("error", {}).get("code") == "busy", "an orchestrated turn is refused while the task runs", r2)
    t = task_until(t["spec"]["id"], lambda t: not flight(t))
    check(t and t["state"] == {"state": "done", "answer": "task done", "review": "unreviewed"},
          "the task ends with the agent's answer, not yet reviewed", t)
    check(any(e["kind"] == "tool" and e["detail"] == "Write" for e in t["events"]),
          "the agent's work was observed", t and t["events"])
    check(sent_texts()[before:] == ["write the report"], "exactly the goal reached the agent, once",
          sent_texts()[before:])
    r = task("review", task_id=t["spec"]["id"], version=t["version"], accepted=True)
    check(r.get("result", {}).get("task", {}).get("state", {}).get("review") == "accepted", "the user accepts it", r)
    l1 = task("list", pane_id=pane)["result"]
    l2 = task("list", pane_id=pane)["result"]
    check(l1 == l2 and l1["halted"] is None, "two clients see the same tasks", l1)

    # 8b. The task's context (OR-03): the answer became its state, the
    # user edits it, files are linked by reference, a handoff starts a
    # follow-up task.
    tid = t["spec"]["id"]
    ctx = lambda m, **p: call("deck.orch.context." + m, dict(task_id=tid, **p))
    for _ in range(20):
        v = ctx("get").get("result")
        if v and v["context"]["state"]:
            break
        time.sleep(0.25)
    check(v and v["context"]["goal"] == "write the report" and v["context"]["state"]
          and v["context"]["state"]["text"] == "task done"
          and v["context"]["state"]["source"] == {"kind": "agent", "turn": t["turns"][-1]["id"]},
          "the answer became the context's state, marked as the agent's", v)
    check(v and v["metrics"]["turns"] == 1 and v["metrics"]["handoff_bytes"] == v["handoff"]["bytes"],
          "the context reports its figures", v and v["metrics"])
    rev = v["context"]["revision"]
    r = ctx("edit", base=rev - 1, changes=[{"op": "add_constraint", "text": "keep it short"}])
    check(r.get("error", {}).get("code") == "conflict", "an edit on an old revision is refused", r)
    r = ctx("edit", base=rev, changes=[{"op": "add_constraint", "text": "keep it short"},
                                       {"op": "add_decision", "text": "markdown, not pdf"}])
    v = r.get("result")
    check(v and v["context"]["revision"] == rev + 1
          and [n["text"] for n in v["context"]["constraints"]] == ["keep it short"],
          "the user adds a constraint and a decision in one revision", r)
    open(os.path.join(root, "work", "report.md"), "w", newline="").write("# Report" + NL + ("line" + NL) * 2000)
    open(os.path.join(root, "work", ".env"), "w").write("API_TOKEN=abcdef0123456789abcdef" + NL)
    r = call("deck.orch.artifact.register", {"task_id": tid, "path": "../fake.log"})
    check(r.get("error", {}).get("code") == "forbidden", "a file outside the workspace is refused", r)
    r = call("deck.orch.artifact.register", {"task_id": tid, "path": ".env"})
    check(r.get("error", {}).get("code") == "forbidden", "a file that looks like a secret is refused", r)
    r = call("deck.orch.artifact.register", {"task_id": tid, "path": "report.md"})
    a = r.get("result", {}).get("artifact")
    check(a and a["size"] == 9 + 5 * 2000 and len(a["sha256"]) == 64, "a file is linked by reference", r)
    r = call("deck.orch.artifact.read", {"task_id": tid, "artifact_id": a["id"], "offset": 0, "len": 9})
    check(r.get("result", {}).get("slice", {}).get("text") == "# Report" + NL, "a slice of it is read back", r)
    v = ctx("get")["result"]
    check(v["metrics"]["artifact_bytes"] == a["size"] and v["handoff"]["bytes"] < a["size"] // 4,
          "the handoff carries the file's reference, not its content", v["metrics"])
    open(os.path.join(root, "work", "report.md"), "a", newline="").write("changed" + NL)
    r = call("deck.orch.artifact.read", {"task_id": tid, "artifact_id": a["id"]})
    check(r.get("error", {}).get("code") == "stale", "a changed file is reported, not read", r)
    hist = ctx("history")["result"]["revisions"]
    check(len(hist) == v["context"]["revision"], "every revision is in the history", hist)
    r = task("create", pane_id=pane, goal="now the summary", handoff_from=tid)
    t2 = r.get("result", {}).get("task")
    c2 = t2 and call("deck.orch.context.get", {"task_id": t2["spec"]["id"]})["result"]["context"]
    check(t2 and t2["spec"]["goal"].startswith(v["handoff"]["text"]) and t2["spec"]["goal"].endswith("now the summary")
          and c2["goal"] == "write the report" and [n["text"] for n in c2["decisions"]] == ["markdown, not pdf"],
          "a follow-up task starts from the handoff and keeps the user's decisions", r)

    # 8c. Deck's tools (OR-04): the user defines a check and grants it to
    # a task; the pane's agent gets Deck's MCP server and calls it; what
    # is not granted is refused and journaled.
    tools = lambda m, **p: call("deck.orch.tools." + m, p)
    cat = tools("catalog")["result"]
    names = [d["name"] for d in cat["tools"]]
    ALL = ["deck_artifacts", "deck_artifact_read", "deck_check", "deck_memory_search", "deck_memory_note"]
    check(names == ALL, "the catalog lists Deck's tools", names)
    prog = ["cmd", "/C", "echo TOOLS-OK"] if WINDOWS else ["sh", "-c", "echo TOOLS-OK"]
    smoke = {"id": "smoke", "program": prog[0], "args": prog[1:], "timeout_ms": 30000}
    r = tools("check.set", check=dict(smoke, cwd="../.."))
    check(r.get("error", {}).get("code") == "invalid_params", "a check outside the workspace is refused", r)
    r = tools("check.set", check=smoke)
    check("smoke" in r.get("result", {}).get("policy", {}).get("checks", {}), "the user defines a check", r)
    tools("check.set", check=dict(smoke, id="other"))
    t3 = task("create", pane_id=pane, goal="run the checks")["result"]["task"]
    t3id = t3["spec"]["id"]
    r = tools("grant", task_id=t3id, tools=["deck_check"], checks=["smoke"])
    check(r.get("result", {}).get("policy", {}).get("grants", {}).get(t3id) is not None,
          "the check is granted to the task", r)
    args_before = sum(1 for l in open(log_path) if l.startswith("ARGS ") and not l.startswith("ARGS auth"))
    r = tools("enable", pane_id=pane, enabled=True)
    check(r.get("result", {}).get("enabled") is True, "tools are turned on for the pane", r)
    mcp_args = None
    for _ in range(60):
        runs = [l for l in open(log_path) if l.startswith("ARGS ") and not l.startswith("ARGS auth")]
        agents = call("deck.agent.list")["result"]["agents"]
        if len(runs) > args_before and agents and agents[0]["connected"]:
            mcp_args = runs[-1]
            break
        time.sleep(0.5)
    check(mcp_args and "--mcp-config " in mcp_args and "--resume" in mcp_args
          and "--allowedTools " + ",".join("mcp__netrunner_deck__" + n for n in ALL) in mcp_args,
          "the agent restarts on the same conversation with Deck's MCP server", mcp_args)
    before = len(sent_texts())
    t3 = task("start", task_id=t3id, version=t3["version"])["result"]["task"]
    t3 = task_until(t3id, lambda t: not flight(t))
    check(t3 and t3["state"]["state"] == "done", "the task with tool calls ends", t3)
    mcp = [l.rstrip(NL) for l in open(log_path) if l.startswith("MCP ")]
    check(mcp and mcp[0] == "MCP LIST " + ",".join(ALL),
          "the agent lists Deck's tools from its MCP server", mcp)
    calls = [json.loads(l.split(" ", 3)[3]) for l in mcp if l.startswith("MCP CALL ")]
    ok = calls and calls[0].get("structuredContent", {})
    check(ok and ok.get("passed") is True and "TOOLS-OK" in ok.get("stdout", "") and calls[0]["isError"] is False,
          "a granted check runs and returns a structured result", calls and calls[0])
    check(len(calls) == 4 and all(c["isError"] and c["content"][0]["text"].startswith("refused") for c in calls[1:]),
          "a check, a tool and an input that are not granted are refused", calls[1:])
    lg = tools("log", task_id=t3id)["result"]
    s = lg["summary"]
    # The fake connects once per call, so it loads the catalog four times.
    check(s["listed"] == 4 and s["started"] == 1 and s["done"] == 1 and s["refused"] == 3,
          "the catalog load and every call are journaled, each call with its end", s)
    check(not any("TOOLS-OK" in json.dumps(e) for e in lg["entries"]),
          "the journal keeps no output", lg["entries"])
    purposes = [d["purpose"] for d in cat["tools"]]
    check(not any(p in x for p in purposes for x in sent_texts()[before:]),
          "tool descriptions are not sent in the chat", sent_texts()[before:])
    # Deck's memory (OR-06): the user keeps a rule for this folder and one
    # for another folder; a task's agent adds a note and searches; it finds
    # the rule and its own note (unverified), not the other folder's rule.
    mem = lambda m, **p: call("deck.orch.memory." + m, dict(p, pane_id=pane))
    r = mem("add", scope="project", kind="rule", text="E2E-RULE build with the release profile")
    rule = r.get("result", {}).get("record")
    check(rule and rule["verified"] and rule["origin"] == {"by": "user"} and rule["scope"]["scope"] == "project",
          "the user keeps a rule for the project", r)
    other_dir = os.path.join(root, "elsewhere")
    os.makedirs(other_dir, exist_ok=True)
    mem("add", scope="project", project=other_dir, kind="rule", text="E2E-OTHER build elsewhere differently")
    r = mem("add", scope="user", kind="fact", text="the key is sk-ant-" + "a" * 40)
    check(r.get("error", {}).get("code") == "invalid_params" and "credential" in r["error"]["message"],
          "a credential is not kept in memory", r)
    t4 = task("create", pane_id=pane, goal="remember")["result"]["task"]
    t4id = t4["spec"]["id"]
    tools("grant", task_id=t4id, tools=["deck_memory_search", "deck_memory_note"])
    n_calls = len([l for l in open(log_path) if l.startswith("MCP CALL ")])
    task("start", task_id=t4id, version=t4["version"])
    t4 = task_until(t4id, lambda t: not flight(t))
    check(t4 and t4["state"]["state"] == "done", "the task with memory calls ends", t4)
    mcalls = [json.loads(l.rstrip(NL).split(" ", 3)[3]) for l in open(log_path) if l.startswith("MCP CALL ")][n_calls:]
    note = mcalls[0].get("structuredContent", {}) if mcalls else {}
    check(note.get("verified") is False and note.get("kind") == "note", "the agent's note is kept unverified", mcalls[:1])
    found = mcalls[1].get("structuredContent", {}) if len(mcalls) > 1 else {}
    texts = [(x["text"], x["verified"]) for x in found.get("records", [])]
    check(texts == [("E2E-RULE build with the release profile", True), ("E2E-NOTE the build needs zig", False)],
          "the search finds the rule first and the note marked unverified, not the other folder's rule", found)
    lst = mem("list")["result"]["records"]
    agent_note = [x for x in lst if x["text"].startswith("E2E-NOTE")]
    check(agent_note and agent_note[0]["origin"] == {"by": "agent", "task": t4id},
          "the note names the task that wrote it", agent_note)
    r = mem("confirm", id=agent_note[0]["id"], version=agent_note[0]["version"], kind="fact")
    check(r.get("result", {}).get("record", {}).get("verified") is True, "the user confirms the note as a fact", r)
    rec = r["result"]["record"]
    r = mem("delete", id=rec["id"], version=rec["version"])
    check(r.get("result", {}).get("deleted") == rec["id"]
          and not any(x["id"] == rec["id"] for x in mem("list")["result"]["records"]), "the user deletes it", r)
    mdirs = [dp for dp, ds, _ in os.walk(root) if os.path.basename(dp) == "memory" and "texts" in ds]
    # The journal and the texts (the store's lock file is held open).
    blob = "".join(open(os.path.join(dp, f), encoding="utf-8", errors="replace").read()
                   for m in mdirs for dp, _, fs in os.walk(m) for f in fs if f != "lock")
    check(len(mdirs) == 1 and "E2E-NOTE" not in blob and "E2E-RULE" in blob,
          "a deleted record's text is erased from disk", mdirs)
    ml = tools("log", task_id=t4id)["result"]
    check(not any("E2E-NOTE" in json.dumps(e) or "build" in json.dumps(e) for e in ml["entries"]),
          "the call journal keeps no memory text", ml["entries"])

    # Deck's MCP server with no task on the pane refuses.
    cfg = json.loads(mcp_args.split("--mcp-config ", 1)[1].split(" --allowedTools", 1)[0])["mcpServers"]["netrunner_deck"]
    lines = [json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                         "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "e2e", "version": "0"}}}),
             json.dumps({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
                         "params": {"name": "deck_check", "arguments": {"check_id": "smoke"}}})]
    p = subprocess.run([cfg["command"]] + cfg["args"], **NO_WINDOW, input=NL.join(lines) + NL, capture_output=True,
                       text=True, timeout=30, env=env)
    out = [json.loads(l) for l in p.stdout.splitlines() if l.strip()]
    res = out[-1].get("result", {}) if out else {}
    check(res.get("isError") is True and "no Deck task" in res["content"][0]["text"],
          "with no task on the pane a call is refused", p.stdout)
    r = tools("enable", pane_id=pane, enabled=False)
    for _ in range(60):
        agents = call("deck.agent.list")["result"]["agents"]
        runs = [l for l in open(log_path) if l.startswith("ARGS ") and not l.startswith("ARGS auth")]
        if "--mcp-config" not in runs[-1] and agents and agents[0]["connected"]:
            break
        time.sleep(0.5)
    check("--mcp-config" not in runs[-1], "turned off, the agent runs without Deck's tools", runs[-1])

    # 8d. A workflow (OR-05): three sessions on one folder, a defect caught
    # by Deck's check, then by the critic with evidence, rejected by the
    # judge, fixed, checked again and approved on the current revision.
    def new_pane(known):
        call("workspace.create", {"cwd": os.path.join(root, "work")})
        for _ in range(60):
            for a in call("deck.agent.list")["result"]["agents"]:
                if a["pane_id"] not in known and a["connected"] and a["session_id"] and billing(a["pane_id"])["agent_version"]:
                    return a["pane_id"]
            time.sleep(0.5)
        return None
    critic = new_pane({pane})
    judge = new_pane({pane, critic})
    check(critic and judge, "two more sessions on the same folder are up", (critic, judge))
    prog = ["findstr", "GOOD", "result.txt"] if WINDOWS else ["grep", "-q", "GOOD", "result.txt"]
    tools("check.set", check={"id": "has-good", "program": prog[0], "args": prog[1:], "timeout_ms": 30000})
    wfc = lambda m, **p: call("deck.orch.workflow." + m, p)
    r = wfc("create", goal="put a GOOD value in result.txt", rules=["no other files"], profile="orchestrated",
            panes={"executor": pane, "critic": pane}, files=["result.txt"], checks=["has-good"])
    check(r.get("error", {}).get("code") == "invalid_params", "two roles in one session are refused", r)
    before = len(sent_texts())
    r = wfc("create", goal="put a GOOD value in result.txt", rules=["no other files"], profile="orchestrated",
            panes={"executor": pane, "critic": critic, "judge": judge}, files=["result.txt"], checks=["has-good"],
            budgets={"max_rounds": 3})
    wf = r.get("result", {}).get("workflow")
    check(wf is not None, "an orchestrated workflow is created", r)
    end = time.time() + 90
    while wf and time.time() < end and wf["stage"]["stage"] != "finished":
        time.sleep(0.5)
        wf = wfc("get", workflow_id=wf["spec"]["id"])["result"]["workflow"]
    check(wf and wf["stage"] == {"stage": "finished", "outcome": "approved",
                                 "reason": "checks passed and the judge approved revision " + wf["rounds"][-1]["revision"]},
          "the workflow ends approved on the current revision", wf and wf["stage"])
    rounds = wf["rounds"] if wf else []
    check(len(rounds) == 3 and rounds[0]["critic"] is None and "failed checks: has-good" in rounds[0]["outcome"],
          "round 1: the failing check sent it back without a critic or judge turn", rounds[:1])
    f = rounds[1]["findings"] if len(rounds) > 1 else None
    check(f and [x["proven"] for x in f] == [True, False] and "the judge rejected it" in rounds[1]["outcome"],
          "round 2: the critic's quoted defect is proven, the made-up one not; the judge rejects", rounds[1:2])
    check(len(rounds) == 3 and rounds[2]["findings"] == [] and rounds[2]["verdict"]["approve"],
          "round 3: no findings, approved", rounds[2:])
    texts = sent_texts()[before:]
    check(len(texts) == 7, "seven role turns, one per task", len(texts))
    crit = [t for t in texts if t.startswith("You are the critic")]
    check(crit and not any("EXEC-ANSWER" in t for t in crit) and "[proven]" not in crit[0],
          "the critic never sees the executor's conversation", crit[:1])
    fix = [t for t in texts if t.startswith("You are the executor") and "round 3" in t]
    check(fix and "a bug is left" in fix[0] and "the bug is still there" in fix[0] and "made up" not in fix[0],
          "the fix round gets the proven finding and the judge's reason, not the unproven one", fix[:1])
    tasks_by_role = {}
    for rd in rounds:
        for role in ("executor", "critic", "judge"):
            if rd[role]:
                tasks_by_role.setdefault(role, set()).add(task("get", task_id=rd[role])["result"]["task"]["spec"]["pane"])
    check(tasks_by_role == {"executor": {pane}, "critic": {critic}, "judge": {judge}},
          "each role ran in its own session", tasks_by_role)
    turns = wfc("get", workflow_id=wf["spec"]["id"])["result"]["turns"]
    check(turns == {"executor": 3, "critic": 2, "judge": 2}, "the turns each role used are reported", turns)
    r = wfc("create", goal="say hi", profile="minimal", panes={"executor": pane})
    wm = r["result"]["workflow"]
    for _ in range(60):
        wm = wfc("get", workflow_id=wm["spec"]["id"])["result"]["workflow"]
        if wm["stage"]["stage"] == "finished":
            break
        time.sleep(0.5)
    check(wm["stage"]["outcome"] == "answered" and wm["rounds"][0]["critic"] is None and len(wm["rounds"]) == 1,
          "a minimal workflow is one task, no critic or judge", wm["stage"])

    # 8e. The queue (OR-06): three sessions on one workspace run one task at
    # a time; the higher priority goes first; a dependency waits for its
    # job; a cancelled job skips its dependents and sends nothing.
    qc = lambda m, **p: call("deck.orch.queue." + m, p)
    check(qc("limits")["result"]["limits"]["per_workspace"] == 1, "one task per workspace by default")
    before = len(sent_texts())
    blocker = task("create", pane_id=pane, goal="Q-BLOCKER")["result"]["task"]
    task("start", task_id=blocker["spec"]["id"], version=blocker["version"])
    task_until(blocker["spec"]["id"], lambda t: any(e["detail"] == "Read" for e in t["events"]))
    def queued(p, goal, **kw):
        t = task("create", pane_id=p, goal=goal)["result"]["task"]
        r = qc("enqueue", task_id=t["spec"]["id"], **kw)
        return t, r.get("result", {}).get("job"), r
    hand = task("create", pane_id=critic, goal="Q-BY-HAND")["result"]["task"]
    r = task("start", task_id=hand["spec"]["id"], version=hand["version"])
    check(r.get("error", {}).get("code") == "busy" and "workspace" in r["error"]["message"],
          "a task started by hand waits for its folder too", r)
    task("cancel", task_id=hand["spec"]["id"], version=hand["version"])
    t_low, j_low, _ = queued(critic, "Q-LOW", priority=1)
    t_high, j_high, _ = queued(judge, "Q-HIGH", priority=9)
    t_dep, j_dep, _ = queued(pane, "Q-DEP", priority=9, after=[j_high["spec"]["id"]])
    t_c0, j_c0, _ = queued(critic, "Q-CANCELLED", priority=0)
    t_c1, j_c1, _ = queued(judge, "Q-SKIPPED", priority=0, after=[j_c0["spec"]["id"]])
    check(all([j_low, j_high, j_dep, j_c0, j_c1]), "five jobs are queued")
    r = task("start", task_id=t_low["spec"]["id"], version=t_low["version"])
    check(r.get("error", {}).get("code") == "invalid_state", "a queued task is started by the queue only", r)
    r = qc("enqueue", task_id=blocker["spec"]["id"])
    check(r.get("error", {}).get("code") == "invalid_state", "a started task does not join the queue", r)
    time.sleep(1.5)
    jobs = {j["spec"]["id"]: j for j in qc("list")["result"]["jobs"]}
    check(all(jobs[j["spec"]["id"]]["state"]["state"] == "waiting" for j in (j_low, j_high, j_c0))
          and "workspace" in (jobs[j_high["spec"]["id"]]["why"] or ""),
          "while the user's task runs, the queue waits for the workspace", [(j["spec"]["id"][-2:], j["spec"]["workspace"], j["state"], j["why"]) for j in jobs.values()])
    check(jobs[j_dep["spec"]["id"]]["why"] == "waits for " + j_high["spec"]["id"], "a dependency waits for its job",
          jobs[j_dep["spec"]["id"]])
    qc("cancel", job_id=j_c0["spec"]["id"], version=jobs[j_c0["spec"]["id"]]["version"])
    def job_end(j, wait=40):
        end = time.time() + wait
        while time.time() < end:
            x = {k["spec"]["id"]: k for k in qc("list")["result"]["jobs"]}[j["spec"]["id"]]
            if x["state"]["state"] == "ended":
                return x
            time.sleep(0.5)
        return x
    ends = {n: job_end(j) for n, j in (("high", j_high), ("low", j_low), ("dep", j_dep), ("c0", j_c0), ("c1", j_c1))}
    check({n: e["state"].get("how") for n, e in ends.items()} == {"high": "done", "low": "done", "dep": "done", "c0": "cancelled", "c1": "skipped"},
          "every job ended as expected", {n: e["state"] for n, e in ends.items()})
    goals = [t for t in sent_texts()[before:] if t.startswith("Q-")]
    check(goals == ["Q-BLOCKER", "Q-HIGH", "Q-LOW", "Q-DEP"] or goals == ["Q-BLOCKER", "Q-HIGH", "Q-DEP", "Q-LOW"],
          "one at a time, higher priority first, nothing sent for the cancelled and the skipped", goals)
    check(task("get", task_id=t_c0["spec"]["id"])["result"]["task"]["state"]["state"] == "cancelled",
          "a cancelled job's task is cancelled")

    # 9. Cancelling a running task.
    t = task("create", pane_id=pane, goal="long task")["result"]["task"]
    t = task("start", task_id=t["spec"]["id"], version=t["version"])["result"]["task"]
    t = task_until(t["spec"]["id"], lambda t: any(e["detail"] == "Read" for e in t["events"]))
    r = call("deck.orch.cancel", {"pane_id": pane})
    check(r.get("error", {}).get("code") == "busy", "the pane's turn cancel points to the task", r)
    r = task("cancel", task_id=t["spec"]["id"], version=t["version"])
    check(r.get("result", {}).get("task", {}).get("state", {}).get("state") == "cancelling", "cancel is accepted", r)
    t = task_until(t["spec"]["id"], lambda t: not flight(t))
    check(t and t["state"] == {"state": "cancelled", "confirmed": True}, "the agent confirmed the interrupt", t)

    # 10. The server is replaced mid-turn: the task is reconciled with the
    # session, not sent again. Unix: a live handoff (self-update) keeps the
    # panes, so the turn is followed to its end. Windows: the server owns
    # the panes' consoles; a restart replaces the agent and the turn's
    # outcome is unknown and stays so.
    before = len(sent_texts())
    t = task("create", pane_id=pane, goal="survive a restart")["result"]["task"]
    # Started by the queue: the restart must not start it twice either.
    jr = qc("enqueue", task_id=t["spec"]["id"])["result"]["job"]
    task_until(t["spec"]["id"], lambda t: any(e["detail"] == "Grep" for e in t["events"]))
    if WINDOWS:
        call("server.stop")
        try:
            server.wait(20)
        except Exception:
            server.kill()
        server = start_server()
    else:
        r = call("server.live_handoff", {"import_exe": exe})
        check("result" in r, "the server hands its panes over to a new process", r)
        time.sleep(1)
    wait_server()
    for _ in range(60):
        agents = call("deck.agent.list")["result"]["agents"]
        if agents and agents[0]["connected"]:
            break
        time.sleep(0.5)
    t = task_until(t["spec"]["id"], lambda t: not flight(t), wait=30)
    if WINDOWS:
        check(t and t["state"]["state"] == "uncertain",
              "after the restart replaced the agent the task is uncertain, not done", t)
        r = task("recover", task_id=t["spec"]["id"], version=t["version"], action="abandon")
        check(r.get("result", {}).get("task", {}).get("state", {}).get("state") == "failed",
              "the user can abandon an uncertain task", r)
    else:
        check(t and t["state"].get("answer") == "after restart",
              "after the handoff the task follows the same turn to its end", t)
    check(len(sent_texts()) - before == 1, "the goal was sent once across the restart", sent_texts()[before:])
    jx = job_end(jr, wait=20)
    check(jx["starts"] == 1 and jx["state"].get("how") == ("failed" if WINDOWS else "done"),
          "the queue followed the task across the restart and started it once", jx)
finally:
    try:
        call("server.stop")
    except Exception:
        pass
    # Pane hosts, their consoles and agents outlive a stopped server: end
    # everything this run started (all of it runs from the scratch folder).
    end_tree(root, STARTED)
    try:
        server.wait(20)
    except Exception:
        server.kill()

print(f"\n{len(failures)} failed" if failures else "\nall checks passed")
sys.exit(1 if failures else 0)
