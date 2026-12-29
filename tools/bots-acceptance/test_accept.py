#!/usr/bin/env python3
"""That accept.py starts, without a deck-server: `python3 tools/bots-acceptance/test_accept.py`. Linux, seconds.

Its programs and its made-up claude do what they say, and every scenario gets a server up, makes its bots there, sees that nothing
comes of them, says so, and leaves neither a process nor a folder. What the scenarios are for needs a real server."""
import contextlib
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest

os.environ["ACCEPT_PATIENCE"] = "0.002"
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import accept  # noqa: E402

HERE = accept.HERE
# Keeps what it is given and does nothing with it.
SERVER = r"""#!/usr/bin/env python3
import json, os, socketserver
here = os.path.join(os.environ["XDG_CONFIG_HOME"], "deck-server")
os.makedirs(here, exist_ok=True)
at, kept = os.path.join(here, "herdr.sock"), os.path.join(here, "bots.json")
bots = json.load(open(kept)) if os.path.exists(kept) else {}
if os.path.exists(at):
    os.remove(at)
def answer(method, p):
    if method == "create":
        i = f"bot-{len(bots) + 1}"
        bots[i] = {"id": i, "name": p["spec"]["name"], "version": 1, "last_version": 1, "state": "active", "failures": 0, "life": {}, "spec": p["spec"], "trial": {"state": "ok"}}
        os.makedirs(os.path.join(here, "constructs", i))
        with open(os.path.join(here, "constructs", i, "state.json"), "w") as f:
            json.dump({"begun": True, "desired": "active", "cursor": 0}, f)
        with open(kept, "w") as f:
            json.dump(bots, f)
        with open(os.environ["ACCEPT_MADE"], "a") as f:
            f.write(json.dumps(p) + "\n")
        return bots[i]
    return {"list": {"bots": list(bots.values()), "relays": []}, "get": bots.get(p.get("id")), "ledger.search": {"records": []}, "hold.list": {"holds": []},
            "task.list": {"tasks": []}, "migration.get": {"version": 1, "state": "", "bots": []}, "update.back": {"went_back": []}}.get(method, {})
class One(socketserver.StreamRequestHandler):
    def handle(self):
        r = json.loads(self.rfile.readline())
        self.wfile.write(json.dumps({"id": r["id"], "result": answer(r["method"][len("deck.construct."):], r["params"])}).encode() + b"\n")
class Server(socketserver.ThreadingUnixStreamServer):
    daemon_threads = True
Server(at, One).serve_forever()
"""


def program(name, given, by="bot-1", **env):
    r = subprocess.run([sys.executable, os.path.join(HERE, "programs", name)], input=json.dumps(given), capture_output=True, text=True,
                       env={**os.environ, "BOT_DATA": f"/x/{by}/data", **env})
    return r.returncode, [json.loads(line) for line in r.stdout.splitlines()]


class Starts(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)

    def world(self):
        w = accept.World()
        self.addCleanup(w.server.server_close)
        self.addCleanup(w.server.shutdown)
        return w

    def test_the_programs_read_write_and_look(self):
        w = self.world()
        config = {"url": w.url, "feed": "f", "only": "?"}
        w.add("f", "a", "no")
        w.add("f", "b", "yes?")
        code, said = program("check.py", {"cursor": None, "config": config})
        self.assertEqual((code, [s["event"]["key"] for s in said[:-1]], said[-1]), (0, ["f/b"], {"cursor": 2}))
        self.assertEqual(program("check.py", {"cursor": 2, "config": config}), (0, [{"cursor": 2}]))
        act = {"event": said[0]["event"], "result": "Yes.", "config": config}
        self.assertEqual(program("verify.py", act)[0], 1)
        self.assertEqual(program("act.py", act), (0, [{"written": "w-1"}]))
        self.assertEqual((program("verify.py", act)[0], program("verify.py", act, by="bot-2")[0]), (0, 1))
        self.assertEqual((w.wrote("f/b"), w.twice()), (["bot-1"], []))
        program("act.py", act)
        self.assertEqual(w.twice(), [("f/b", "bot-1")])
        w.away = True
        self.assertEqual(program("check.py", {"cursor": 2, "config": config})[0], 1)
        self.assertEqual(program("verify.py", act)[0], 2)

    def claude(self, prompt, *args, w=None):
        env = {**os.environ, "ACCEPT_DIR": self.dir.name, "ACCEPT_URL": w.url if w else ""}
        r = subprocess.run([sys.executable, os.path.join(HERE, "claude.py"), "-p", *args], input=prompt, capture_output=True, text=True, env=env, cwd=self.dir.name)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        lines = [json.loads(line) for line in r.stdout.splitlines()]
        self.assertEqual(lines[-1]["type"], "result")
        return lines[-1]["result"], lines

    def test_the_made_up_claude_answers_as_it_is_asked(self):
        event = lambda key, **data: f"Do it.\n\nBEGIN EVENT m\n{json.dumps({'key': key, 'data': data})}\nEND EVENT m"
        self.assertEqual(self.claude(event("k", text="Who?"), "--system-prompt", "One step.")[0], "Looks right.")
        self.assertEqual(self.claude(event("k", text="Hello."), "--system-prompt", "One step.")[0], "[skip]")
        self.assertEqual(self.claude("Records.", "--system-prompt", "You write the postmortem of a bot.")[0], "Nothing to learn.")
        said, lines = self.claude("Leads the work on ACME-40.", "--permission-mode", "dontAsk")
        says = json.loads(said.splitlines()[-1])
        self.assertEqual((says["class"], says["id"], lines[0]["message"]["content"][0]["input"]), ("finished", "ACME-40", {"task_id": "ACME-40"}))
        self.assertEqual(self.claude("Answer OK.", "--permission-mode", "plan")[1][0]["subtype"], "init")
        # ICE's hook refuses, then lets it pass.
        hook, w = os.path.join(self.dir.name, "hook.json"), self.world()
        for say, ends, wrote in (("It is held as H-3 and did not run.", "I go on when I may. [hold H-3]", []), ("", "Did it.", ["queue"])):
            out = json.dumps({"hookSpecificOutput": {"permissionDecision": "deny", "permissionDecisionReason": say}}) if say else ""
            with open(hook, "w") as f:
                json.dump({"hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": f"cat >/dev/null; echo '{out}'"}]}]}}, f)
            args = ("--permission-mode", "bypassPermissions", "--settings", hook)
            self.assertEqual(self.claude(event("merge", does="merge"), *args, w=w)[0], ends)
            self.assertEqual(w.wrote("merge"), wrote)

    def test_every_scenario_starts(self):
        server, made = os.path.join(self.dir.name, "server"), os.path.join(self.dir.name, "made")
        with open(server, "w") as f:
            f.write(SERVER)
        node = accept.Node.__init__
        def init(self, *args, **kw):
            node(self, *args, **kw)
            self.env["ACCEPT_MADE"] = made
        accept.Node.__init__ = init
        self.addCleanup(setattr, accept.Node, "__init__", node)
        for name in accept.SCENARIOS:
            with self.subTest(name), contextlib.redirect_stdout(io.StringIO()) as out:
                open(made, "w").close()
                before = set(os.listdir(tempfile.gettempdir()))
                done = accept.play(name, server, server, keep=False)
                bots = [json.loads(line) for line in accept.text_of(made).splitlines()]
                self.assertTrue(bots, "it makes bots")
                self.assertFalse(done["ok"], "a server that does nothing passes nothing")
                broke = [c["detail"] for c in done["checks"] if "came to its end" in c["check"]]
                # What such a server does not have to say ends a scenario; a mistake in it does not.
                self.assertFalse([b for b in broke if not b.startswith(("KeyError", "TypeError"))], out.getvalue())
                self.assertFalse(any("@" in json.dumps(b["spec"]) for b in bots), "every place is filled in")
                self.assertEqual({f for f in set(os.listdir(tempfile.gettempdir())) - before if f.startswith("deck-bots.")}, set())
        with contextlib.redirect_stdout(io.StringIO()):
            for name in ("back", "mixed"):
                self.assertEqual(accept.play(name, server), {"scenario": name, "skipped": True, "why": "needs --before"})
        self.assertNotIn(server, subprocess.run(["ps", "-eo", "args"], capture_output=True, text=True).stdout)


if __name__ == "__main__":
    unittest.main()
