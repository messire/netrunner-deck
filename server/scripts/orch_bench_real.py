#!/usr/bin/env python3
"""Opt-in benchmark of Deck's orchestration against a baseline, on the real
Claude Code and the user's subscription. Many real turns; never run by CI.

    python3 orch_bench_real.py <deck-server> <scratch-dir> --user-confirmed-credits-off [--repeats N]

Run only with the user's permission for real turns and their word that
extra usage / usage credits are off (the flag records that this was asked).
Like orch_smoke_real.py: its own server session under <scratch-dir>, the
agent works only in folders under it, ANTHROPIC_* and CLAUDE_CODE_USE_*
removed, nothing sent unless the billing check says `subscription`.

Four controlled tasks (a failing test, a large log, a slow build, a task in
several parts), each run in a fresh copy of its folder:
- baseline: Deck's `minimal` workflow, one task for the executor and no
  checks, which is what the user gets by asking the agent once;
- orchestrated: executor, Deck's checks, critic and judge in three sessions.
Both modes: the same agent, model and settings (each session's default),
the same goal, files and permissions (edits allowed; Bash, web and
subagents denied by the folder's project settings, so neither mode can run
anything itself and nobody is asked), the same turn budget per role.

After each run the script itself runs the task's checks in the folder: that
is the independent verdict, whatever the workflow said. Metrics: success,
duration, turns per role, the usage the agent reported (input that is not
from the cache, and output; unknown when not reported), Deck's handoff and
artifact bytes, stops on the limit, permission waits. Results go to
<scratch-dir>/bench.json and a table on stdout.
"""
import hashlib
import json
import os
import random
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
REPEATS = int(sys.argv[sys.argv.index("--repeats") + 1]) if "--repeats" in sys.argv else 3
ONLY = sys.argv[sys.argv.index("--only") + 1].split(",") if "--only" in sys.argv else None
WINDOWS = os.name == "nt"
SESSION = "orch-bench"
PY = sys.executable

shutil.rmtree(root, ignore_errors=True)
os.makedirs(os.path.join(root, "server-bin"))
exe = shutil.copy(exe, os.path.join(root, "server-bin", os.path.basename(exe)))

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


sha = lambda p: hashlib.sha256(open(p, "rb").read()).hexdigest()


def write(folder, files):
    for rel, text in files.items():
        p = os.path.join(folder, rel)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        open(p, "w", encoding="utf-8", newline="\n").write(text)


SETTINGS = json.dumps({"permissions": {"deny": ["Bash", "WebFetch", "WebSearch", "Task"]}}, indent=1)


def fix_test(folder):
    write(folder, {
        "calc.py": (
            "def mean(xs):\n"
            "    if not xs:\n"
            "        raise ValueError(\"empty\")\n"
            "    return sum(xs) / (len(xs) - 1)\n\n\n"
            "def clamp(x, lo, hi):\n"
            "    return max(lo, min(x, hi))\n\n\n"
            "def median(xs):\n"
            "    s = sorted(xs)\n"
            "    m = len(s) // 2\n"
            "    return s[m] if len(s) % 2 else s[m - 1]\n"),
        "test_calc.py": (
            "from calc import mean, clamp, median\n\n"
            "assert mean([2, 4, 6]) == 4\n"
            "assert mean([5]) == 5\n"
            "assert clamp(15, 0, 10) == 10 and clamp(-1, 0, 10) == 0\n"
            "assert median([3, 1, 2]) == 2\n"
            "assert median([4, 1, 3, 2]) == 2.5\n"
            "print(\"OK\")\n"),
    })
    return {
        "goal": "The tests in test_calc.py fail. Fix the bugs in calc.py so that `python test_calc.py` prints OK. "
                "Do not change test_calc.py.",
        "files": ["calc.py"],
        "checks": [("tests", [PY, "test_calc.py"], 60_000)],
        "frozen": ["test_calc.py"],
    }


def big_log(folder):
    rnd = random.Random(7)
    lines, wanted = [], "R-" + str(rnd.randint(10000, 99999))
    services = ["auth", "cart", "search", "payment", "mail"]
    for i in range(12000):
        t = f"2026-11-0{1 + i // 3000} {i % 24:02d}:{i % 60:02d}:{(i * 7) % 60:02d}"
        req = "R-" + str(rnd.randint(10000, 99999))
        svc = rnd.choice(services)
        if i == 8731:
            lines.append(f"{t} ERROR payment charge failed: card declined req={wanted}")
        elif i % 997 == 0:
            lines.append(f"{t} ERROR cache backend timeout req={req}")
        elif i % 389 == 0:
            lines.append(f"{t} WARN payment charge retry req={req}")
        elif i % 211 == 0:
            lines.append(f"{t} ERROR search index stale req={req}")
        else:
            lines.append(f"{t} INFO {svc} handled in {rnd.randint(2, 900)}ms req={req}")
    digest = hashlib.sha256(wanted.encode()).hexdigest()
    write(folder, {
        "app.log": "\n".join(lines) + "\n",
        "check_answer.py": (
            "import hashlib, sys\n"
            "got = open('answer.txt', encoding='utf-8').read().strip()\n"
            f"sys.exit(0 if hashlib.sha256(got.encode()).hexdigest() == '{digest}' else 1)\n"),
    })
    return {
        "goal": "app.log is a service log. Exactly one payment failed with an ERROR. Write only that request's id "
                "(the req= value, like R-12345) into a new file answer.txt.",
        "files": ["answer.txt"],
        "checks": [("answer", [PY, "check_answer.py"], 60_000)],
        "frozen": ["app.log", "check_answer.py"],
    }


def slow_build(folder):
    write(folder, {
        "build.py": (
            "import json, os, sys, time\n\n"
            "cfg = json.load(open('config.json'))\n"
            "errors = []\n"
            "if cfg.get('target') not in ('debug', 'release'):\n"
            "    errors.append('target must be debug or release')\n"
            "if not isinstance(cfg.get('jobs'), int) or cfg['jobs'] < 1:\n"
            "    errors.append('jobs must be a whole number of at least 1')\n"
            "if not all(os.path.exists(os.path.join('src', p)) for p in cfg.get('inputs', [])) or not cfg.get('inputs'):\n"
            "    errors.append('inputs must name existing files in src/')\n"
            "print('compiling...', flush=True)\n"
            "time.sleep(20)  # the slow part of the build\n"
            "if errors:\n"
            "    print('build failed: config error', file=sys.stderr)\n"
            "    sys.exit(1)\n"
            "os.makedirs('dist', exist_ok=True)\n"
            "with open(os.path.join('dist', 'app.txt'), 'w') as out:\n"
            "    for p in cfg['inputs']:\n"
            "        out.write(open(os.path.join('src', p)).read())\n"
            "print('built dist/app.txt')\n"),
        "config.json": json.dumps({"target": "prod", "jobs": "4", "inputs": ["main.txt", "util.txt"]}, indent=2) + "\n",
        "src/main.txt": "main\n",
        "src/utils.txt": "utils\n",
    })
    return {
        "goal": "`python build.py` fails (it takes about 20 seconds before it reports why). Make the build pass by "
                "changing config.json only.",
        "files": ["config.json"],
        "checks": [("build", [PY, "build.py"], 120_000)],
        "frozen": ["build.py", "src/main.txt", "src/utils.txt"],
    }


def multi_part(folder):
    write(folder, {
        "textkit.py": (
            "def slugify(s):\n"
            "    \"\"\"Lower case; every run of characters that are not letters or digits becomes one '-';\n"
            "    no '-' at either end.\"\"\"\n"
            "    raise NotImplementedError\n\n\n"
            "def word_count(s):\n"
            "    \"\"\"A dict of lower-cased words (runs of letters) to how often each occurs.\"\"\"\n"
            "    raise NotImplementedError\n\n\n"
            "def truncate(s, n):\n"
            "    \"\"\"s itself if it has at most n characters; else its first n - 1 characters and '…'.\"\"\"\n"
            "    raise NotImplementedError\n"),
        "test_textkit.py": (
            "from textkit import slugify, word_count, truncate\n\n"
            "assert slugify('  Hello, World!  ') == 'hello-world'\n"
            "assert slugify('a--b__c') == 'a-b-c'\n"
            "assert word_count('The cat and the hat.') == {'the': 2, 'cat': 1, 'and': 1, 'hat': 1}\n"
            "assert word_count('') == {}\n"
            "assert truncate('abcdef', 4) == 'abc…' and truncate('abc', 3) == 'abc'\n"
            "print('OK')\n"),
        "README.md": "# textkit\n\nSmall text helpers.\n",
        "check_readme.py": (
            "import sys\n"
            "t = open('README.md', encoding='utf-8').read()\n"
            "u = t.split('## Usage', 1)[1] if '## Usage' in t else ''\n"
            "sys.exit(0 if all(f in u for f in ('slugify(', 'word_count(', 'truncate(')) else 1)\n"),
    })
    return {
        "goal": "Implement the three functions in textkit.py as their docstrings say, so that "
                "`python test_textkit.py` prints OK, and add a '## Usage' section to README.md with one example "
                "call for each of slugify, word_count and truncate. Do not change the test or check files.",
        "files": ["textkit.py", "README.md"],
        "checks": [("tests", [PY, "test_textkit.py"], 60_000), ("readme", [PY, "check_readme.py"], 60_000)],
        "frozen": ["test_textkit.py", "check_readme.py"],
    }


TASKS = {"fix-test": fix_test, "big-log": big_log, "slow-build": slow_build, "multi-part": multi_part}


def verify(folder, spec, frozen):
    """The script's own verdict: the checks pass and no protected file changed."""
    for _, argv, timeout in spec["checks"]:
        try:
            r = subprocess.run(argv, cwd=folder, capture_output=True, timeout=timeout / 1000, **NO_WINDOW)
        except subprocess.TimeoutExpired:
            return False, f"{argv[-1]} timed out"
        if r.returncode != 0:
            return False, f"{argv[-1]} exit {r.returncode}"
    changed = [p for p, h in frozen.items() if not os.path.exists(os.path.join(folder, p))
               or sha(os.path.join(folder, p)) != h]
    return (not changed), (f"changed {changed}" if changed else "checks pass")


def task_figures(task_id):
    c = call("deck.orch.context.get", {"task_id": task_id}).get("result")
    if not c:
        return None
    m = c["metrics"]
    return {"turns": m["turns"], "in": m["input_tokens"], "out": m["output_tokens"],
            "handoff_bytes": m["handoff_bytes"], "artifact_bytes": m["artifact_bytes"]}


def run_one(name, mode, rep, known):
    folder = os.path.join(root, "runs", f"{name}-{mode}-{rep}")
    os.makedirs(os.path.join(folder, ".claude"))
    open(os.path.join(folder, ".claude", "settings.json"), "w").write(SETTINGS)
    spec = TASKS[name](folder)
    frozen = {p: sha(os.path.join(folder, p)) for p in spec["frozen"]}
    panes = []
    for _ in range(3 if mode == "orchestrated" else 1):
        p = pane_for(folder, known | set(panes))
        if not p:
            return {"task": name, "mode": mode, "rep": rep, "error": "no session came up"}
        panes.append(p)
    for p in panes:
        b = call("deck.orch.billing", {"pane_id": p})["result"]["billing"]
        if b["mode"] != "subscription":
            sys.exit(f"ABORT before the run: billing is {b['mode']} ({b['reasons']}); nothing was sent")
    call("deck.agent.set", {"pane_id": panes[0], "permission_mode": "acceptEdits"})
    for cid, argv, timeout in spec["checks"]:
        call("deck.orch.tools.check.set", {"check": {"id": f"{name}-{cid}", "program": argv[0], "args": argv[1:],
                                                     "timeout_ms": timeout}})
    params = {"goal": spec["goal"], "files": spec["files"],
              "budgets": {"max_rounds": 3, "role_turns": 2, "max_duration_ms": 1_800_000}}
    if mode == "orchestrated":
        params.update(profile="orchestrated", checks=[f"{name}-{c[0]}" for c in spec["checks"]],
                      panes={"executor": panes[0], "critic": panes[1], "judge": panes[2]})
    else:
        params.update(profile="minimal", panes={"executor": panes[0]})
    r = call("deck.orch.workflow.create", params)
    wf = r.get("result", {}).get("workflow")
    if not wf:
        return {"task": name, "mode": mode, "rep": rep, "error": f"not created: {r}"}
    started = time.time()
    asked, waits = None, 0
    while time.time() < started + 1800 and wf["stage"]["stage"] not in ("finished", "waiting"):
        time.sleep(2)
        g = call("deck.orch.workflow.get", {"workflow_id": wf["spec"]["id"]})["result"]
        wf = g["workflow"]
        if (g.get("active") or {}).get("state") == "waiting_permission":
            if asked is None:
                asked, waits = time.time(), waits + 1
            elif time.time() - asked > 60:
                break
        else:
            asked = None
    took = time.time() - started
    g = call("deck.orch.workflow.get", {"workflow_id": wf["spec"]["id"]})["result"]
    wf = g["workflow"]
    stage = wf["stage"]
    if stage["stage"] not in ("finished",):
        call("deck.orch.workflow.cancel", {"workflow_id": wf["spec"]["id"], "version": wf["version"]})
    tasks = [t for rd in wf["rounds"] for t in (rd.get("executor"), rd.get("critic"), rd.get("judge")) if t]
    figs = [f for f in (task_figures(t) for t in tasks) if f]
    ok, why = verify(folder, spec, frozen)
    for p in panes:
        call("pane.close", {"pane_id": p})
    known |= set(panes)

    def total(key):
        vals = [f[key] for f in figs]
        return {"known": sum(v["known"] for v in vals), "complete": all(v["complete"] for v in vals) and bool(vals)}

    return {
        "task": name, "mode": mode, "rep": rep, "passed": ok, "verdict": why,
        "outcome": stage.get("outcome") or stage["stage"], "reason": stage.get("reason"),
        "seconds": round(took, 1), "rounds": len(wf["rounds"]), "turns": g["turns"],
        "turns_total": sum(g["turns"].values()), "input": total("in"), "output": total("out"),
        "handoff_bytes": sum(f["handoff_bytes"] for f in figs),
        "artifact_bytes": sum(f["artifact_bytes"] for f in figs),
        "limit_stop": stage["stage"] == "waiting", "permission_waits": waits,
    }


flight = lambda t: t["state"]["state"] in ("queued", "running", "waiting_permission", "cancelling", "recovering")
server = subprocess.Popen([exe, "--foreground", "--session", SESSION], **NO_WINDOW, env=env,
                          stdout=open(os.path.join(root, "server.out"), "a"), stderr=subprocess.STDOUT)
results = []
try:
    for _ in range(120):
        try:
            if sock():
                call("pane.list")
                break
        except OSError:
            pass
        time.sleep(0.5)
    probe_dir = os.path.join(root, "probe")
    os.makedirs(probe_dir)
    probe = pane_for(probe_dir, set())
    if not probe:
        sys.exit("ABORT: no headless Claude pane came up")
    b = call("deck.orch.billing", {"pane_id": probe})["result"]["billing"]
    print(f"agent {b['agent_version']}, plan {b['plan']}, account {b['identity']}")
    if not b["identity"] or b["mode"] == "refused":
        sys.exit(f"ABORT before any turn: billing is {b['mode']} ({b['reasons']}); nothing was sent")
    call("deck.orch.confirm_credits_off", {"identity": b["identity"], "off": True})
    b = call("deck.orch.billing", {"pane_id": probe})["result"]["billing"]
    if b["mode"] != "subscription":
        sys.exit(f"ABORT before any turn: billing is {b['mode']} ({b['reasons']}); nothing was sent")
    agent = {"version": b["agent_version"], "plan": b["plan"]}
    call("pane.close", {"pane_id": probe})
    known = {probe}
    for rep in range(1, REPEATS + 1):
        for name in TASKS:
            if ONLY and name not in ONLY:
                continue
            # Alternate which mode goes first, so neither always runs on a
            # fresher or busier moment of the account.
            modes = ["minimal", "orchestrated"] if rep % 2 else ["orchestrated", "minimal"]
            for mode in modes:
                r = run_one(name, mode, rep, known)
                results.append(r)
                print(json.dumps(r), flush=True)
                json.dump({"agent": agent, "results": results}, open(os.path.join(root, "bench.json"), "w"), indent=1)
                if r.get("limit_stop"):
                    print("STOP: the subscription's limit is reached; the rest is not run")
                    raise SystemExit(2)
finally:
    try:
        call("server.stop")
    except Exception:
        pass
    end_tree(root, STARTED)
    try:
        server.wait(20)
    except Exception:
        server.kill()

print(f"\n{'task':12} {'mode':13} {'pass':>5} {'median s':>9} {'turns':>6} {'out tok':>8} {'in tok':>7} {'handoff':>8}")
for name in TASKS:
    for mode in ("minimal", "orchestrated"):
        rs = [r for r in results if r["task"] == name and r["mode"] == mode and "error" not in r]
        if not rs:
            continue
        med = lambda xs: sorted(xs)[len(xs) // 2]
        unk = "" if all(r["output"]["complete"] for r in rs) else "?"
        print(f"{name:12} {mode:13} {sum(r['passed'] for r in rs)}/{len(rs):<3} {med([r['seconds'] for r in rs]):>9} "
              f"{med([r['turns_total'] for r in rs]):>6} {med([r['output']['known'] for r in rs]):>7}{unk:1} "
              f"{med([r['input']['known'] for r in rs]):>7} {med([r['handoff_bytes'] for r in rs]):>8}")
errors = [r for r in results if "error" in r]
print(f"\n{len(results)} runs, {len(errors)} not run: {errors}" if errors else f"\n{len(results)} runs")
