import { afterEach, describe, expect, it } from "vitest";
import sample from "./fixtures/health-view.json";
import made from "./fixtures/health-view-deck.json";
import { setLexiconPreference } from "./appearance";
import { PLACES, type CallsShown, type Cover, type EventShown, type Finding, type View } from "./health-rpc";
import {
  RANGES, bandsOf, callRows, chartsOf, colAbout, colName, columnsPath, coverText, eventText, factText, failedText, figure, gapRuns, ioOf, linePath, marksOf, newest, niceTop, placeName, pointAt, procName, readingsOf, sentence, span, stateOf, timeTicks, topRows, verdictOf, whyNone,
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
    expect(coverText(c, 8600)).toEqual({ text: "12 s old · every 5 s · 1 gap, 50 s missing", age: "12 s old · every 5 s", gaps: "1 gap, 50 s missing", bad: false });
    expect(coverText({ ...c, age_ms: null }, 0).bad).toBe(true);
  });
});

describe("what Rust makes", () => {
  // `src-tauri/src/health/show_tests.rs` writes this file and fails when it is another one.
  const v = made as unknown as View;
  /** The names in it by where they stand; those that may be left out have a `?`. */
  const SHAPE: Record<string, string> = {
    "": "v now from to step support connected early detail_until cover chain findings lines calls queues events top_node top_desk",
    cover: "side age_ms stale every_ms gaps loading caps fixed",
    chain: "place state facts",
    facts: "side? col value limit?",
    findings: "kind place side sure net? began ended facts or lead?",
    lines: "side col mean max",
    calls: "side group part n mean_us p95_us p99_us max_us timeouts cancelled errors unsplit",
    queues: "prio n bytes oldest_ms in_bs out_bs",
    events: "side id kind began peak ended again facts before? at_peak?",
    top: "at span list cpu rss io seen hidden",
    list: "kind name? pane? session? procs cpu_pm rss_kib rd_bs wr_bs",
  };
  const shapes = (x: unknown, at: string): string[] => {
    if (Array.isArray(x)) return x.flatMap((y) => shapes(y, at));
    if (x === null || typeof x !== "object" || at === "caps" || at === "fixed") return [];
    const names = SHAPE[at]?.split(" ") ?? [], has = Object.keys(x);
    return [
      ...has.filter((k) => !names.includes(k) && !names.includes(`${k}?`)).map((k) => `${at}.${k} is new`),
      ...names.filter((k) => !k.endsWith("?") && !has.includes(k)).map((k) => `${at}.${k} is missing`),
      ...Object.entries(x).flatMap(([k, y]) => shapes(y, /^(top_|before|at_peak)/.test(k) ? "top" : k === "lead" ? "list" : k)),
    ];
  };
  it("has the shape this side reads, and so has the sample", () => {
    expect(shapes(v, "")).toEqual([]);
    expect(shapes(sample, "")).toEqual([]);
    expect(v.chain.map((s) => s.place)).toEqual([...PLACES]);
    const points = (v.to - v.from) / v.step;
    expect(v.lines.every((l) => l.mean.length === points && l.max.length === points)).toBe(true);
  });
  it("is told in words: the finding, its figures, the calls and the charts", () => {
    const verdict = verdictOf(v, false);
    expect([verdict.kind, stateOf(v, "server", false)]).toEqual(["found", "bad"]);
    expect(sentence(verdict.now[0], v.now, "alpha", () => "build")).toMatch(/^Node alpha: CPU redlined, build leads, 97% for /);
    const charts = chartsOf(v);
    expect(newest(charts.find((c) => c.id === "trip")!.there)).toBe(48_000);
    expect(newest(charts.find((c) => c.id === "memory")!.here)).not.toBeNull();
    // Nobody measured the computer's disk: that is no 0.
    expect(newest(charts.find((c) => c.id === "disk")!.here)).toBeNull();
    const rows = callRows(v.calls);
    // (One call says nothing of 95 of 100.)
    expect(rows.find((r) => r.group === "open")).toMatchObject({ n: 6, node: { run: null } });
    expect(rows.find((r) => r.group === "act")).toMatchObject({ timeouts: 1 });
    expect(v.events.map(eventText).join()).not.toMatch(/undefined|_/);
  });
});

describe("names of figures that are no column", () => {
  it("have words and units, one group of requests by its own name", () => {
    const fact = (col: string, value: number, limit?: number) => factText({ col, value, limit });
    expect([fact("run_us.open", 1_900_000, 1_000_000), fact("wait_us.git", 640_000), fact("calls_way_us", 300_000), fact("gap_ms", 45_000)])
      .toEqual(["OPEN COMMS: handled in 1.9 s (limit 1 s)", "GIT: in line for 640 ms", "requests on the way for 300 ms", "not measured for 45 s"]);
    expect(["run_us.open", "wait_us.git", "calls_way_us", "gap_ms"].every((c) => colAbout(c))).toBe(true);
    setLexiconPreference("standard");
    expect(fact("run_us.open", 1_900_000)).toBe("SHOW CHAT: handled in 1.9 s");
    setLexiconPreference("zen");
    expect(fact("run_us.open", 1_900_000)).toMatch(/: handled in 1\.9 s$/);
  });
  it("what a newer server says is shown by its plain name", () => {
    expect([factText({ col: "run_us.new_thing", value: 5000 }), colName("gpu_load_pm"), figure("gpu_load_pm", 500), colName("fans")]).toEqual(["new thing: handled in 5 ms", "gpu load", "50%", "fans"]);
    expect(placeName("satellite_link")).toBe("satellite link");
    const v = view("cpu"), odd = "gpu_hot" as Finding["kind"], place = "satellite" as Finding["place"];
    v.findings[0] = { ...v.findings[0], kind: odd, place, or: [odd], facts: [{ side: "node", col: "gpu_load_pm", value: 990 }] };
    v.events.push({ ...v.events[0], kind: odd } as EventShown);
    v.chain.push({ place, state: "molten" as "ok", facts: [] });
    v.calls.push({ ...v.calls.find((c) => c.part === "whole")!, group: "new_thing" as "open" });
    expect(sentence(v.findings[0], NOW, "alpha", () => null)).toMatch(/^Node alpha: gpu hot, .*gpu load 99%/);
    expect(eventText(v.events[v.events.length - 1])).toContain("gpu hot");
    expect(callRows(v.calls).some((r) => (r.group as string) === "new_thing")).toBe(true);
    expect(() => [verdictOf(v, false), stateOf(v, place, false), marksOf(v, 700), bandsOf(v, 700), chartsOf(v)]).not.toThrow();
  });
});

describe("the figures of a station", () => {
  const of = (v: View, place: string, late = false) => readingsOf(v, place as "desk", late);
  it("has CPU and memory in use first on both machines, and keeps what the station goes by", () => {
    const v = view("disk");
    expect(of(v, "desk").map((f) => f.col)).toEqual(["cpu_pm", "mem_used_pm", "mem_avail_mib"]);
    expect(of(v, "server").map((f) => f.col)).toEqual(["cpu_pm", "mem_used_pm", "disk_lat_us"]);
    expect(of(v, "server").map((f) => f.hot)).toEqual([false, false, true]);
    for (const f of of(v, "server").slice(0, 2)) expect(f.pct).toBeCloseTo(f.value! / 10);
  });
  it("gives no whole to what has none: a time, a depth", () => {
    const queues = of(view("queue"), "queues");
    expect(queues.map((f) => [f.col, f.pct])).toEqual([["out_oldest_ms", undefined], ["q_oldest_ms", undefined], ["out_bytes", undefined]]);
    expect(queues[2].value).toBe(3_448_000);
  });
  it("fills no scale with old or missing figures, and does not warn by them", () => {
    for (const [v, late] of [[view("stale"), false], [view("cpu"), true]] as const) for (const f of of(v, "server", late)) expect([f.fresh, f.hot, f.pct ?? null]).toEqual([false, false, null]);
    expect(of(view("empty"), "queues")).toEqual([]);
    const none = view("away");
    expect(of(none, "server").map((f) => [f.value, f.pct])).toEqual([[null, null], [null, null]]);
    // The depth of a queue behind a lost link is not known, not nothing.
    expect(of(none, "queues")).toEqual([]);
  });
  it("warns by the figure that is over its limit now, not by one that was", () => {
    expect(of(view("queue"), "queues").map((f) => f.hot)).toEqual([false, true, false]);
    expect(of(view("mixed"), "queues").map((f) => f.hot)).toEqual([false, false, false]);
    expect(of(view("swap"), "server").map((f) => [f.col, f.hot])).toEqual([["cpu_pm", false], ["mem_used_pm", true], ["mem_avail_mib", true]]);
  });
  it("takes the short report while the rest has not come", () => {
    expect(of(view("early"), "server").map((f) => [f.col, f.value, f.fresh])).toEqual([["b_cpu_pm", 970, true], ["mem_used_pm", 390, true], ["b_mem_avail_pm", 610, true]]);
  });
});
