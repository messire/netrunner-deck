#!/usr/bin/env python3
"""Faults put into a real server, its machine and its link, and what System Health says of each (#170). See README.md.

  faults.py --server S --client C [--out FILE] [CASE …]
  faults.py --list

The client has to be built with `--features desk`: findings are Deck's own. Without it only the node's events are
looked at, and the rest is OPEN. Exit status: 0 all PASS, 1 a FAIL, 3 no FAIL but something OPEN.
"""
import argparse
import contextlib
import json
import os
import shutil
import signal
import socket as sockets
import subprocess
import sys
import tempfile
import threading
import time
import traceback

import stack
from bench import beside, log
from stats import FAIL, OPEN, PASS

POINTS = {"started", "agents", "reconnected"}


# ---- what was seen ---------------------------------------------------------------------


class Seen:
    """What the client told: `t0` to `t1` is the time of the fault."""

    def __init__(self, lines, t0, t1, desk):
        self.t0, self.t1, self.desk = t0, t1, desk
        self.views = [x for x in lines if x.get("at") == "view"]
        self.beats = [x for x in lines if x.get("at") == "beat"]
        found = {}
        for x in lines:
            for e in x.get("events") or ():
                # (Those of a page are the node's.)
                if x.get("at") == "page" or e.get("side") == "node":
                    found[e["id"]] = e
        self.of_node = list(found.values())

    def events(self, kind):
        """Of the node, in the time of the fault."""
        return [e for e in self.of_node if e["kind"] == kind and e["began"] <= self.t1 + 5000 and (e["ended"] or self.t1) >= self.t0]

    def findings(self, early=None, until=None):
        """`(when it was told, finding)`, of what touches the time of the fault."""
        out = []
        for v in self.views:
            if v["t"] < self.t0 or (until and v["t"] > until) or (early is not None and v["early"] != early):
                continue
            out += [(v["t"], f) for f in v["findings"] if (f["ended"] or self.t1) >= self.t0]
        return out


class Check:
    """`of(seen)` is what shows it (told as it is) or nothing. `desk`: it needs Deck's own engine."""

    def __init__(self, name, of, desk=True, never=False):
        self.name, self.of, self.desk, self.never = name, of, desk, never

    def judge(self, seen):
        if self.desk and not seen.desk:
            return OPEN, "needs a client built with `--features desk`"
        if self.desk and not seen.views:
            return OPEN, "Deck gave no view"
        if self.never and not seen.of_node:
            # (There is always one: that it was started.)
            return OPEN, "nothing came of the node: that proves nothing"
        found = self.of(seen)
        return (FAIL if bool(found) == self.never else PASS), found or None


def told(f):
    facts = ", ".join(f"{x.get('side', '')} {x['col']} {x['value']}" + (f" (limit {x['limit']})" if x.get("limit") is not None else "") for x in f["facts"][:4])
    lead = f.get("lead")
    return " ".join(str(x) for x in (f["kind"], f.get("side", ""), f"net={f['net']}" if f.get("net") else "", f.get("sure", ""), f"[{facts}]",
                                     f"or {'/'.join(f['or'])}" if f.get("or") else "", f"lead {lead['kind']} {lead.get('pane') or lead.get('name')}" if lead else "") if x)


def event(kind, **also):
    """The node itself has seen it."""
    def of(seen):
        return next((told(e) for e in seen.events(kind) if all(test(e) for test in also.values())), None)
    return Check(f"event `{kind}` of the node" + "".join(f", {name.replace('_', ' ')}" for name in also), of, desk=False)


def finding(kind, name="", early=None, **with_):
    def of(seen):
        return next((told(f) for _, f in reversed(seen.findings(early)) if f["kind"] == kind and all(f.get(k) == v for k, v in with_.items())), None)
    label = f"finding `{kind}`" + "".join(f" {k}={v}" for k, v in with_.items())
    return Check(name or label + (" from the brief alone" if early else ""), of)


def clear(event, is_it):
    """Whether by the event's own peak `is_it` leads as #170 wants it: half of all listed and of what the cores gave, twice the next one."""
    top = event.get("at_peak") or {}
    by = sorted(((p.get("cpu_pm") or 0, is_it(p)) for p in top.get("list", [])), key=lambda x: -x[0])
    if not by or not by[0][1]:
        return False
    given = max([f["value"] * os.cpu_count() for f in event["facts"] if f["col"] == "cpu_pm"] + [sum(v for v, _ in by)])
    return by[0][0] * 2 >= given and by[0][0] >= 2 * (by[1][0] if len(by) > 1 else 0)


class Names(Check):
    """Who took a node's CPU. Not to be judged when something else on this machine was busy too: then Deck is right to name nobody."""

    def __init__(self, kind, word):
        super().__init__(f"it names the {kind} {word}", None)
        self.is_it = lambda p: p.get("kind") == kind and word in (p.get("pane") or p.get("name") or "")

    def judge(self, seen):
        if not seen.desk or not seen.views:
            self.of = lambda _: None
            return super().judge(seen)
        cpu = [f for _, f in reversed(seen.findings()) if (f["kind"], f["side"]) == ("cpu", "node")]
        named = next((f for f in cpu if f.get("lead") and self.is_it(f["lead"])), None)
        wrong = next((f for f in cpu if f.get("lead") and not self.is_it(f["lead"])), None)
        if wrong or named:
            return (FAIL, told(wrong)) if wrong else (PASS, told(named))
        if cpu and not any(clear(e, self.is_it) for e in seen.events("cpu")):
            return OPEN, "other work on this machine took much of the CPU: " + told(cpu[0])
        return FAIL, told(cpu[0]) if cpu else None


def never(name, test, desk=True):
    """In no view, not even in one."""
    return Check("never " + name, lambda seen: next((told(f) for _, f in seen.findings() if test(f)), None), desk, never=True)


def no_event(kind):
    return Check(f"never an event `{kind}` of the node", lambda seen: next((told(e) for e in seen.events(kind)), None), desk=False, never=True)


NO_SIDE = never("a side of the network", lambda f: f.get("net") in ("here", "there", "both"))


def not_side(*sides):
    return never("net=" + "/".join(sides), lambda f: f.get("net") in sides)


def led_by(kind, word):
    """The top at the peak has it in front."""
    def of(e):
        top = e.get("at_peak") or {}
        first = [top["list"][i] for i in top.get("cpu", [])[:3]]
        return any(p["kind"] == kind and word in (p.get("pane") or p.get("name") or "") for p in first)
    return of


# ---- faults ----------------------------------------------------------------------------


@contextlib.contextmanager
def linked(s, **to):
    back = {k: s.at.get(k, 0) for k in to}
    s.link_to(**to)
    try:
        yield
    finally:
        s.link_to(**back)


@contextlib.contextmanager
def together(*faults):
    with contextlib.ExitStack() as all_:
        for f in faults:
            all_.enter_context(f)
        yield


@contextlib.contextmanager
def is_cut(s):
    s.cut(True)
    try:
        yield
    finally:
        s.cut(False)


@contextlib.contextmanager
def feed_is_deaf(s):
    """P4 gets no answer and P0 does: Deck's ssh of the lane `feed` stands still, and each it starts in its place."""
    over, stopped = threading.Event(), set()

    def holds():
        while not over.is_set():
            pids = subprocess.run(["ip", "netns", "pids", s.ns["client"]], capture_output=True, text=True).stdout.split()
            for pid in map(int, pids):
                if pid not in stopped and "ControlPath=none" in stack.text(f"/proc/{pid}/cmdline") and stack.text(f"/proc/{pid}/comm").strip() == "ssh":
                    with contextlib.suppress(ProcessLookupError):
                        os.kill(pid, signal.SIGSTOP)
                        stopped.add(pid)
            over.wait(0.3)

    t = threading.Thread(target=holds, daemon=True)
    t.start()
    try:
        yield
    finally:
        over.set()
        t.join()
        for pid in stopped:
            with contextlib.suppress(ProcessLookupError):
                os.kill(pid, signal.SIGCONT)


def busy_program(s):
    """A program with a name of its own that only takes CPU."""
    path = f"{s.dir}/bin/hb-busy"
    if not os.path.exists(path):
        subprocess.run(["cp", shutil.which("yes"), path], check=True)
    return path


@contextlib.contextmanager
def cpu_outside(s):
    """Two busy processes a core, of nobody. Nice: whoever else works here goes first."""
    names = [f"busy{i}" for i in range(2 * os.cpu_count())]
    try:
        for name in names:
            s.spawn(name, ["nice", "-n", "19", busy_program(s)], stdout=subprocess.DEVNULL)
        yield
    finally:
        for name in names:
            s.end(name, 3)


@contextlib.contextmanager
def cpu_of_an_agent(s):
    busy = f"nice -n 19 {busy_program(s)}"
    try:
        s.start_hosts("hosts-busy", 1, 0.0, "--first", "1000", *[x for _ in range(2 * os.cpu_count()) for x in ("--child", busy)])
        yield
    finally:
        s.end("hosts-busy")


@contextlib.contextmanager
def in_cgroup(kind, name, **limits):
    path = f"{stack.CGROUPS}/{kind}/{stack.PREFIX}-{name}"
    os.makedirs(path, exist_ok=True)
    try:
        for file, value in limits.items():
            stack.put(f"{path}/{kind}.{file.replace('__', '.')}", value)
        yield path
    finally:
        stack.drop_cgroup(path)


def put_into(path):
    def enters():
        stack.dies_with_us()
        stack.put(path + "/cgroup.procs", os.getpid())
    return enters


@contextlib.contextmanager
def swap(mib):
    """Real swap, in compressed memory, for as long as it is needed. It is the whole machine's, but only what is over
    its own limit is put there."""
    if text_of("/sys/block/zram0/disksize") != "0" or len(stack.text("/proc/swaps").splitlines()) > 1:
        raise RuntimeError("needs a zram0 that nobody uses, and a machine without swap")
    try:
        stack.put(stack.our_swap(), "")
        stack.put(stack.ZRAM + "/disksize", mib << 20)
        stack.put(stack.ZRAM + "/mem_limit", mib << 20)
        subprocess.run(["mkswap", "/dev/zram0"], check=True, capture_output=True)
        subprocess.run(["swapon", "/dev/zram0"], check=True, capture_output=True)
        yield
    finally:
        stack.drop_swap()


def text_of(path):
    return stack.text(path).strip()


# Goes through more memory than its group may have, again and again.
THRASH = """
n = 96 << 20
b = bytearray(n)
page = bytes(range(256)) * 8 + bytes(2048)
while True:
    for i in range(0, n, 1 << 20):
        b[i:i + (1 << 20)] = page * 256
"""


@contextlib.contextmanager
def memory_pressure(s):
    """Two processes in a group of 96 MiB want 192 MiB: they swap without end. 400 MiB of the machine at most."""
    if int(stack.text("/proc/meminfo").split("MemAvailable:")[1].split()[0]) < 3 << 20:
        raise RuntimeError("less than 3 GiB of memory are free")
    with swap(256), in_cgroup("memory", "press", limit_in_bytes=96 << 20) as group:
        try:
            for i in range(2):
                s.procs[f"thrash{i}"] = subprocess.Popen([sys.executable, "-c", THRASH], preexec_fn=put_into(group))
            yield
        finally:
            for i in range(2):
                s.end(f"thrash{i}", 1)


@contextlib.contextmanager
def much_rss(s):
    """1 GiB that is held and used by nobody else: no pressure."""
    try:
        s.procs["holder"] = subprocess.Popen([sys.executable, "-c", "b = bytearray(1 << 30)\nfor i in range(0, 1 << 30, 4096): b[i] = 1\nimport time; time.sleep(9999)"],
                                             preexec_fn=stack.dies_with_us)
        yield
    finally:
        s.end("holder", 1)


def disk_of(path):
    """The whole disk under `path`, as the throttle wants it."""
    dev = os.stat(path).st_dev
    link = os.path.realpath(f"/sys/dev/block/{os.major(dev)}:{os.minor(dev)}")
    whole = os.path.dirname(link) if os.path.exists(link + "/partition") else link
    return text_of(whole + "/dev") or f"{os.major(dev)}:{os.minor(dev)}"


READER = """
import mmap, os, sys
fd = os.open(sys.argv[1], os.O_RDONLY | os.O_DIRECT)
b = mmap.mmap(-1, 1 << 16)
while True:
    if not os.readv(fd, [b]):
        os.lseek(fd, 0, 0)
"""


@contextlib.contextmanager
def slow_disk(s):
    """Four readers that get 200 KB/s together: they stand still nearly all the time. Nobody else is throttled, and
    nothing of it is in the disk's own figures: only the pressure (PSI) shows it."""
    file = f"{s.dir}/disk.bin"
    with open(file, "wb") as f:
        f.write(os.urandom(4 << 20))
        os.fsync(f.fileno())
    with in_cgroup("blkio", "disk", throttle__read_bps_device=f"{disk_of(s.dir)} 200000") as group:
        try:
            for i in range(4):
                s.procs[f"reader{i}"] = subprocess.Popen([sys.executable, "-c", READER, file], preexec_fn=put_into(group))
            yield
        finally:
            for i in range(4):
                s.end(f"reader{i}", 1)


@contextlib.contextmanager
def slow_handler(s):
    """The server alone reads 150 KB/s, and three ask for the end of a long transcript that is not in memory: each of these
    calls takes seconds in the handler. (They wait for the disk, so that may be told, too.)"""
    file = f"{s.dir}/home/.claude/projects/-srv-bench/{stack.BIG}.jsonl"
    over = threading.Event()

    def asks():
        while not over.is_set():
            fd = os.open(file, os.O_RDONLY)
            os.fsync(fd)
            os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
            os.close(fd)
            with contextlib.suppress(OSError, ValueError):
                s.ask("deck.transcript.page", {"session_id": stack.BIG}, seconds=60)

    threads = [threading.Thread(target=asks, daemon=True) for _ in range(3)]
    os.makedirs(s.cgroup, exist_ok=True)
    stack.put(s.cgroup + "/blkio.throttle.read_bps_device", f"{disk_of(s.dir)} 150000")
    stack.put(s.cgroup + "/cgroup.procs", s.server_pid)
    try:
        for t in threads:
            t.start()
        yield
    finally:
        over.set()
        stack.put(s.cgroup + "/blkio.throttle.read_bps_device", f"{disk_of(s.dir)} 0")
        stack.put(f"{stack.CGROUPS}/blkio/cgroup.procs", s.server_pid)
        for t in threads:
            t.join(60)


@contextlib.contextmanager
def deaf_client(s):
    """A client of the node's stream that takes nothing while the hosts go on."""
    with sockets.socket(sockets.AF_UNIX) as c:
        c.setsockopt(sockets.SOL_SOCKET, sockets.SO_RCVBUF, 4096)
        c.connect(s.socket)
        c.sendall(json.dumps({"id": "deaf", "method": "deck.agent.node", "params": {}}).encode() + b"\n")
        yield


# ---- the cases -------------------------------------------------------------------------


class Case:
    """`fault(stack)` is on for `hold` s, after `before` s and followed by `after` s. `alone`: it is the whole machine's."""

    def __init__(self, name, what, fault, checks, before=35, hold=60, after=20, alone=False, agents=5, turns=1.0, limits=None, **conf):
        self.name, self.what, self.fault, self.checks = name, what, fault, checks
        self.before, self.hold, self.after, self.alone = before, hold, after, alone
        self.agents, self.turns, self.limits, self.conf = agents, turns, limits, conf


BAD = {"rtt": 900}  # 190 ms before: more than three times the quiet one
# The limits say when little memory is left. This machine is never filled, so here any pressure counts.
ANY_MEMORY = {"mem_avail_pm": {"under": 1000, "back": 1000}, "mem_avail_mib": {"under": 1 << 30, "back": 1 << 30}}


def stale_is_not_ok(seen):
    """No `ok` of the way or of the server in the time without a link, once the beats must have been missed."""
    for v in seen.views:
        if seen.t0 + 35_000 < v["t"] < seen.t1:
            bad = [c["place"] for c in v["chain"] if c["place"] in ("transport", "server") and c["state"] == "ok"]
            if bad:
                return f"{bad} ok after {(v['t'] - seen.t0) / 1000:.0f} s"
    return None


def p4_was_blocked(seen):
    at = [v["t"] for v in seen.views if v["early"] and seen.t0 < v["t"] < seen.t1]
    return f"{len(at)} views of the brief alone, the first after {(at[0] - seen.t0) / 1000:.0f} s" if at else None


BLOCKED = Check("the brief comes while P4 does not", p4_was_blocked)

CASES = [
    Case("calm", "nothing", lambda s: contextlib.nullcontext(),
         [NO_SIDE, *[no_event(k) for k in ("memory", "queue", "handler", "net")]], hold=40, after=5),
    Case("rtt", "the round trip takes 900 ms in place of 190, no interface has anything",
         lambda s: linked(s, **BAD), [finding("transport"), NO_SIDE, no_event("net")], hold=75),
    Case("poor", "12 KB/s, 5 % loss, 400 ms, and a big transcript loads",
         lambda s: linked(s, rate=12_000, loss=0.05, rtt=400), [finding("transport"), NO_SIDE], hold=90, history=True),
    Case("net_here", "900 ms, and Deck's own interface drops 10 packets a second",
         lambda s: linked(s, strays_a=10, **BAD), [finding("net", net="here"), not_side("there", "both"), no_event("net")]),
    Case("net_there", "900 ms, and the server's interface drops 10 packets a second",
         lambda s: linked(s, strays_b=10, **BAD), [event("net"), finding("net", net="there"), not_side("here", "both")]),
    Case("net_both", "900 ms, and both interfaces drop",
         lambda s: linked(s, strays_a=10, strays_b=10, **BAD), [event("net"), finding("net", net="both")]),
    Case("net_here_p4", "as net_here, while P4 is blocked",
         lambda s: together(feed_is_deaf(s), linked(s, strays_a=10, **BAD)), [BLOCKED, finding("net", net="here", early=True), not_side("there", "both")]),
    Case("net_there_p4", "as net_there, while P4 is blocked",
         lambda s: together(feed_is_deaf(s), linked(s, strays_b=10, **BAD)),
         [BLOCKED, finding("net", net="there", early=True), not_side("here", "both"), event("net")]),
    Case("cut", "no packet comes through",
         is_cut, [finding("link_lost"), NO_SIDE, Check("never `ok` for what nobody knows", stale_is_not_ok, never=True)], hold=60, after=40),
    Case("queue", "a client takes nothing while 20 turns a second end",
         deaf_client, [event("queue"), finding("queue", side="node"), NO_SIDE, no_event("handler")], turns=20.0, agents=20),
    Case("handler", "calls that take seconds in their handler",
         slow_handler, [event("handler"), finding("handler"), no_event("memory"), NO_SIDE], probe_ms=3000),
    Case("window", "the window says that it was 3 s late (it is said, no window hangs here)",
         lambda s: contextlib.nullcontext(), [finding("ui"), NO_SIDE, no_event("handler")], before=5, hold=40, after=5, late_ms=3000.0),
    Case("rss", "a process holds 1 GiB, and nobody has to wait for memory",
         much_rss, [no_event("memory"), never("a lack of memory", lambda f: f["kind"] == "memory")], limits=ANY_MEMORY),
    Case("cpu_outside", "twice as many busy processes as cores, of no agent",
         cpu_outside, [event("cpu", led_by_that_program=led_by("other", "hb-busy")), finding("cpu", side="node"), Names("other", "hb-busy"), no_event("memory"), NO_SIDE],
         before=20, hold=50, after=25, alone=True),
    Case("cpu_agent", "the same, started by the host of an agent",
         cpu_of_an_agent, [event("cpu", led_by_that_agent=led_by("agent", "bench10:p1000")), finding("cpu", side="node"), Names("agent", "bench10:p1000"), NO_SIDE],
         before=20, hold=50, after=25, alone=True),
    Case("cpu_p4", "as cpu_outside, while P4 is blocked",
         lambda s: together(feed_is_deaf(s), cpu_outside(s)), [BLOCKED, finding("cpu", side="node", early=True), event("cpu"), NO_SIDE],
         before=20, hold=60, after=30, alone=True),
    Case("memory", "two processes swap without end",
         memory_pressure, [event("memory"), finding("memory", side="node"), NO_SIDE], before=20, hold=45, after=25, alone=True, limits=ANY_MEMORY),
    Case("disk", "four processes stand still for the disk",
         slow_disk, [event("disk_slow"), finding("disk_slow", side="node"), no_event("memory"), NO_SIDE], before=20, hold=45, after=25, alone=True),
    Case("mixed", "busy processes, drops at the server's interface and a client that takes nothing, at once",
         lambda s: together(cpu_outside(s), linked(s, strays_b=10, **BAD), deaf_client(s)),
         [event("cpu"), event("net"), event("queue"), finding("cpu"), finding("net", net="there"), not_side("here", "both")],
         hold=60, after=25, alone=True, turns=20.0, agents=20),
]


def run(args, case):
    try:
        return tries(args, case)
    except Exception:
        return {"case": case.name, "what": case.what, "checks": [{"check": "it ran", "verdict": OPEN, "shown": traceback.format_exc()[-1500:]}]}


def tries(args, case):
    health = {"collect": True, **({"limits": case.limits} if case.limits else {})}
    with stack.Stack(case.name, args.work, args.server, args.client, case.agents, case.turns, health) as s:
        if not s.knows_health():
            raise RuntimeError("this server has no deck.health.*")
        s.start_client("view", 3600, watch=True, desk=args.desk, **{"probe_ms": 1000, "ping_ms": 2000, **case.conf})
        s.hears("from", 260)
        time.sleep(case.before)
        t0 = time.time() * 1000
        with case.fault(s):
            time.sleep(case.hold)
            t1 = time.time() * 1000
        time.sleep(case.after)
        report = s.end_client()
        seen = Seen(s.kept, t0, t1, args.desk)
    with open(f"{args.work}/{case.name}.jsonl", "w") as f:
        f.writelines(json.dumps(x) + "\n" for x in s.kept)
    out = []
    for check in case.checks:
        verdict, shown = check.judge(seen)
        out.append({"check": check.name, "verdict": verdict, "shown": shown})
    others = {}
    for _, f in seen.findings():
        others[told({**f, "facts": []})] = others.get(told({**f, "facts": []}), 0) + 1
    ended = {e["kind"]: e["ended"] is not None for e in seen.of_node if e["kind"] not in POINTS}
    return {"case": case.name, "what": case.what, "checks": out, "all_findings": others, "node_events_ended": ended, "errors": report["errors"],
            "first_error": report["first_error"]}


def can_ask_for_desk(client):
    """Whether it was built with `--features desk`."""
    return b"Deck's own engine is only in a client built with" not in open(client, "rb").read()


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("cases", nargs="*", metavar="CASE")
    p.add_argument("--list", action="store_true")
    p.add_argument("--server")
    p.add_argument("--client")
    p.add_argument("--at-once", type=int, default=6, help="cases beside each other, of those that are not the whole machine's")
    p.add_argument("--out", help="JSON")
    p.add_argument("--work", help="a folder for logs and what the client told, kept; else one that goes when nothing failed")
    args = p.parse_args()
    if args.list:
        for c in CASES:
            print(f"{c.name:14}{c.before + c.hold + c.after:4} s{' alone' if c.alone else '      '}  {c.what}")
        return 0
    if not args.server or not args.client:
        p.error("--server and --client are needed")
    if unknown := set(args.cases) - {c.name for c in CASES}:
        p.error(f"no case {' '.join(unknown)}")
    cases = [c for c in CASES if not args.cases or c.name in args.cases]
    args.desk = can_ask_for_desk(args.client)
    given, args.work = args.work, args.work or tempfile.mkdtemp(prefix="hb.")
    os.makedirs(args.work, exist_ok=True)
    results = []
    with stack.machine():
        apart = [c for c in cases if not c.alone]
        rounds = [apart[i:i + args.at_once] for i in range(0, len(apart), args.at_once)] + [[c] for c in cases if c.alone]
        for these in rounds:
            log(", ".join(c.name for c in these), f"({max(c.before + c.hold + c.after for c in these)} s)")
            results += beside([lambda c=c: run(args, c) for c in these])
    for r in results:
        print(f"\n{r['case']}: {r['what']}")
        for c in r["checks"]:
            print(f"  {c['verdict']:5} {c['check']}" + (f"\n          {c['shown']}" if c["shown"] else ""))
        for name, n in sorted(r.get("all_findings", {}).items(), key=lambda x: -x[1]):
            print(f"        told in {n} views: {name}")
    of = [c["verdict"] for r in results for c in r["checks"]]
    print(f"\n{of.count(PASS)} PASS, {of.count(FAIL)} FAIL, {of.count(OPEN)} OPEN")
    if args.out:
        with open(args.out, "w") as f:
            json.dump(results, f, indent=1)
    code = 1 if FAIL in of else 3 if OPEN in of or not of else 0
    if not given and code == 0:
        shutil.rmtree(args.work, ignore_errors=True)
    elif code:
        print(f"logs: {args.work}", file=sys.stderr)
    return code


if __name__ == "__main__":
    sys.exit(main())
