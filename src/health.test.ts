import { afterEach, describe, expect, it } from "vitest";
import sample from "./fixtures/health-view.json";
import { setLexiconPreference } from "./appearance";
import type { CallsShown, Cover, Finding, View } from "./health-rpc";
import {
  RANGES, bandsOf, callRows, chartsOf, columnsPath, coverText, failedText, figure, gapRuns, ioOf, linePath, marksOf, newest, niceTop, pointAt, procName, sentence, span, stateOf, timeTicks, topRows, verdictOf, whyNone,
} from "./health";
import { healthScene } from "./standin-health";

afterEach(() => setLexiconPreference("netrunner"));

const NOW = Date.UTC(2026, 11, 27, 12, 0, 0);
const view = (kind: string, range: keyof typeof RANGES = "15m"): View => healthScene(kind).view(RANGES[range], NOW);
const TROUBLES = ["cpu", "swap", "disk", "queue", "handler", "ui", "transport", "net_here"];

describe("figures", () => {
  it("take their unit from the column's name", () => {
    expect([figure("cpu_pm", 974), figure("cpu_pm", 4), figure("cpu_pm", 0), figure("rtt_us", 640), figure("rtt_us", 51_300), figure("rtt_us", 1_900_000), figure("ui_lag_ms", 1940), figure("load_c", 2140)])
      .toEqual(["97%", "<1%", "0%", "0.6 ms", "51 ms", "1.9 s", "1.9 s", "21.4"]);
    expect([figure("swap_in_bs", 51 * 1024 * 1024), figure("rss_kib", 2048), figure("mem_avail_mib", 510), figure("q_bytes", 900), figure("streams", 1200)]).toEqual(["51 MB/s", "2 MB", "510 MB", "900 B", "1,200"]);
  });
  it("one that is not known is a dash with its reason, and never 0", () => {
    const cover = { side: "node", caps: { disk_lat_us: "denied" } } as unknown as Cover;
    expect(figure("disk_lat_us", null)).toBe("—");
    expect([whyNone(cover, "disk_lat_us"), whyNone(cover, "rtt_us"), whyNone({ side: "desk", caps: {} } as unknown as Cover, "ui_lag_ms")])
      .toEqual(["Deck is not allowed to read it", "not measured yet", "not measured while the window is hidden"]);
    expect(ioOf({ kind: "other", procs: 1, cpu_pm: 0, rss_kib: 0, rd_bs: null, wr_bs: null })).toBeNull();
  });
  it("times of the clock", () => expect([span(4000), span(240_000), span(3_600_000), span(65 * 60_000 + 3_600_000), span(51 * 3_600_000)]).toEqual(["4 s", "4 min", "60 min", "2 h 5 min", "2 d 3 h"]));
});

describe("the answer", () => {
  it("is good only when all five places were measured and are fine", () => {
    expect(verdictOf(view("ok"), false)).toMatchObject({ kind: "clear", why: [] });
    const v = view("ok");
    v.chain[2].state = "unknown";
    expect(verdictOf(v, false)).toMatchObject({ kind: "partly", why: ["not known: QUEUES"] });
  });
  it("is never good on data that are old, missing, early or from an answer that is late", () => {
    const old = view("ok"), none = view("ok"), lost = view("ok"), early = view("ok");
    old.cover[0].stale = true;
    none.cover[0].age_ms = null;
    lost.connected = false;
    early.early = true;
    for (const v of [old, none, lost, early]) expect([verdictOf(v, false).kind, stateOf(v, "server", false)]).not.toContain("clear");
    for (const v of [old, none, lost, early]) expect(stateOf(v, "server", false)).toBe("unknown");
    expect(verdictOf(view("ok"), true).kind).toBe("unknown");
    expect(verdictOf(view("empty"), false).kind).toBe("unknown");
  });
  it("a finding on old data was one when last seen, not one of now", () => {
    expect(verdictOf(view("stale"), false)).toMatchObject({ kind: "seen", now: [{ kind: "cpu" }] });
    expect(verdictOf(view("cpu"), false).kind).toBe("found");
    expect(verdictOf(view("cpu"), true).kind).toBe("seen");
  });
  it("the short report alone shows trouble of the node before the rest has come", () => {
    const v = view("early");
    expect([verdictOf(v, false).kind, stateOf(v, "server", false)]).toEqual(["found", "bad"]);
  });
  it("something slow without a finding is said, not called good", () => {
    const v = view("ok");
    v.chain[1].state = "slow";
    expect(verdictOf(v, false).kind).toBe("unclear");
  });
  it("two at once are both told, and what is over stands apart", () => {
    const r = verdictOf(view("mixed"), false);
    expect([r.now.map((f) => f.kind), r.earlier.map((f) => f.kind)]).toEqual([["cpu", "transport"], ["memory"]]);
  });
});

describe("findings as sentences", () => {
  const say = (f: Finding, name: string | null = "build") => sentence(f, NOW, "alpha", () => name);
  it("who, what, who leads, how much and for how long", () => {
    expect(say(view("cpu").findings[0])).toBe("Node alpha: CPU redlined, build leads, 97% for 4 min");
    expect(say(view("cpu").findings[0], null)).toBe("Node alpha: CPU redlined, unnamed daemon leads, 97% for 4 min");
    expect(say(view("ui").findings[0])).toBe("This computer: Deck's window stutters, window late by 1.9 s for 4 min");
    expect(say(view("mixed").findings[2])).toBe("Node alpha: too little memory, build leads, read back from swap 44 MB/s, lasted 3 min");
  });
  it("a side of the network is only named when it is known", () => {
    expect(say(view("transport").findings[0])).toContain("on which side is not known");
    expect(say(view("net_here").findings[0])).toContain("on this computer's side");
  });
  it("in every lexicon's own words", () => {
    setLexiconPreference("standard");
    expect(say(view("cpu").findings[0])).toBe("Server alpha: CPU overloaded, build leads, 97% for 4 min");
    setLexiconPreference("zen");
    expect(say(view("cpu").findings[0])).toBe("Temple alpha: CPU overburdened, build leads, 97% for 4 min");
  });
  it("each kind of trouble has words, and figures that prove it", () => {
    for (const k of TROUBLES) for (const f of view(k).findings) {
      expect(say(f), k).not.toMatch(/undefined|_/);
      expect(f.facts.some((x) => x.limit !== undefined), k).toBe(true);
    }
  });
});

describe("charts", () => {
  it("the sample: seven of them, node and computer apart, memory as the part in use", () => {
    const c = chartsOf(sample as unknown as View);
    expect(c.map((x) => [x.id, x.there?.side ?? null, x.here?.side ?? null])).toEqual([
      ["cpu", "node", "desk"], ["memory", "node", "desk"], ["swap", "node", "desk"], ["disk", "node", "desk"], ["trip", "link", null], ["queue", "node", "link"], ["window", null, "desk"],
    ]);
    expect(newest(c[1].there)).toBeGreaterThan(300);
    expect(c[0].limit).toBe(900);
  });
  it("lines nobody sent leave the chart there, without a figure", () => {
    const v = view("ok");
    v.lines = [];
    expect(chartsOf(v).every((c) => c.there === null && c.here === null)).toBe(true);
    expect(newest(null)).toBeNull();
  });
  it("a gap is no column, no line and no 0; a known 0 is a line at the bottom", () => {
    expect(gapRuns([1, null, null, 2, null])).toEqual([[1, 2], [4, 4]]);
    expect(columnsPath([null, 0], 100, 20, 40)).toBe("M10 40V39H18.5V40Z");
    expect(linePath([10, 20, null, 30, null], 100, 50, 40)).toBe("M5 36L15 32M30 28H40");
    expect(columnsPath([null, null], 100, 20, 40) + linePath([null], 100, 20, 40)).toBe("");
  });
  it("noise near nothing does not fill a scale", () => expect([niceTop(3, 200), niceTop(1940, 200), niceTop(3 * 1024 * 1024, 1024 * 1024, true)]).toEqual([200, 2000, 5 * 1024 * 1024]));
  it("a pointer meets the point it stands on, and none outside", () => expect([pointAt(0, 100, 10), pointAt(99.9, 100, 10), pointAt(-1, 100, 10), pointAt(100, 100, 10), pointAt(5, 0, 10)]).toEqual([0, 9, null, null, null]));
  it("ticks never meet and stay in the period", () => {
    for (const [id, ms] of Object.entries(RANGES)) for (const w of [240, 700, 1300]) {
      const t = timeTicks(NOW - ms, NOW, w), px = t.map((k) => ((k.at - NOW + ms) / ms) * w);
      expect(t.length, id).toBeGreaterThan(0);
      expect(px.every((x, i) => x >= 0 && x <= w && (!i || x - px[i - 1] >= 85)), `${id} ${w}`).toBe(true);
    }
  });
  it("events that stand close share a mark, and trouble among them shows", () => {
    const v = view("cpu"), m = marksOf(v, 700);
    expect(m.map((x) => [x.kind, x.list.length])).toEqual([["start", 1], ["back", 1], ["trouble", 2]]);
    expect(bandsOf(v, 700)).toHaveLength(1);
    // What was last heard of goes on until then, not until now.
    const seen = bandsOf(view("stale"), 900)[0];
    expect(seen[0] + seen[1]).toBeCloseTo(900 - 185, 0);
  });
});

describe("programs and requests", () => {
  it("lead by the resource asked for; names only where Deck knows them", () => {
    const top = view("disk").top_node, names = (by: "cpu" | "io") => topRows(top, by).slice(0, 2).map((p) => procName(p, "node", (x) => (x.pane === "w1:p1" ? "build" : null)));
    expect([names("io"), names("cpu")]).toEqual([["indexer", "build"], ["indexer", "unnamed daemon"]]);
    expect(topRows(null, "cpu")).toEqual([]);
    expect(topRows({ ...top!, cpu: [0, 250] }, "cpu")).toHaveLength(1);
  });
  it("the parts of a request make a whole, with rest and credit as one", () => {
    const rows = callRows(view("transport").calls), open = rows.find((r) => r.group === "open")!;
    expect(Object.values(open.parts!).reduce((a, b) => a + b, 0)).toBeCloseTo(100);
    expect([open.most, failedText(rows.find((r) => r.group === "state")!)]).toEqual(["transport", "3 no answer"]);
    expect(open.node!.run).toBeGreaterThan(0);
  });
  it("too few give no percentile, and one that was not taken apart no shares", () => {
    const rows = callRows(view("ok").calls);
    expect(rows.find((r) => r.group === "git")).toMatchObject({ n: 3, p95: null });
    expect(rows.find((r) => r.group === "accounts")).toMatchObject({ n: 12, parts: null, most: null });
    expect(callRows([{ side: "node", group: "open", part: "run", n: 9 } as CallsShown])).toEqual([]);
  });
  it("ages go on between two answers, and gaps are counted", () => {
    const c = view("ok").cover[0];
    expect(coverText(c, 8600)).toEqual({ text: "12 s old · every 5 s · 1 gap, 50 s missing", bad: false });
    expect(coverText({ ...c, age_ms: null }, 0).bad).toBe(true);
  });
});
