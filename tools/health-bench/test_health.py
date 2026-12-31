#!/usr/bin/env python3
"""Checks in a second, without a server and without root, that nothing passes by silence."""
import os
from types import SimpleNamespace

import faults
from stats import FAIL, OPEN, PASS, allowed_ms, judge, mean_ci, off_itself, p95_ci, spread

# One repetition, or a wide one, shows nothing.
assert judge(*mean_ci([1.0])[1:], 5) == OPEN and judge(*mean_ci([])[1:], 5) == OPEN
assert judge(*mean_ci([1.0, 1.1, 0.9])[1:], 5) == PASS
assert judge(*mean_ci([9.0, 9.1, 8.9])[1:], 5) == FAIL
assert judge(*mean_ci([1.0, 9.0])[1:], 5) == OPEN
assert allowed_ms(100) == 10 and allowed_ms(400) == 20

calls = [[200 + i % 20 for i in range(200)] for _ in range(4)]
later = [[ms + 50 for ms in rep] for rep in calls]
assert judge(*p95_ci(calls, calls)[1:], 10) == PASS
assert judge(*p95_ci(calls, later)[1:], 10) == FAIL
assert judge(*p95_ci(calls[:1], calls[:1])[1:], 10) == OPEN and judge(*p95_ci(calls, [[]] * 4)[1:], 10) == OPEN
assert off_itself(calls) == 0 and off_itself(calls[:1]) is None and spread([])["p95"] is None

# Who took the CPU: named, not named though clear, somebody else named, and other work beside it.
AGENT = {"kind": "agent", "pane": "bench10:p1000"}
ALL = os.cpu_count() * 1000


def verdict(lead, mine, other):
    peak = {"list": [{**AGENT, "cpu_pm": mine}, {"kind": "other", "name": "rustc", "cpu_pm": other}], "cpu": [0, 1]}
    f = {"kind": "cpu", "side": "node", "facts": [], "lead": lead}
    e = {"kind": "cpu", "facts": [{"col": "cpu_pm", "value": 1000}], "at_peak": peak}
    return faults.Names("agent", "bench10:p1000").judge(
        SimpleNamespace(desk=True, views=[1], of_node=[e], findings=lambda: [(0, f)], events=lambda kind: [e]))[0]


assert verdict(AGENT, ALL * 0.9, ALL * 0.05) == PASS
assert verdict(None, ALL * 0.9, ALL * 0.05) == FAIL
assert verdict(None, ALL * 0.4, ALL * 0.3) == OPEN
assert verdict({"kind": "other", "name": "rustc"}, ALL * 0.4, ALL * 0.3) == FAIL

# Silence of the node or of Deck is no proof that nothing false was said.
silent = SimpleNamespace(desk=True, views=[], of_node=[], findings=lambda *a: [], events=lambda kind: [])
for case in faults.CASES:
    assert all(c.judge(silent)[0] != PASS for c in case.checks), case.name
print("ok")
