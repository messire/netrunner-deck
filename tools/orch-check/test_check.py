#!/usr/bin/env python3
"""Checks in a second, without cargo, that check.py reads what the tests say."""
import check

SAID = "\n".join('ORCH {"criterion":"%s","ok":true,"with":"fake","what":"w"}' % c for c in check.SAID)
LEAKS = "\n".join(f"test {n} ... ok" for names in check.LEAK.values() for n in names)
ALL = f"""running 3 tests
test whole::an_unusual_piece ... {SAID}
ORCH-REPORT {{"with":"fake"}}
ok
test leak::a_gap ... ignored, open: a gap
{LEAKS}
test result: ok."""


def rows(text):
    return {r["criterion"]: r for r in check.in_process(text)}


all_ = rows(ALL)
assert all(r.get("ok") for c, r in all_.items() if not c.startswith("OPEN.")), all_
assert all_["OPEN.a_gap"]["skipped"] and "ok" not in all_["OPEN.a_gap"]
assert check.report(ALL) == {"with": "fake"}

# Nothing was built, a test failed in the middle: nothing passes by silence.
assert not any(r["ok"] for r in check.in_process("error: could not compile"))
half = rows('test whole::x ... ORCH {"criterion":"A1.contract","ok":false,"with":"fake","what":"w"}\nFAILED')
assert not any(r["ok"] for r in half.values())
assert not any(r["ok"] for r in check.by_name(check.ON_SERVER, {}))
assert all(r["skipped"] and r["with"] == "real" for home in (None, "/nowhere") for r in check.real(home))
print("ok")
