#!/usr/bin/env python3
"""That the counting is right, on files: `python3 tools/usage-scenarios/test_count.py`. Nothing is started."""
import copy
import json
import os
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import count  # noqa: E402

# A real conversation without its texts, of the crate that counts for the server.
REAL = os.path.join(HERE, "..", "..", "server", "crates", "deck-usage", "fixtures")


def rows(*path):
    with open(os.path.join(*path), encoding="utf-8") as f:
        return count.rows(f.read())


class Count(unittest.TestCase):
    def test_a_real_conversation_and_its_subagent(self):
        files = [rows(REAL, "session.jsonl"), rows(REAL, "subagent.jsonl")]
        got = count.count(files, [])
        # The same as `a_chat_adds_up_to_what_claude_says_it_spent`, without the rest.
        self.assertEqual((got["calls"], got["tokens"]), (6, {"in": 12, "out": 161, "cr": 29871, "cw": 9258}))
        self.assertEqual(count.count([*files, files[0]], []), got, "a second copy counts nothing twice")

    def test_a_main_its_events_and_its_reviews(self):
        main, log = rows(HERE, "fixtures", "main.jsonl"), rows(HERE, "fixtures", "calls.jsonl")
        got = count.count([main], log, count.ms_of("2026-12-29T10:00:00Z"), count.ms_of("2026-12-29T10:00:30Z"))
        # What was before the start is not in it; of a call that was cut the output is not known.
        self.assertEqual(got, {"calls": 3, "tokens": {"in": 3, "out": 60, "cr": 1000, "cw": 700}, "time_s": 30.0,
                               # The name of an event in a worker's own words is none; one of them was told by two messages.
                               "events_seen": 3, "events_twice": 1, "reviews": 2, "first_reviews": 1})

    def test_two_runs(self):
        s = {"ok": True, "calls": 10, "tokens": {"in": 10, "out": 100, "cr": 900, "cw": 990}, "time_s": 5.0,
             "events_seen": 4, "events_twice": 0, "reviews": 2, "first_reviews": 1}
        before = {"v": 1, "scenarios": {"S2": s}}
        after = copy.deepcopy(before)
        after["scenarios"]["S2"].update(calls=8, tokens={"in": 8, "out": 80, "cr": 700, "cw": 712})
        table, wrong = count.compare(before, after)
        self.assertEqual(wrong, [])
        self.assertIn("-20.0%", next(line for line in table if " calls " in line))
        self.assertEqual(next(line for line in table if " tokens " in line).split(), ["S2", "tokens", "2000", "1500", "-25.0%"])
        for change in ({"events_seen": 3}, {"events_twice": 1}, {"reviews": 1}, {"first_reviews": 0}, {"ok": False}):
            worse = copy.deepcopy(before)
            worse["scenarios"]["S2"].update(change)
            self.assertEqual(len(count.compare(before, worse)[1]), 1, change)
        self.assertEqual(len(count.compare(before, {"v": 1, "scenarios": {}})[1]), 1)


if __name__ == "__main__":
    unittest.main()
