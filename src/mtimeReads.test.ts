import { describe, expect, it } from "vitest";
import { createMtimeReads } from "./mtimeReads";
import type { AgentRecord } from "./node";

const record = (i: number | string, o: Partial<AgentRecord> = {}) => ({ pane_id: `p${i}`, session: `s${i}`, status: "idle", ...o }) as AgentRecord;

function reads(n: number) {
  let time = 1_000_000, fails = false;
  let timers: { at: number; work: () => void }[] = [];
  const asked: string[][] = [], known = new Map<string, number>();
  const records = new Map(Array.from({ length: n }, (_, i) => [`a|p${i}`, record(i)]));
  const m = createMtimeReads({
    read: async (_server, sids) => { asked.push(sids); if (fails) throw new Error("no"); return Object.fromEntries(sids.map((s) => [s, time])); },
    apply: (times, newer) => { for (const [pane, ms] of times) if (!newer || ms > (known.get(pane) ?? 0)) known.set(pane, ms); },
    now: () => time, later: (work, ms) => { timers.push({ at: time + ms, work }); },
  });
  const settle = async () => { for (let i = 0; i < 5; i++) await Promise.resolve(); };
  const go = async (ms: number) => {
    const end = time + ms;
    for (;;) {
      const next = timers.filter((x) => x.at <= end).sort((a, b) => a.at - b.at)[0];
      if (!next) break;
      timers = timers.filter((x) => x !== next);
      time = next.at; next.work(); await settle();
    }
    time = end; await settle();
  };
  const put = (r: AgentRecord) => { records.set(`a|${r.pane_id}`, r); m.changed([`a|${r.pane_id}`], (p) => records.get(p)); };
  m.changed(records.keys(), (p) => records.get(p));
  return { m, asked, known, go, put, now: () => time, fail: (on: boolean) => { fails = on; } };
}

describe("when the chats of a node were written to", () => {
  it("all once it is live, in parts, and nothing while nothing changes", async () => {
    const t = reads(1200);
    await t.go(60_000);
    expect(t.asked).toEqual([]);
    t.m.live(["a"]);
    await t.go(120_000);
    expect(t.asked.map((x) => x.length)).toEqual([500, 500, 200]);
    expect(t.known.size).toBe(1200);
  });

  it("then only those something happened in, together, every 10 s at most", async () => {
    const t = reads(3);
    t.m.live(["a"]);
    await t.go(60_000);
    t.asked.length = 0;
    // Written to, by the user or from outside: a turn begins.
    t.put(record(1, { status: "working" }));
    await t.go(500);
    t.put(record(2, { status: "working" }));
    await t.go(2000);
    expect(t.asked).toEqual([["s1", "s2"]]);
    t.put(record(2, { status: "blocked" }));
    await t.go(5000);
    expect(t.asked).toHaveLength(1);
    await t.go(10_000);
    expect(t.asked[1]).toEqual(["s2"]);
  });

  it("an answer says itself when it was; another field of the record asks nothing", async () => {
    const t = reads(3);
    t.m.live(["a"]);
    await t.go(60_000);
    t.asked.length = 0;
    const at = t.now() + 5;
    t.put(record(1, { last_reply: { id: "r", at } }));
    t.put(record(2, { model: "x" }));
    await t.go(60_000);
    expect([t.asked, t.known.get("a|p1")]).toEqual([[], at]);
    // It ended without an answer (interrupted): asked for.
    t.put(record(1, { status: "working", last_reply: { id: "r", at } }));
    t.put(record(1, { last_reply: { id: "r", at } }));
    await t.go(60_000);
    expect(t.asked).toEqual([["s1"]]);
  });

  it("a read that failed is made up for, and so is the time without a link", async () => {
    const t = reads(2);
    t.fail(true);
    t.m.live(["a"]);
    await t.go(1000);
    t.fail(false);
    await t.go(20_000);
    expect([t.asked.length, t.known.size]).toEqual([2, 2]);
    t.m.live([]);
    t.put(record(1, { status: "working" }));
    await t.go(60_000);
    expect(t.asked).toHaveLength(2);
    t.m.live(["a"]);
    await t.go(1000);
    expect([...t.asked[2]].sort()).toEqual(["s0", "s1"]);
  });
});
