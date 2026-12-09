#!/usr/bin/env python3
"""Opt-in check of deck.orch.* against the real Claude Code, on the user's
subscription. A few short turns; never run by CI.

    python3 orch_smoke_real.py <deck-server> <scratch-dir> --user-confirmed-credits-off

Only with the user's permission for real turns and their word that extra
usage / usage credits are off for the account (claude.ai Settings → Usage);
the flag records that this was asked. The server runs on its own session
with config and state under <scratch-dir>; the agent works in folders under
<scratch-dir> only. `claude` is the one on PATH, signed in as the user.
ANTHROPIC_* and CLAUDE_CODE_USE_* are removed, so it cannot reach an API
key, a proxy or a cloud provider. Nothing is sent unless the billing check
says `subscription`.

What it checks: a task's answer from the real agent becomes the context's
state; a file is linked by reference; a follow-up task in a new session
(a second workspace, a new agent) starts from the handoff alone and can
answer from it; Deck's tools reach the agent over MCP; an orchestrated
workflow (executor, check, critic, judge in three sessions) reaches an
approval Deck checked (`--workflow-only` runs just that). It reports what the agent said about usage, or unknown.
"""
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

if "--user-confirmed-credits-off" not in sys.argv:
    sys.exit("refused: run only with the user's OK and their word that usage credits are off "
             "(--user-confirmed-credits-off)")
exe, root = (os.path.abspath(a) for a in sys.argv[1:3])
WINDOWS = os.name == "nt"
SESSION = "orch-real"
# Only the workflow (step 4): fewer turns when only it changed.
WORKFLOW_ONLY = "--workflow-only" in sys.argv

shutil.rmtree(root, ignore_errors=True)
for d in ("work-a", "work-b"):
    os.makedirs(os.path.join(root, d))
# The server runs as a copy in the scratch folder: stopping its pane
# hosts by path afterwards cannot touch another deck-server.
os.makedirs(os.path.join(root, "server-bin"), exist_ok=True)
exe = shutil.copy(exe, os.path.join(root, "server-bin", os.path.basename(exe)))
open(os.path.join(root, "work-a", "notes.md"), "w", newline="").write(
    "# Notes\nThe release codename is BLUE-HERON.\n")

env = {k: v for k, v in os.environ.items()
       if not k.startswith(("ANTHROPIC_", "CLAUDE_CODE_USE_"))}
env.update({
    "XDG_CONFIG_HOME": os.path.join(root, "config"),
    "XDG_STATE_HOME": os.path.join(root, "state"),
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
        except (OSError, TypeError):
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


def task(method, **params):
    return call("deck.orch.task." + method, params)


def task_until(task_id, cond, wait):
    end = time.time() + wait
    t = None
    while time.time() < end:
        t = task("get", task_id=task_id).get("result", {}).get("task")
        if t and cond(t):
            return t
        time.sleep(1)
    return t


def pane_for(cwd, known):
    call("workspace.create", {"cwd": cwd})
    for _ in range(120):
        for a in call("deck.agent.list")["result"]["agents"]:
            if a["pane_id"] not in known and a["connected"] and a["session_id"]:
                b = call("deck.orch.billing", {"pane_id": a["pane_id"]})["result"]["billing"]
                if b["agent_version"]:
                    return a["pane_id"]
        time.sleep(0.5)
    return None


flight = lambda t: t["state"]["state"] in ("queued", "running", "waiting_permission", "cancelling", "recovering")
server = subprocess.Popen([exe, "--foreground", "--session", SESSION], **NO_WINDOW, env=env,
                          stdout=open(os.path.join(root, "server.out"), "a"), stderr=subprocess.STDOUT)
try:
    for _ in range(120):
        try:
            if sock():
                call("pane.list")
                break
        except OSError:
            pass
        time.sleep(0.5)
    pane_a = pane_for(os.path.join(root, "work-a"), set())
    if not check(pane_a is not None, "a headless Claude pane is up in the scratch folder"):
        sys.exit(1)
    b = call("deck.orch.billing", {"pane_id": pane_a})["result"]["billing"]
    print(f"     agent {b['agent_version']}, plan {b['plan']}, account {b['identity']}")
    if not b["identity"] or b["mode"] == "refused":
        sys.exit(f"ABORT before any turn: billing is {b['mode']} ({b['reasons']}); nothing was sent")
    # The user's word, recorded for this account (the hashed identity).
    call("deck.orch.confirm_credits_off", {"identity": b["identity"], "off": True})
    b = call("deck.orch.billing", {"pane_id": pane_a})["result"]["billing"]
    if b["mode"] != "subscription":
        sys.exit(f"ABORT before any turn: billing is {b['mode']} ({b['reasons']}); nothing was sent")
    check(True, "billing is subscription")

    pane_b = None
    if not WORKFLOW_ONLY:
        # 1. A task on the real agent; its answer becomes the context's state.
        goal = ("Reply with exactly one word: PONG. Do not use any tools.")
        t = task("create", pane_id=pane_a, goal=goal, max_turns=1)["result"]["task"]
        task("start", task_id=t["spec"]["id"], version=t["version"])
        started = time.time()
        t = task_until(t["spec"]["id"], lambda t: not flight(t), wait=180)
        if t["state"]["state"] == "waiting_subscription":
            # The agent said the limit is reached: the task waits, nothing more
            # is sent. That is the expected behaviour; the rest needs a reset.
            print(f"STOP the subscription's limit is reached: {t['state']}; no further turns")
            sys.exit(2)
        check(t["state"]["state"] == "done" and "PONG" in t["state"].get("answer", ""),
              f"the real agent answered the task ({time.time() - started:.1f} s)", t["state"])
        tid = t["spec"]["id"]
        v = None
        for _ in range(20):
            v = call("deck.orch.context.get", {"task_id": tid}).get("result")
            if v and v["context"]["state"]:
                break
            time.sleep(0.5)
        check(v and v["context"]["state"]["source"]["kind"] == "agent" and "PONG" in v["context"]["state"]["text"],
              "the answer became the context's state", v and v["context"]["state"])
        print(f"     task 1 usage: in {v['metrics']['input_tokens']}, out {v['metrics']['output_tokens']}")
        r = call("deck.orch.context.edit", {"task_id": tid, "base": v["context"]["revision"],
                                            "changes": [{"op": "add_decision", "text": "answers are one line"}]})
        check("result" in r, "the user adds a decision", r)
        r = call("deck.orch.artifact.register", {"task_id": tid, "path": "notes.md"})
        check("result" in r, "a file is linked by reference", r)

        # 2. A new session (second workspace, new agent) from the handoff only.
        pane_b = pane_for(os.path.join(root, "work-b"), {pane_a})
        if not check(pane_b is not None, "a second Claude pane is up (a new session)"):
            sys.exit(1)
        h = call("deck.orch.context.get", {"task_id": tid})["result"]["handoff"]
        print(f"     handoff: {h['bytes']} bytes, files {h['artifacts']} ({h['artifact_bytes']} bytes)")
        t2 = task("create", pane_id=pane_b, handoff_from=tid, max_turns=1,
                  goal="Without using any tools, reply with only the path of the file listed in the handoff.")
        t2 = t2["result"]["task"]
        task("start", task_id=t2["spec"]["id"], version=t2["version"])
        started = time.time()
        t2 = task_until(t2["spec"]["id"], lambda t: not flight(t), wait=180)
        check(t2["state"]["state"] == "done" and "notes.md" in t2["state"].get("answer", ""),
              f"the new session answered from the handoff ({time.time() - started:.1f} s)", t2["state"])
        c2 = call("deck.orch.context.get", {"task_id": t2["spec"]["id"]})["result"]
        check([n["text"] for n in c2["context"]["decisions"]] == ["answers are one line"],
              "the follow-up task kept the user's decision", c2["context"]["decisions"])
        print(f"     task 2 usage: in {c2['metrics']['input_tokens']}, out {c2['metrics']['output_tokens']}")

        # 3. Deck's tools (OR-04) through the real agent's MCP client: a check
        # granted to the task runs; nothing else is offered without a prompt.
        prog = ["cmd", "/C", "echo DECK-CHECK-OK"] if WINDOWS else ["sh", "-c", "echo DECK-CHECK-OK"]
        r = call("deck.orch.tools.check.set", {"check": {"id": "smoke", "program": prog[0], "args": prog[1:]}})
        check("result" in r, "the user defines a check", r)
        t3 = task("create", pane_id=pane_a, max_turns=1,
                  goal="Call the deck_check tool with check_id \"smoke\" and reply with only its stdout.")["result"]["task"]
        r = call("deck.orch.tools.grant", {"task_id": t3["spec"]["id"], "tools": ["deck_check"], "checks": ["smoke"]})
        check("result" in r, "the check is granted to the task", r)
        call("deck.orch.tools.enable", {"pane_id": pane_a, "enabled": True})
        for _ in range(120):
            a = [x for x in call("deck.agent.list")["result"]["agents"] if x["pane_id"] == pane_a]
            b = call("deck.orch.billing", {"pane_id": pane_a})["result"]["billing"]
            if a and a[0]["connected"] and b["agent_version"] and b["mode"] == "subscription":
                break
            time.sleep(0.5)
        time.sleep(2)
        task("start", task_id=t3["spec"]["id"], version=t3["version"])
        started = time.time()
        t3 = task_until(t3["spec"]["id"], lambda t: not flight(t), wait=180)
        lg = call("deck.orch.tools.log", {"task_id": t3["spec"]["id"]})["result"]
        print(f"     tool calls: {lg['summary']}")
        check(t3["state"]["state"] == "done" and "DECK-CHECK-OK" in t3["state"].get("answer", "")
              and lg["summary"]["done"] >= 1,
              f"the real agent ran the granted check through Deck's MCP server ({time.time() - started:.1f} s)",
              t3["state"])

    # 4. A managed workflow (OR-05) on the real agent: executor, Deck's
    # check, critic and judge, each its own session in one folder.
    work_c = os.path.join(root, "work-c")
    os.makedirs(work_c, exist_ok=True)
    ex = pane_for(work_c, {pane_a, pane_b})
    cr = pane_for(work_c, {pane_a, pane_b, ex})
    jd = pane_for(work_c, {pane_a, pane_b, ex, cr})
    if not check(ex and cr and jd, "three sessions are up in one folder", (ex, cr, jd)):
        sys.exit(1)
    # The executor may edit files in the scratch folder without asking.
    r = call("deck.agent.set", {"pane_id": ex, "permission_mode": "acceptEdits"})
    check("result" in r, "the executor's session accepts edits", r)
    prog = ["findstr", "GOOD", "result.txt"] if WINDOWS else ["grep", "-q", "GOOD", "result.txt"]
    call("deck.orch.tools.check.set", {"check": {"id": "has-good", "program": prog[0], "args": prog[1:]}})
    r = call("deck.orch.workflow.create", {
        "goal": "Create the file result.txt in the current folder containing exactly one line: GOOD",
        "rules": ["create no other files"], "profile": "orchestrated",
        "panes": {"executor": ex, "critic": cr, "judge": jd}, "files": ["result.txt"],
        "checks": ["has-good"], "budgets": {"max_rounds": 2}})
    wf = r.get("result", {}).get("workflow")
    check(wf is not None, "an orchestrated workflow is created", r)
    started = time.time()
    end = started + 900
    asked = None
    while wf and time.time() < end and wf["stage"]["stage"] not in ("finished", "waiting"):
        time.sleep(2)
        g = call("deck.orch.workflow.get", {"workflow_id": wf["spec"]["id"]})["result"]
        wf = g["workflow"]
        # A role waiting for a permission waits for the user: nobody here
        # answers it. Report it instead of waiting out the budget.
        if (g.get("active") or {}).get("state") == "waiting_permission":
            asked = asked or time.time()
            if time.time() - asked > 60:
                check(False, "no role stops for a permission", (wf["stage"], g["active"]))
                call("deck.orch.workflow.cancel", {"workflow_id": wf["spec"]["id"], "version": wf["version"]})
                sys.exit(1)
        else:
            asked = None
    if wf and wf["stage"]["stage"] == "waiting":
        call("deck.orch.workflow.cancel", {"workflow_id": wf["spec"]["id"], "version": wf["version"]})
        print(f"STOP the subscription's limit is reached: {wf['stage']}; the workflow is cancelled")
        sys.exit(2)
    view = call("deck.orch.workflow.get", {"workflow_id": wf["spec"]["id"]})["result"]
    for rd in wf["rounds"]:
        print(f"     round {rd['n']}: revision {rd['revision']}, checks {[(c['id'], c['passed']) for c in rd['checks']]}, "
              f"findings {[(f['id'], f['proven']) for f in rd['findings'] or []]}, "
              f"verdict {rd['verdict'] and (rd['verdict']['approve'], rd['verdict']['revision'])}, {rd['outcome']}")
    print(f"     turns {view['turns']}, {time.time() - started:.0f} s")
    check(wf["stage"] == {"stage": "finished", "outcome": "approved", "reason": wf["stage"].get("reason")},
          "the real roles reached an approval Deck checked", wf["stage"])
    last = wf["rounds"][-1]
    check(last["verdict"] and last["verdict"]["revision"] == last["revision"]
          and all(c["passed"] for c in last["checks"]),
          "the approval names the checked revision and every check passed", last)

    cfg = env["XDG_CONFIG_HOME"]
    dumped = ""
    for d, _, files in os.walk(cfg):
        for f in files:
            if f.endswith((".jsonl", ".json")) and "orchestrator" in d:
                dumped += open(os.path.join(d, f), encoding="utf-8", errors="replace").read()
    check("@" not in dumped, "no e-mail address in the orchestrator's files")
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
