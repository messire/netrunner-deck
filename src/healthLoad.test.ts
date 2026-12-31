import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { View } from "./health-rpc";
import { EVERY_MS, SOON_MS, createHealth, type HealthTransport } from "./healthLoad";

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => { vi.useRealTimers(); });

interface Call { server: string; range: number; detail: boolean; ticket: string; ok: (v: View) => void; fail: (e: string) => void }
function bench() {
  const calls: Call[] = [], cancelled: string[] = [], leases: [string, boolean][] = [];
  let refuse: string | null = null;
  const t: HealthTransport = {
    view: (a) => new Promise((ok, no) => calls.push({ ...a, ok, fail: (e) => no(new Error(e)) })),
    cancel: (ticket) => { cancelled.push(ticket); },
    detail: async (server, on) => { leases.push([server, on]); if (refuse) throw new Error(refuse); return { until: on ? Date.now() + 300_000 : null }; },
  };
  const health = createHealth(t, () => {});
  return { calls, cancelled, leases, health, settle: () => vi.advanceTimersByTimeAsync(0), wait: (ms: number) => vi.advanceTimersByTimeAsync(ms), refuse: (e: string) => { refuse = e; } };
}
const view = (now: number, detail_until: number | null = null) => ({ now, detail_until }) as View;

describe("asking for a node's health", () => {
  it("asks nobody before it is told to, then again 5 s after the last question, one at a time", async () => {
    const b = bench();
    await b.wait(20_000);
    expect(b.calls).toHaveLength(0);
    b.health.open({ server: "a", range: 1 });
    await b.wait(20_000);
    expect(b.calls).toHaveLength(1);
    b.calls[0].ok(view(1));
    await b.wait(500);
    expect(b.calls).toHaveLength(2);
    b.calls[1].ok(view(2));
    await b.wait(EVERY_MS - 1);
    expect(b.calls).toHaveLength(2);
    await b.wait(1);
    expect(b.calls).toHaveLength(3);
  });
  it("another node: the old one's figures go at once, its question ends, its late answer is nobody's", async () => {
    const b = bench();
    b.health.open({ server: "a", range: 1 });
    b.calls[0].ok(view(1));
    await b.wait(EVERY_MS);
    b.health.open({ server: "b", range: 1 });
    expect([b.health.shown(), b.cancelled]).toEqual([null, [b.calls[1].ticket]]);
    b.calls[1].ok(view(99));
    await b.settle();
    expect(b.health.shown()).toBeNull();
    b.calls[2].ok(view(7));
    await b.settle();
    expect(b.health.shown()).toMatchObject({ ask: { server: "b" }, view: { now: 7 } });
  });
  it("another range of the same node: the old picture stays, marked, until the new one is there", async () => {
    const b = bench();
    b.health.open({ server: "a", range: 1 });
    b.calls[0].ok(view(1));
    await b.settle();
    b.health.open({ server: "a", range: 2 });
    expect([b.health.shown()?.view.now, b.health.stale()]).toEqual([1, true]);
    b.calls[1].ok(view(2));
    await b.settle();
    expect([b.health.shown()?.view.now, b.health.stale()]).toEqual([2, false]);
  });
  it("an error stands beside the last picture, which keeps its time, and it goes on asking", async () => {
    const b = bench();
    b.health.open({ server: "a", range: 1 });
    b.calls[0].ok(view(1));
    await b.wait(EVERY_MS);
    const at = b.health.shown()!.at;
    b.calls[1].fail("gone");
    await b.settle();
    expect([b.health.error(), b.health.shown()!.at]).toEqual(["gone", at]);
    await b.wait(EVERY_MS);
    b.calls[2].ok(view(3));
    await b.settle();
    expect([b.health.error(), b.health.shown()!.view.now]).toEqual([null, 3]);
  });
  it("a hidden window asks nothing, and asks at once when it is back", async () => {
    const b = bench();
    b.health.open({ server: "a", range: 1 });
    b.health.show(false);
    expect(b.cancelled).toEqual([b.calls[0].ticket]);
    await b.wait(60_000);
    expect(b.calls).toHaveLength(1);
    b.health.show(true);
    expect(b.calls).toHaveLength(2);
  });
  it("leaving ends the question and asks no more", async () => {
    const b = bench();
    b.health.open({ server: "a", range: 1 });
    b.health.stop();
    b.calls[0].ok(view(1));
    await b.wait(60_000);
    expect([b.calls.length, b.cancelled.length, b.health.shown()]).toEqual([1, 1, null]);
  });
});

describe("what Rust reads on for", () => {
  it("is asked for sooner while something is on its way", async () => {
    const b = bench();
    b.health.open({ server: "a", range: 1 });
    b.calls[0].ok({ ...view(1), connected: true, cover: [{ side: "node", loading: true }] } as View);
    await b.wait(SOON_MS);
    expect(b.calls).toHaveLength(2);
    b.calls[1].ok({ ...view(2), connected: true, cover: [{ side: "node", loading: false }] } as View);
    await b.wait(SOON_MS);
    expect(b.calls).toHaveLength(2);
  });
  it("ends with the screen, the node, the range and a hidden window, also when the answer has come", async () => {
    const b = bench(), last = () => b.calls[b.calls.length - 1];
    const done = async () => { last().ok(view(1)); await b.settle(); };
    const ended: string[] = [];
    b.health.open({ server: "a", range: 1 });
    for (const leave of [() => b.health.open({ server: "a", range: 2 }), () => b.health.open({ server: "b", range: 2 }), () => b.health.show(false), () => { b.health.show(true); }, () => b.health.stop()]) {
      await done();
      ended.push(last().ticket);
      leave();
    }
    // (Showing it again ends nothing.)
    ended.splice(3, 1);
    expect(b.cancelled).toEqual(ended);
    // One question after the other ends nothing either.
    b.health.open({ server: "a", range: 1 });
    await done();
    await b.wait(EVERY_MS);
    expect(b.cancelled).toHaveLength(ended.length);
  });
});

describe("detail", () => {
  it("is a lease of one node: it is told in every question, and ends by itself", async () => {
    const b = bench();
    b.health.open({ server: "a", range: 1 });
    b.calls[0].ok(view(1));
    await b.settle();
    await b.health.setDetail(true);
    expect([b.leases, b.calls[1].detail, b.health.detailUntil() !== null]).toEqual([[["a", true]], true, true]);
    // The node has not said yet that it began.
    b.calls[1].ok(view(2));
    await b.settle();
    expect(b.health.detailUntil()).not.toBeNull();
    b.health.open({ server: "b", range: 1 });
    expect([b.health.detailUntil(), b.calls[2].detail]).toEqual([null, false]);
    b.health.open({ server: "a", range: 1 });
    expect(b.calls[3].detail).toBe(true);
    await b.wait(300_000);
    expect(b.health.detailUntil()).toBeNull();
  });
  it("one that somebody else began is shown too; one that is refused says why", async () => {
    const b = bench();
    b.health.open({ server: "a", range: 1 });
    b.calls[0].ok(view(1, Date.now() + 1000));
    await b.settle();
    expect(b.health.detailUntil()).not.toBeNull();
    b.refuse("too busy");
    await expect(b.health.setDetail(true)).rejects.toThrow("too busy");
  });
});
