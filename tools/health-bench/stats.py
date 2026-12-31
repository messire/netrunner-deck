"""What figures of several repetitions say, and what they do not."""
import random
import statistics

# Student's t for a two-sided 95 %, by degrees of freedom.
T95 = [None, 12.71, 4.30, 3.18, 2.78, 2.57, 2.45, 2.36, 2.31, 2.26, 2.23, 2.20, 2.18, 2.16, 2.14, 2.13]

PASS, FAIL, OPEN = "PASS", "FAIL", "OPEN"


def at(ms, q):
    """The nearest rank, as `sync-bench` has it."""
    ms = sorted(ms)
    return ms[round((len(ms) - 1) * q)] if ms else None


def spread(ms, timeouts=0, failed=0):
    return {"n": len(ms), "p50": at(ms, 0.5), "p95": at(ms, 0.95), "p99": at(ms, 0.99), "max": max(ms, default=None),
            "timeouts": timeouts, "failed": failed}


def mean_ci(values):
    """The mean and its 95 % interval; without an interval for fewer than two."""
    values = [v for v in values if v is not None]
    if not values:
        return None, None, None
    mean = statistics.fmean(values)
    if len(values) < 2:
        return mean, None, None
    t = T95[len(values) - 1] if len(values) <= len(T95) else 2.0
    half = t * statistics.stdev(values) / len(values) ** 0.5
    return mean, mean - half, mean + half


def judge(low, high, limit):
    """The whole interval under the limit passes, all of it above fails; else, or without one, it is not shown."""
    if low is None or high is None:
        return OPEN
    if high <= limit:
        return PASS
    return FAIL if low > limit else OPEN


def p95_ci(off, mode, rounds=400, seed=1):
    """How much later the p95 of `mode` is than that of `off`, and the 95 % interval of that.

    Both are lists of repetitions, each a list of durations; the n-th of both ran at the same time. Resampled
    are repetitions, and calls in them: calls of one repetition had the same luck with the link.
    """
    whole = lambda reps: [ms for rep in reps for ms in rep]
    a, b = at(whole(off), 0.95), at(whole(mode), 0.95)
    pairs = [(x, y) for x, y in zip(off, mode) if x and y]
    if a is None or b is None or len(pairs) < 2:
        return (None if a is None or b is None else b - a), None, None
    rnd = random.Random(seed)
    found = []
    for _ in range(rounds):
        picked = [rnd.choice(pairs) for _ in pairs]
        found.append(at([v for _, y in picked for v in rnd.choices(y, k=len(y))], 0.95)
                     - at([v for x, _ in picked for v in rnd.choices(x, k=len(x))], 0.95))
    found.sort()
    return b - a, found[round(0.025 * (rounds - 1))], found[round(0.975 * (rounds - 1))]


def allowed_ms(off_p95):
    """#170: the base's p95 and the larger of 5 % and 10 ms."""
    return max(0.05 * off_p95, 10.0)


def off_itself(reps):
    """How far the p95 of the repetitions of `off` are apart: less than this no difference means anything."""
    of = [at(rep, 0.95) for rep in reps if rep]
    return max(of) - min(of) if len(of) > 1 else None
