#!/usr/bin/env python3
"""Opt-in check of deck.orch.* against the real Claude Code, on the user's
subscription. Two short turns; never run by CI.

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
answer from it. It reports what the agent said about usage, or unknown.
"""
import json
import os
import shutil
import socket
import subprocess
import sys
import time

if "--user-confirmed-credits-off" not in sys.argv:
    sys.exit("refused: run only with the user's OK and their word that usage credits are off "
             "(--user-confirmed-credits-off)")
exe, root = (os.path.abspath(a) for a in sys.argv[1:3])
WINDOWS = os.name == "nt"
SESSION = "orch-real"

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
server = subprocess.Popen([exe, "--foreground", "--session", SESSION], env=env,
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
    try:
        server.wait(20)
    except Exception:
        server.kill()
    # Pane hosts (and their agents) outlive a stopped server: end ours.
    if WINDOWS:
        subprocess.run(["powershell", "-NoProfile", "-Command",
                        "Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -eq '%s' } | "
                        "ForEach-Object { Stop-Process -Id $_.ProcessId -Force -EA 0 }" % exe])
    else:
        subprocess.run(["pkill", "-f", exe + " agent"])

print(f"\n{len(failures)} failed" if failures else "\nall checks passed")
sys.exit(1 if failures else 0)
