import { describe, expect, it, vi } from "vitest";
import { createNewsTeller, type Item } from "./newsTeller";
import type { News } from "./node";

const item = (id: string, o: Partial<News> = {}): News => ({ pane_id: `p-${id}`, session: `s-${id}`, what: "ask", id, main: false, started_by: null, ...o });

/** The teller with a clock of its own; `go` lets time pass. */
function teller(o: { verdict?: (x: Item) => "show" | "drop" | "wait"; show?: () => Promise<unknown> } = {}) {
  let time = 100_000;
  let timers: { at: number; work: () => void }[] = [];
  const shown: string[][] = [], again: boolean[] = [], told: [string, string[]][] = [], counts: (number | undefined)[] = [];
  const io = { verdict: o.verdict ?? (() => "show" as const), show: o.show ?? (async () => null) };
  const t = createNewsTeller({
    verdict: (x) => io.verdict(x),
    show: (items, a) => { shown.push(items.map((x) => x.news.id)); again.push(a); counts.push(...items.map((x) => x.news.count)); return io.show(); },
    told: (server, items) => { told.push([server, items.map((x) => x.id)]); },
    now: () => time, later: (work, ms) => { timers.push({ at: time + ms, work }); },
  });
  const go = async (ms: number) => {
    const end = time + ms;
    for (;;) {
      const next = timers.filter((x) => x.at <= end).sort((a, b) => a.at - b.at)[0];
      if (!next) break;
      timers = timers.filter((x) => x !== next);
      time = next.at;
      next.work();
      for (let i = 0; i < 5; i++) await Promise.resolve();
    }
    time = end;
  };
  const says = (news: News[], live = true) => t.look([{ server: "a", live, news }]);
  return { io, shown, again, told, counts, go, says, look: t.look };
}
/** Linked long ago, with nothing new. */
const settled = async (o?: Parameters<typeof teller>[0]) => { const t = teller(o); t.says([]); await t.go(10_000); return t; };

describe("what the nodes say is new", () => {
  it("is shown once and then confirmed", async () => {
    const t = await settled();
    t.says([item("1")]);
    expect(t.told).toEqual([]);
    await t.go(200);
    expect([t.shown, t.told]).toEqual([[["1"]], [["a", ["1"]]]]);
    t.says([item("1")]); t.says([]);
    await t.go(60_000);
    expect(t.shown).toHaveLength(1);
  });

  it("the link breaks before it is shown: not confirmed, and shown once the node says it again", async () => {
    const t = await settled();
    t.says([item("1")]);
    await t.go(100);
    t.says([], false);
    await t.go(10_000);
    expect([t.shown, t.told]).toEqual([[], []]);
    t.says([item("1")]);
    await t.go(3000);
    expect([t.shown, t.told]).toEqual([[["1"]], [["a", ["1"]]]]);
  });

  it("the confirmation may be lost with the link: given again over the new one, shown once", async () => {
    const t = await settled();
    t.says([item("1")]);
    await t.go(200);
    t.says([], false); t.says([item("1")]);
    await t.go(10_000);
    expect(t.shown).toEqual([["1"]]);
    expect(t.told).toEqual([["a", ["1"]], ["a", ["1"]]]);
  });

  it("shown while the link is down, it is confirmed when that is back", async () => {
    const t = await settled();
    t.says([item("1")]); t.says([item("1")], false);
    await t.go(1000);
    expect([t.shown, t.told]).toEqual([[["1"]], []]);
    t.says([item("1")]);
    expect(t.told).toEqual([["a", ["1"]]]);
  });

  it("what comes in a steady stream is not put off", async () => {
    const t = await settled();
    const all: News[] = [];
    for (let i = 0; i < 5; i++) { all.push(item(String(i))); t.says([...all]); await t.go(100); }
    expect(t.shown[0]).toEqual(["0", "1"]);
    await t.go(1000);
    expect(t.shown.flat()).toEqual(["0", "1", "2", "3", "4"]);
  });

  it("right after a link the others are waited for, but not for long", async () => {
    const t = teller();
    t.look([{ server: "a", live: true, news: [item("1")] }]);
    await t.go(1500);
    expect(t.shown).toEqual([]);
    t.look([{ server: "a", live: true, news: [item("1")] }, { server: "b", live: true, news: [item("2")] }]);
    await t.go(500);
    expect(t.shown).toEqual([["1", "2"]]);
  });

  it("a notification that failed is tried again and not confirmed before", async () => {
    let works = false;
    const t = await settled({ show: () => (works ? Promise.resolve() : Promise.reject(new Error("no"))) });
    t.says([item("1")]);
    await t.go(1000);
    expect([t.shown.length, t.told]).toEqual([1, []]);
    works = true;
    await t.go(3000);
    expect([t.shown.length, t.again, t.told]).toEqual([2, [false, true], [["a", ["1"]]]]);
  });

  it("notifications that never work are given up, with one line about it", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const t = await settled({ show: () => Promise.reject(new Error("switched off")) });
    t.says([item("1"), item("2")]);
    await t.go(300_000);
    expect([t.shown.length, t.told, warn.mock.calls.length]).toEqual([3, [["a", ["1", "2"]]], 1]);
    t.says([item("1"), item("2")]);
    await t.go(300_000);
    expect(t.shown).toHaveLength(3);
    warn.mockRestore();
  });

  it("a chat that is not in the tree yet is waited for", async () => {
    let there = false;
    const t = await settled({ verdict: () => (there ? "show" : "wait") });
    t.says([item("1")]);
    await t.go(5000);
    expect([t.shown, t.told]).toEqual([[], []]);
    there = true;
    t.says([item("1")]); // the tree is another
    await t.go(200);
    expect([t.shown, t.told]).toEqual([[["1"]], [["a", ["1"]]]]);
  });

  it("one that never comes is of a closed chat", async () => {
    const t = await settled({ verdict: () => "wait" });
    t.says([item("1")]);
    await t.go(31_000);
    expect([t.shown, t.told]).toEqual([[], [["a", ["1"]]]]);
  });

  it("what is nobody's business is confirmed without a word", async () => {
    const t = await settled({ verdict: () => "drop" });
    t.says([item("1")]);
    await t.go(200);
    expect([t.shown, t.told]).toEqual([[], [["a", ["1"]]]]);
  });

  it("takes the count that is there when it is told; one that comes later tells nothing", async () => {
    const t = await settled();
    const reply = item("1", { what: "reply" });
    t.says([reply]); t.says([{ ...reply, count: 3 }]);
    await t.go(200);
    t.says([{ ...reply, count: 4 }]);
    await t.go(10_000);
    expect([t.shown, t.counts]).toEqual([[["1"]], [3]]);
  });

  it("answered while its notification is on its way: over", async () => {
    let fail: (e: unknown) => void = () => {};
    const t = await settled({ show: vi.fn(() => new Promise((_, no) => { fail = no; })) });
    t.says([item("1")]);
    await t.go(200);
    t.says([]);
    fail("no");
    await t.go(100_000);
    expect(t.shown).toHaveLength(1);
  });
});
