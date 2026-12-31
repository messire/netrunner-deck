#!/usr/bin/env python3
"""What System Health costs a server and the calls of a person on a slow link (#170). See README.md.

  bench.py modes  --server S --client C [--agents 0,100] [--seconds 60] [--reps 4] …
  bench.py closed | cut | all           the scenarios; all of it
  bench.py report FILE                  the table and the verdicts of a result again

Exit status: 0 all PASS, 1 a FAIL, 3 no FAIL but something OPEN (not shown, or not measured).
"""
import argparse
import contextlib
import json
import os
import platform
import shutil
import sys
import tempfile
import threading
import time
import traceback

import stack
import stats
from stats import FAIL, OPEN, PASS

MODES = ["off", "background", "view", "detail"]
KIB, MIB, DAY = 1024, 1024 * 1024, 86400
# #170, added on the server with one client: CPU in % of one core, KiB, bytes a second, bytes a day.
NORMAL = {"cpu": 0.5, "rss": 20 * KIB, "link": 1 * KIB, "disk": 5 * MIB}
DETAIL = {"cpu": 2.0, "rss": 50 * KIB, "link": 5 * KIB, "disk": 30 * MIB}
LIMITS = {"background": NORMAL, "view": NORMAL, "detail": DETAIL}
# Batches go to the disk every 5 minutes: two of them make a rate.
TWO_BATCHES = 640


def log(*of):
    print(time.strftime("%H:%M:%S"), *of, file=sys.stderr, flush=True)


def busy():
    """CPU time of this machine: used, all of it."""
    n = [int(x) for x in stack.text("/proc/stat").split("\n")[0].split()[1:9]]
    return sum(n) - n[3] - n[4], sum(n)


def beside(jobs):
    """Runs them all at the same time and gives what they gave, in their order.

    One thread for each, for as long as its stack is there: the children of a thread end with it.
    """
    got, errors = [None] * len(jobs), []

    def one(i, job):
        try:
            got[i] = job()
        except Exception:
            errors.append(traceback.format_exc())

    threads = [threading.Thread(target=one, args=x, daemon=True) for x in enumerate(jobs)]
    for t in threads:
        t.start()
    for t in threads:
        while t.is_alive():
            t.join(0.5)  # (So that a signal is heard.)
    if errors:
        raise RuntimeError("\n".join(errors))
    return got


# ---- one mode, once --------------------------------------------------------------------


def grown(before, now):
    """Of the processes that were there both times, and all of those that came."""
    return sum(max(0.0, (s or 0) - (before.get(pid) or 0)) for pid, s in now.items())


def peak(rows, seconds):
    """The most bytes a second over so many seconds, both ways together."""
    of = [(r["t"], sum(r["link"])) for r in rows]
    best = 0.0
    for t, n in of:
        first = next(((t0, n0) for t0, n0 in of if t - t0 <= seconds + 0.5), None)
        if first and t - first[0] >= seconds * 0.8:
            best = max(best, (n - first[1]) / (t - first[0]))
    return round(best) or None


def phase(args, slot, mode, g, seed, gate):
    health = {"collect": False} if mode == "off" else None
    at = {"rate": args.rate, "rtt": args.rtt, "loss": g["loss"], "seed": seed}
    with stack.Stack(slot, args.work, args.server, args.client, g["agents"], args.turns, health, at, fake=args.fake) as s:
        if mode != "off" and not s.knows_health():
            gate.abort()
            return None
        sampler = stack.Sampler(s)
        sampler.start()
        with contextlib.suppress(threading.BrokenBarrierError):
            gate.wait(120)  # (All windows lie on the same time.)
        s.start_client(mode, args.seconds, warm=args.warm, history=g["history"], probe_ms=args.probe_ms, ping_ms=args.ping_ms,
                       desk=args.desk)
        if not s.hears("synced", 260)["ok"]:
            raise RuntimeError(f"{mode}: the node did not synchronize")
        began = s.hears("from", args.warm + 60)
        cpu, link, all_before = s.cpu(), stack.link_bytes(s.link_stats()), busy()
        wrote, disk = stack.write_bytes(s.server_pid), sampler.files.look()
        ended = s.hears("to", args.seconds + 60)
        now, link_now, all_now = s.cpu(), stack.link_bytes(s.link_stats()), busy()
        wrote_now, disk_now = stack.write_bytes(s.server_pid), sampler.files.look()
        report = s.hears("report", 90)
        rows = [r for r in sampler.end() if began["t"] <= r["t"] * 1000 <= ended["t"]]
    seconds = (ended["t"] - began["t"]) / 1000
    paid = {k: ended["paid"][k] - began["paid"][k] for k in ended["paid"]}
    lane = lambda said: sum(x["bytes_in"] + x["bytes_out"] for x in said["lanes"])
    each = lambda key: [r[key] for r in rows if r[key] is not None]
    return {
        "mode": mode, "slot": slot, "seconds": round(seconds, 2),
        "cpu_server": 100 * grown(cpu["server"], now["server"]) / seconds,
        "cpu_bridge": 100 * grown(cpu["bridge"], now["bridge"]) / seconds,
        "rss_max_kib": max(each("rss_kib"), default=None), "rss_last_kib": (each("rss_kib") or [None])[-1],
        "bridges_max_kib": max(each("bridges_kib"), default=None),
        "link_bs": (sum(link_now) - sum(link)) / seconds, "link_up_bs": (link_now[0] - link[0]) / seconds,
        "link_peak_1s": peak(rows, 1), "link_peak_10s": peak(rows, 10),
        "lanes_bs": (lane(ended) - lane(began)) / seconds,
        "payload_bs": (paid["up"] + paid["down"]) / seconds,
        "health": paid, "errors": report["errors"], "first_error": report["first_error"],
        "disk_bytes": disk_now - disk, "server_write_bytes": None if None in (wrote, wrote_now) else wrote_now - wrote,
        "machine_cpu": round(100 * (all_now[0] - all_before[0]) / max(1, all_now[1] - all_before[1]), 1),
        "calls": report["calls"],
    }


def groups(args, wanted):
    """All modes of every group (agents, history, loss), again and again, as many beside each other as `--at-once` has
    places for. Those of one repetition run at the same time and take turns with the places; `--one-by-one` turns
    their order round instead.
    """
    out = [{"agents": a, "history": h, "loss": loss, "reps": [None] * args.reps} for a, h, loss in wanted]
    width = 1 if args.one_by_one else max(1, args.at_once // len(args.modes))
    todo = [(rep, g) for rep in range(args.reps) for g in out]
    known = threading.Event()

    def one(place, rep, g):
        turn = args.modes[rep % len(args.modes):] + args.modes[:rep % len(args.modes)]
        job = lambda slot, mode, gate: lambda: phase(args, slot, mode, g, args.seed + rep, gate)
        if args.one_by_one:
            got = [job(0, mode, threading.Barrier(1))() for mode in (turn[::-1] if rep % 2 else turn)]
        else:
            gate = threading.Barrier(len(turn))
            got = beside([job(place * len(turn) + slot, mode, gate) for slot, mode in enumerate(turn)])
        g["reps"][rep] = {f["mode"]: f for f in got if f}
        if len(g["reps"][rep]) < len(turn):
            known.set()

    while todo:
        now, todo = todo[:width], todo[width:]
        log("; ".join(f"{named(g)}, {rep + 1} of {args.reps}" for rep, g in now))
        beside([lambda place=place, rep=rep, g=g: one(place, rep, g) for place, (rep, g) in enumerate(now)])
        if known.is_set() and args.modes != ["off"]:
            log("this server has no deck.health.*: only `off` is measured")
            args.modes = ["off"]
    return out


def named(g):
    return f"{g['agents']} agents" + (" + history" if g["history"] else "") + ("" if g["loss"] else ", no loss")


# ---- the scenarios ---------------------------------------------------------------------


def batches(steps):
    """`[time, bytes]` of what was written at once."""
    out = []
    for t, n in steps:
        if out and t - out[-1][2] < 20:
            out[-1][1] += n
            out[-1][2] = t
        else:
            out.append([t, n, t])
    return [[t, n] for t, n, _ in out]


def a_day(of):
    """Bytes a day by the batches after the first one, which has the headers and began when the server did."""
    return None if len(of) < 2 else sum(n for _, n in of[1:]) / (of[-1][0] - of[0][0]) * DAY


def closed(args, slot, detail):
    """No Deck for `--closed` seconds; then one that asks what was meanwhile."""
    mode = "detail" if detail else "background"
    with stack.Stack(slot, args.work, args.server, args.client, max(args.agents), args.turns, None, {"rate": args.rate, "rtt": args.rtt, "loss": args.loss},
                     fake=args.fake) as s:
        if not s.knows_health():
            return {"mode": mode, "known": False}
        sampler = stack.Sampler(s)
        sampler.start()
        began, renew, cpu = time.monotonic(), 0.0, stack.cpu_s(s.server_pid)
        while (gone := time.monotonic() - began) < args.closed:
            if detail and gone >= renew:
                s.ask("deck.health.detail", {"on": True}, s.reach)
                renew += 240
            time.sleep(min(0.5, args.closed - gone))
        cpu = stack.cpu_s(s.server_pid) - cpu
        until = int(time.time() * 1000)
        s.start_client("view", 20, watch=True)
        s.hears("report", 200)
        rows = {r["seq"]: r for p in s.kept if p.get("at") == "page" for r in p.get("rows", [])}
        meanwhile = [r for r in rows.values() if s.server_from * 1000 <= r["at"] < until]
        sampler.end()
        steps = list(sampler.files.steps)
        s.end("server")
        at_stop = sampler.files.look() - sum(n for _, n in steps)
    seqs = sorted(r["seq"] for r in meanwhile)
    # (In detail more rows are made than are kept: the oldest are gone, none in between.)
    holes = (seqs[-1] - seqs[0] + 1 - len(seqs)) if seqs else None
    span = sum(r["span"] for r in meanwhile) / 1000
    return {"mode": mode, "known": True, "seconds": args.closed, "cpu_server": 100 * cpu / args.closed, "rows": len(seqs), "holes": holes,
            "covered_s": round(span, 1), "from_the_first": bool(seqs) and seqs[0] == 1, "batches": batches(steps),
            "bytes_a_day": a_day(batches(steps)), "bytes_at_stop": at_stop}


def cut(args, slot):
    """The link is cut for `--cut` seconds with the screen open: what was measured meanwhile comes afterwards."""
    with stack.Stack(slot, args.work, args.server, args.client, max(args.agents), args.turns, None, {"rate": args.rate, "rtt": args.rtt, "loss": args.loss},
                     fake=args.fake) as s:
        if not s.knows_health():
            return {"known": False}
        s.start_client("view", args.cut + 120, watch=True)
        s.hears("from", 260)
        time.sleep(17)  # (A pulse at least before it.)
        s.cut(True)
        t0 = time.time() * 1000
        time.sleep(args.cut)
        s.cut(False)
        t1 = time.time() * 1000
        meant = lambda: {r["seq"]: p["t"] for p in list(s.kept) if p.get("at") == "page" for r in p.get("rows", []) if t0 < r["at"] < t1}
        newest = lambda: max((r["at"] for p in list(s.kept) if p.get("at") == "page" for r in p.get("rows", [])), default=0)
        with contextlib.suppress(RuntimeError):
            stack.wait(lambda: newest() > t1, 100, "")
        time.sleep(17)
        came = meant()
        report = s.end_client()
        beats = [b for b in s.kept if b.get("at") == "beat"]
    during = [b for b in beats if t0 + 1000 < b["t"] < t1]
    after = [b["t"] - t1 for b in beats if b["t"] > t1 and b.get("rtt_us")]
    return {"known": True, "cut_s": args.cut, "rows_of_the_cut": len(came), "wanted": int(args.cut / 5) - 1, "holes": report["health"]["holes"],
            "early": sum(t < t1 for t in came.values()), "history_after_ms": round(max(came.values(), default=t1) - t1),
            "beats_in_the_cut": len(during), "answered_in_the_cut": sum(bool(b.get("rtt_us")) for b in during),
            "beat_after_ms": round(min(after)) if after else None}


# ---- what it says ----------------------------------------------------------------------


def verdicts(r):
    out = []

    def say(what, where, value, low, high, limit, verdict, note=""):
        out.append({"what": what, "where": where, "value": value, "low": low, "high": high, "limit": limit, "verdict": verdict, "note": note})

    for g in r["groups"]:
        name = named(g)
        off = [rep["off"] for rep in g["reps"] if "off" in rep]
        for mode, limits in LIMITS.items():
            pairs = [(rep["off"], rep[mode]) for rep in g["reps"] if "off" in rep and mode in rep]
            where = f"{name}, {mode}"
            if not pairs:
                if mode in r["config"]["modes"]:
                    say("all", where, None, None, None, None, OPEN, "not measured: no deck.health.*, or no `off` beside it")
                continue
            for what, limit, of in (
                ("CPU, % of a core", limits["cpu"], lambda f: f["cpu_server"] + f["cpu_bridge"]),
                ("RSS, KiB", limits["rss"], lambda f: (f["rss_max_kib"] or 0) + (f["bridges_max_kib"] or 0)),
                ("link, B/s", limits["link"], lambda f: f["link_bs"]),
            ):
                mean, low, high = stats.mean_ci([of(b) - of(a) for a, b in pairs])
                if what.startswith("link") and g["history"]:
                    continue  # (It is full either way: the difference says nothing.)
                note = f"payload {stats.mean_ci([b['payload_bs'] for _, b in pairs])[0]:.0f} B/s" if what.startswith("link") and not r["config"].get("desk") else ""
                say("+ " + what, where, mean, low, high, limit, stats.judge(low, high, limit), note)
            for kind in ("page", "ping"):
                a, b = [[f["calls"][kind]["ms"] for f in side] for side in zip(*pairs)]
                base = stats.at([ms for rep in a for ms in rep], 0.95)
                if base is None:
                    say(f"+ p95 {kind}, ms", where, None, None, None, None, OPEN, "no call was answered")
                    continue
                limit = stats.allowed_ms(base)
                more, low, high = stats.p95_ci(a, b)
                itself = stats.off_itself(a)
                say(f"+ p95 {kind}, ms", where, more, low, high, limit, stats.judge(low, high, limit),
                    f"off {base:.0f} ms, its repetitions differ by {itself:.0f}" if itself is not None else f"off {base:.0f} ms, one repetition")
            late = lambda side: sum(f["calls"][k]["timeouts"] + f["calls"][k]["failed"] for f in side for k in f["calls"])
            a, b = late([x for x, _ in pairs]), late([y for _, y in pairs])
            say("calls without an answer", where, b, None, None, a, PASS if b <= a else FAIL)
            errors = sum(f["errors"] for _, f in pairs)
            say("errors of health's own calls", where, errors, None, None, 0, PASS if errors == 0 else OPEN,
                next((f["first_error"] for _, f in pairs if f["first_error"]), "") or "")
        whole = [f for rep in g["reps"] for f in rep.values()]
        most = max((f["machine_cpu"] for f in whole), default=0)
        if most > 60:
            say("machine", name, most, None, None, 60, OPEN, "the machine was busy: these figures prove nothing")
        if off and any(f["disk_bytes"] for f in off):
            say("files of health in `off`", name, max(f["disk_bytes"] for f in off), None, None, 0, FAIL)

    for c in r.get("closed", []):
        where = f"no Deck, {c['mode']}"
        if not c["known"]:
            say("measured without a Deck", where, None, None, None, None, OPEN, "no deck.health.*")
            continue
        # (Raw rows are kept for 15 minutes.)
        whole = c["holes"] == 0 and c["covered_s"] >= 0.9 * min(c["seconds"], 600)
        say("rows of the time without a Deck", where, c["rows"], None, None, None, PASS if whole else FAIL, f"{c['holes']} missing, {c['covered_s']} s covered")
        limit = (DETAIL if c["mode"] == "detail" else NORMAL)["disk"]
        day = c["bytes_a_day"]
        say("disk, bytes a day", where, day, None, None, limit, OPEN if day is None else PASS if day <= limit else FAIL,
            f"{len(c['batches'])} batches" + (", two are needed: a longer --closed" if day is None else "") + f"; an orderly stop writes {c['bytes_at_stop']}")
    if c := r.get("cut"):
        if not c["known"]:
            say("history of a cut", "cut", None, None, None, None, OPEN, "no deck.health.*")
        else:
            whole = c["rows_of_the_cut"] >= c["wanted"] and c["holes"] == 0
            say("rows of the cut that came after it", "cut", c["rows_of_the_cut"], None, None, c["wanted"], PASS if whole else FAIL,
                f"after {c['history_after_ms']} ms; {c['holes']} missing")
            say("beats answered in the cut", "cut", c["answered_in_the_cut"], None, None, 0, PASS if c["answered_in_the_cut"] == 0 else FAIL,
                f"of {c['beats_in_the_cut']}; the first after it came after {c['beat_after_ms']} ms")
    return out


def num(v):
    if v is None:
        return "–"
    if isinstance(v, int) or abs(v) >= 1000:
        return f"{v:,.0f}".replace(",", " ")
    return f"{v:.2f}" if abs(v) < 10 else f"{v:.1f}"


def table(r):
    c = r["config"]
    out = [f"{c['cores']} cores, {c['mem_gib']} GiB, Linux {c['kernel']}; link {c['rate']:.0f} B/s each way, RTT {c['rtt']:.0f} ms, loss {c['loss']:.1%}; "
           f"{c['reps']} × {c['seconds']} s after {c['warm']} s, modes {'one by one' if c['one_by_one'] else 'at the same time, ' + str(c['at_once']) + ' servers at once'}; "
           f"{c['turns']} turns/s of all agents; a page each {c['probe_ms']} ms, a ping each {c['ping_ms']} ms; server {c['build']}"
           f"{'; beats and reads by Deck itself' if c.get('desk') else ''}"]
    if c["fake"]:
        out.append("\n**Made up: `--fake`. No figure here says anything.**")
    for g in r["groups"]:
        out.append(f"\n### {named(g)}\n")
        out.append("| Mode | CPU server + bridge, % | RSS, MiB | link, B/s (peak 1 s / 10 s) | health payload, B/s | page p50 / p95 / p99 / max, ms (n) | ping p50 / p95 / p99 / max, ms (n) | no answer |")
        out.append("|---|---|---|---|---|---|---|---|")
        for mode in MODES:
            these = [rep[mode] for rep in g["reps"] if mode in rep]
            if not these:
                continue
            mean = lambda of: stats.mean_ci([of(f) for f in these])[0]
            most = lambda key: max((f[key] for f in these if f[key]), default=None)
            row = []
            for kind in ("page", "ping"):
                s = stats.spread([ms for f in these for ms in f["calls"][kind]["ms"]])
                row.append(f"{num(s['p50'])} / {num(s['p95'])} / {num(s['p99'])} / {num(s['max'])} ({s['n']})")
            lost = sum(f["calls"][k]["timeouts"] + f["calls"][k]["failed"] for f in these for k in f["calls"])
            out.append(f"| {mode} | {mean(lambda f: f['cpu_server']):.2f} + {mean(lambda f: f['cpu_bridge']):.2f} | {mean(lambda f: (f['rss_max_kib'] or 0) / KIB):.1f} | "
                       f"{mean(lambda f: f['link_bs']):.0f} ({num(most('link_peak_1s'))} / {num(most('link_peak_10s'))}) | "
                       f"{'not counted' if c.get('desk') else num(mean(lambda f: f['payload_bs']))} | {row[0]} | {row[1]} | {lost} |")
    out += ["\n### Against the limits of #170\n", "| | Where | Value | 95 % of it lies in | Limit | |", "|---|---|---|---|---|---|"]
    quiet = [v for v in r["verdicts"] if v["verdict"] == PASS and not v["value"] and not v["limit"]]
    for v in (v for v in r["verdicts"] if v not in quiet):
        inside = f"{num(v['low'])} … {num(v['high'])}" if v["low"] is not None else "–"
        out.append(f"| {v['what']} | {v['where']} | {num(v['value'])} | {inside} | {num(v['limit'])} | **{v['verdict']}** {v['note']} |")
    if quiet:
        out.append(f"\nNone, as it should be, in {len(quiet)} places: " + ", ".join(sorted({v["what"] for v in quiet})) + ".")
    return "\n".join(out)


def finish(args, r):
    r["verdicts"] = verdicts(r)
    said = table(r)
    if args.out:
        with open(args.out, "w") as f:
            json.dump(r, f, indent=1)
        with open(os.path.splitext(args.out)[0] + ".md", "w") as f:
            f.write(said + "\n")
    print(said)
    of = [v["verdict"] for v in r["verdicts"]]
    print(f"\n{of.count(PASS)} PASS, {of.count(FAIL)} FAIL, {of.count(OPEN)} OPEN")
    return 1 if FAIL in of else 3 if OPEN in of or not of else 0


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("what", choices=["modes", "closed", "cut", "all", "report"])
    p.add_argument("file", nargs="?", help="`report`: a result")
    p.add_argument("--server")
    p.add_argument("--client")
    p.add_argument("--agents", default="0,100", help="how many hosts, one group for each number; the scenarios take the largest")
    p.add_argument("--modes", default=",".join(MODES))
    p.add_argument("--history", action="store_true", help="a group more: a big transcript loads the whole time (P3); `all` has it anyway, and one without loss")
    p.add_argument("--seconds", type=int, default=60, help="of one mode once")
    p.add_argument("--warm", type=int, default=15, help="before them")
    p.add_argument("--reps", type=int, default=4)
    p.add_argument("--closed", type=int, default=TWO_BATCHES, help="s without a Deck")
    p.add_argument("--cut", type=int, default=60, help="s without a link")
    p.add_argument("--at-once", type=int, default=8, help="so many servers, each with its link and its Deck, beside each other")
    p.add_argument("--one-by-one", action="store_true", help="modes after each other, not beside each other")
    p.add_argument("--turns", type=float, default=2, help="turns that end by themselves, a second, all agents together")
    p.add_argument("--probe-ms", type=int, default=250)
    p.add_argument("--ping-ms", type=int, default=500)
    p.add_argument("--rate", type=float, default=100_000)
    p.add_argument("--rtt", type=float, default=190)
    p.add_argument("--loss", type=float, default=0.01)
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--out", help="JSON; the table goes beside it as .md")
    p.add_argument("--work", help="a folder for logs, kept; else one that goes when all went well")
    p.add_argument("--desk", action="store_true", help="Deck's own engine sends the beats and reads (a client built with `--features desk`)")
    p.add_argument("--fake", action="store_true", help="try this program with a server without deck.health.*")
    args = p.parse_args()
    if args.what == "report":
        with open(args.file) as f:
            r = json.load(f)
        args.out = None
        return finish(args, r)
    if not args.server or not args.client:
        p.error("--server and --client are needed")
    args.agents = [int(n) for n in args.agents.split(",")]
    args.modes = args.modes.split(",")
    if set(args.modes) - set(MODES):
        p.error("unknown mode")
    asked = list(args.modes)
    given, args.work = args.work, args.work or tempfile.mkdtemp(prefix="hb.")
    mem = int(stack.text("/proc/meminfo").split()[1])
    r = {"config": {**{k: getattr(args, k) for k in ("agents", "seconds", "warm", "reps", "one_by_one", "at_once", "turns", "probe_ms", "ping_ms", "rate", "rtt", "loss", "seed", "desk", "fake")},
                    "modes": asked, "cores": os.cpu_count(), "mem_gib": round(mem / MIB), "kernel": platform.release(),
                    "build": stack.build_of(args.server), "load_before": os.getloadavg()}, "groups": []}

    def measure():
        out = []
        if args.what in ("modes", "all"):
            wanted = [(n, False, args.loss) for n in args.agents]
            if args.history or args.what == "all":
                wanted.append((max(args.agents), True, args.loss))
            if args.what == "all" and args.loss:
                wanted.append((max(args.agents), False, 0.0))
            out = groups(args, wanted)
        if args.what in ("cut", "all"):
            log(f"the link is cut for {args.cut} s")
            r["cut"] = beside([lambda: cut(args, 0)])[0]
        return out

    with stack.machine():
        jobs = [measure]
        if args.what in ("closed", "all"):
            # (Beside the rest: it is as long as all of that, and does nearly nothing.)
            log(f"no Deck for {args.closed} s")
            jobs += [lambda: closed(args, "closed", False), lambda: closed(args, "lease", True)]
        r["groups"], *r["closed"] = beside(jobs)
    if not given:
        shutil.rmtree(args.work, ignore_errors=True)
    return finish(args, r)


if __name__ == "__main__":
    sys.exit(main())
