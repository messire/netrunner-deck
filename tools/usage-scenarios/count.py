"""Counts what a scenario spent, from what was written down while it ran, and compares two runs. Reads only.

Calls of chats come from the transcripts of Claude Code (each line has the call's `message.id` and `usage`), those of runs
without a transcript, and the reviews, from the made-up `claude`'s own `calls.jsonl`."""
import datetime
import json
import re

CLASSES = {"in": "input_tokens", "out": "output_tokens", "cr": "cache_read_input_tokens", "cw": "cache_creation_input_tokens"}
SIGNAL = "[deck:worker-events]"
EVENT = re.compile(r"\(event ([^)\s]+)\)")
# What no saving may cost.
MUST = ("events_seen", "reviews", "first_reviews")


def rows(text):
    """The whole lines of a file; one that was cut is none."""
    out = []
    for line in text.splitlines():
        try:
            v = json.loads(line)
        except ValueError:
            continue
        if isinstance(v, dict):
            out.append(v)
    return out


def ms_of(text):
    return int(datetime.datetime.fromisoformat(text.replace("Z", "+00:00")).timestamp() * 1000)


def words(message):
    content = message.get("content")
    if isinstance(content, str):
        return content
    return "\n".join(p.get("text", "") for p in content or [] if isinstance(p, dict) and p.get("type") == "text")


def said(transcripts, log, since=0):
    """All calls by id, however often a line or a file repeats one; the events each signal named; the reviews."""
    calls, events, reviews = {}, {}, {}

    def call(id_, model, usage, whole):
        c = calls.setdefault(id_, {"model": model, **{k: 0 for k in CLASSES}})
        for k, name in CLASSES.items():
            # Without its end the output is only a placeholder.
            if whole or k != "out":
                c[k] = max(c[k], usage.get(name) or 0)

    for lines in transcripts:
        for v in lines:
            message = v.get("message") or {}
            if not v.get("timestamp") or ms_of(v["timestamp"]) < since:
                continue
            if v.get("type") == "assistant" and message.get("id") and message.get("model") != "<synthetic>":
                call(message["id"], message.get("model"), message.get("usage") or {}, bool(message.get("stop_reason")))
            if v.get("type") == "user" and words(message).startswith(SIGNAL):
                # The first line names them; what stands below is the workers' own.
                for id_ in EVENT.findall(words(message).split("\n", 1)[0]):
                    events.setdefault(id_, set()).add(v.get("uuid"))
    for v in log:
        if v.get("at", 0) < since:
            continue
        if v.get("k") == "call":
            call(v["id"], v.get("model"), v["usage"], True)
        if v.get("k") == "event":
            events.setdefault(v["id"], set()).add(v["by"])
        if v.get("k") == "review":
            reviews[v["id"]] = v["first"]
    return calls, events, reviews


def count(transcripts, log, since=0, until=0):
    calls, events, reviews = said(transcripts, log, since)
    return {
        "calls": len(calls),
        "tokens": {k: sum(c[k] for c in calls.values()) for k in CLASSES},
        "time_s": round(max(until - since, 0) / 1000, 1),
        "events_seen": len(events),
        "events_twice": sum(len(by) > 1 for by in events.values()),
        "reviews": len(reviews),
        "first_reviews": sum(reviews.values()),
    }


def flat(s):
    return {**{k: v for k, v in s.items() if isinstance(v, (int, float)) and not isinstance(v, bool)},
            **{f"tokens.{k}": v for k, v in s["tokens"].items()}, "tokens": sum(s["tokens"].values())}


def compare(before, after):
    """(the lines of a table, what went wrong). A saving that loses an event or a review is none."""
    table, wrong = [], []
    for name in sorted(set(before["scenarios"]) | set(after["scenarios"])):
        a, b = before["scenarios"].get(name), after["scenarios"].get(name)
        if not a or not b:
            wrong.append(f"{name}: only in one of the files")
            continue
        for which, s in (("before", a), ("after", b)):
            if not s.get("ok"):
                wrong.append(f"{name}: did not come to its end {which}: {s.get('why', '')}")
        x, y = flat(a), flat(b)
        for k in ("calls", "tokens", *(f"tokens.{c}" for c in CLASSES), "time_s", "events_seen", "events_twice", "reviews", "first_reviews"):
            change = "" if x[k] == y[k] else f"{(y[k] - x[k]) / x[k]:+.1%}" if x[k] else "new"
            table.append(f"{name:4} {k:14} {x[k]:>12} {y[k]:>12} {change:>9}")
        for k in MUST:
            if y[k] < x[k]:
                wrong.append(f"{name}: {k} fell from {x[k]} to {y[k]}")
        if y["events_twice"] > x["events_twice"]:
            wrong.append(f"{name}: {y['events_twice']} events were told twice")
    return table, wrong
