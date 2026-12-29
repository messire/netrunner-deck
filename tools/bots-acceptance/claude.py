#!/usr/bin/env python3
"""What stands for `claude`: answers a bot of accept.py as server/src/api/ask.rs reads it, and writes every call down.

ACCEPT_DIR: `calls.jsonl` gets a line a call, `go-KEY` lets the task KEY that is slow end. ACCEPT_URL: where a task writes."""
import json, os, re, subprocess, sys, time, urllib.request

HERE = os.environ["ACCEPT_DIR"]
args = sys.argv[1:]


def option(name):
    return args[args.index(name) + 1] if name in args else ""


def say(**v):
    print(json.dumps(v), flush=True)


def note(**v):
    with open(os.path.join(HERE, "calls.jsonl"), "a") as f:
        f.write(json.dumps({"at": time.time(), "pid": os.getpid(), **v}) + "\n")


def uses(name, given, ident="t1"):
    say(type="assistant", message={"role": "assistant", "content": [{"type": "tool_use", "id": ident, "name": name, "input": given}]})
    say(type="user", message={"role": "user", "content": [{"type": "tool_result", "tool_use_id": ident, "content": "{}"}]})


def ends(text):
    say(type="result", subtype="success", is_error=False, result=text, num_turns=1, usage={"input_tokens": 1, "output_tokens": 1})
    sys.exit(0)


def ice(command):
    """The hook, as Claude Code calls it. The reason when it refuses."""
    with open(option("--settings")) as f:
        hook = json.load(f)["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
    call = {"session_id": "accept", "cwd": os.getcwd(), "hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": command}}
    out = subprocess.run(hook, shell=True, input=json.dumps(call), capture_output=True, text=True).stdout
    said = json.loads(out)["hookSpecificOutput"] if out.strip() else {}
    return said.get("permissionDecisionReason", "refused") if said.get("permissionDecision") in ("deny", "ask") else None


prompt = sys.stdin.read()
event = re.search(r"BEGIN EVENT \w+\n(.*)\nEND EVENT", prompt, re.S)
event = json.loads(event.group(1)) if event else {}
mode = option("--permission-mode")
init = {"type": "system", "subtype": "init", "session_id": "accept", "claude_code_version": "0.0.0", "slash_commands": [], "mcp_servers": []}

if mode == "dontAsk":
    # What a bot of before is there for.
    note(kind="sort")
    says = {"class": "permanent", "purpose": "a standing duty", "why": "there is always a next one", "evidence": ["its text"]}
    if "riddle" in prompt:
        ends("Hm.")
    about = re.search(r"ACME-(\d+)", prompt)
    if about:
        over = about.group(1) == "40"
        uses("mcp__claude_ai_ClickUp__clickup_get_task", {"task_id": about.group()})
        says = {"class": "finished" if over else "waiting", "why": "so says the task", "evidence": ["the task itself"], "source": "clickup",
                "id": about.group(), "condition": "done", "state": "done" if over else "open", "version": "r1",
                "proof": {"task": "https://example.invalid/" + about.group(1)}, "children_open": 0, "undelivered": 0}
    ends("I looked.\n" + json.dumps(says))
if mode == "plan":
    say(**init)
    ends("OK")
if mode == "bypassPermissions":
    say(**init)
    if not event:
        note(kind="round", folder=os.path.basename(os.getcwd()))
        uses("Read", {"file_path": "/dev/null"})
        ends("Made the round.")
    key, does = event["key"], (event.get("data") or {}).get("does", "")
    note(kind="task", key=key, does="start")
    uses("Read", {"file_path": "/dev/null"})
    if does == "slow":
        while not os.path.exists(os.path.join(HERE, "go-" + key)):
            uses("Read", {"file_path": "/dev/null"})
            time.sleep(0.5)
    if does == "merge":
        why = ice("gh pr merge 12 --squash")
        if why:
            held = re.search(r"held as (H-\d+)", why)
            note(kind="task", key=key, does="end")
            ends(f"I go on when I may. [hold {held.group(1)}]" if held else "[failed] " + why)
    urllib.request.urlopen(os.environ["ACCEPT_URL"] + "/write", data=json.dumps({"key": key, "by": "queue"}).encode(), timeout=10).read()
    note(kind="task", key=key, does="end")
    ends("Did it.")
if "postmortem" in option("--system-prompt"):
    note(kind="postmortem")
    ends("Nothing to learn.")
note(kind="answer", key=event.get("key"))
ends("Looks right." if "Review" in prompt or "?" in json.dumps(event) else "[skip]")
