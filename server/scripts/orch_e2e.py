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
    return subprocess.Popen([exe, "--foreground", "--session", SESSION], env=env,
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
    check(names == ["deck_artifacts", "deck_artifact_read", "deck_check"], "the catalog lists Deck's tools", names)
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
          and "--allowedTools mcp__netrunner_deck__deck_artifacts,mcp__netrunner_deck__deck_artifact_read,mcp__netrunner_deck__deck_check" in mcp_args,
          "the agent restarts on the same conversation with Deck's MCP server", mcp_args)
    before = len(sent_texts())
    t3 = task("start", task_id=t3id, version=t3["version"])["result"]["task"]
    t3 = task_until(t3id, lambda t: not flight(t))
    check(t3 and t3["state"]["state"] == "done", "the task with tool calls ends", t3)
    mcp = [l.rstrip(NL) for l in open(log_path) if l.startswith("MCP ")]
    check(mcp and mcp[0] == "MCP LIST deck_artifacts,deck_artifact_read,deck_check",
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
    # Deck's MCP server with no task on the pane refuses.
    cfg = json.loads(mcp_args.split("--mcp-config ", 1)[1].split(" --allowedTools", 1)[0])["mcpServers"]["netrunner_deck"]
    lines = [json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                         "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "e2e", "version": "0"}}}),
             json.dumps({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
                         "params": {"name": "deck_check", "arguments": {"check_id": "smoke"}}})]
    p = subprocess.run([cfg["command"]] + cfg["args"], input=NL.join(lines) + NL, capture_output=True,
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
    task("start", task_id=t["spec"]["id"], version=t["version"])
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
finally:
    try:
        call("server.stop")
    except Exception:
        pass
    try:
        server.wait(20)
    except Exception:
        server.kill()
    # Pane hosts outlive a stopped server: end ours (and their agents).
    if WINDOWS:
        subprocess.run(["powershell", "-NoProfile", "-Command",
                        "Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -in @('%s','%s') } | "
                        "ForEach-Object { Stop-Process -Id $_.ProcessId -Force -EA 0 }" % (exe, claude)])
    else:
        subprocess.run(["pkill", "-f", claude])
        subprocess.run(["pkill", "-f", exe + " agent"])

print(f"\n{len(failures)} failed" if failures else "\nall checks passed")
sys.exit(1 if failures else 0)
