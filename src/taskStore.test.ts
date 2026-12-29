import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import holdsSample from "../server/fixtures/orch/deck.task.holds.json";
import listSample from "../server/fixtures/orch/deck.task.list.json";
import type { ServerView } from "./servers";
import { createTasks, type Ask } from "./taskStore";
import type { TaskHold } from "./tasks";

const server = (id: string, state = "online", kind = "deck-server") => ({ id, name: id, kind, status: { state } }) as unknown as ServerView;
const settle = () => vi.advanceTimersByTimeAsync(0);
beforeEach(() => { vi.useFakeTimers(); vi.setSystemTime(listSample.result.now_ms); });
afterEach(() => vi.useRealTimers());

describe("the tasks of every node (#142)", () => {
  const start = (answer: (node: string, method: string, params?: Record<string, unknown>) => unknown, first = [server("a"), server("b"), server("h", "online", "herdr")]) => createRoot((dispose) => {
    const [servers, setServers] = createSignal(first), asked: string[] = [];
    const ask = (async (n: string, m: string, x?: Record<string, unknown>) => { asked.push(`${n} ${m}`); return structuredClone(answer(n, m, x)); }) as Ask;
    return { dispose, setServers, asked, store: createTasks({ servers, ask }) };
  });
  const sample = (_: string, m: string) => (m === "task.list" ? listSample.result : holdsSample.result);
  const unknown = () => { throw new Error("the server refused deck.task.list: unknown_method: unknown method"); };

  it("a node without tasks is absent, not empty, and is asked again only now and then", async () => {
    const x = start((n, m) => (n === "b" ? unknown() : sample(n, m)));
    await settle();
    expect(x.store.nodes().map((n) => [n.id, n.tasks.length])).toEqual([["a", 3]]);
    await vi.advanceTimersByTimeAsync(40_000);
    expect(x.asked.filter((q) => q === "b task.list")).toHaveLength(1);
    expect(x.asked.some((q) => q.startsWith("h "))).toBe(false);
    await vi.advanceTimersByTimeAsync(30_000);
    expect(x.asked.filter((q) => q === "b task.list")).toHaveLength(2);
    x.dispose();
  });
  it("a node that never answered is named as not known, until it says something", async () => {
    let mute = true;
    const x = start((n, m) => { if (n === "b" && mute) throw new Error("no answer within 20s"); return n === "b" ? unknown() : sample(n, m); });
    await settle();
    expect([x.store.nodes().map((n) => n.id), x.store.unheard().map((n) => n.id)]).toEqual([["a"], ["b"]]);
    mute = false; await vi.advanceTimersByTimeAsync(4000);
    expect(x.store.unheard()).toEqual([]);
    mute = true; await vi.advanceTimersByTimeAsync(64_000);
    expect(x.store.unheard()).toEqual([]);
    x.dispose();
  });
  it("a node that has them switched off later loses its part", async () => {
    let off = false;
    const x = start((n, m) => (off || n === "b" ? unknown() : sample(n, m)));
    await settle(); off = true; await vi.advanceTimersByTimeAsync(4000);
    expect(x.store.nodes()).toEqual([]);
    x.dispose();
  });
  it("without contact it keeps what it said last, and says so", async () => {
    const x = start(sample, [server("a")]);
    await settle();
    x.setServers([server("a", "offline")]);
    await settle();
    expect(x.store.nodes()).toMatchObject([{ id: "a", error: "offline", tasks: { length: 3 } }]);
    x.setServers([server("a")]);
    await settle();
    expect(x.store.nodes()[0].error).toBeNull();
    x.setServers([]);
    expect(x.store.nodes()).toEqual([]);
    x.dispose();
  });
  it("an answer names the task, the question and the state it was read in", async () => {
    const sent: unknown[] = [];
    const x = start((n, m, q) => { if (m === "task.hold.answer") sent.push(q); return sample(n, m); }, [server("a")]);
    await settle();
    const hold = holdsSample.result.holds[0] as unknown as TaskHold;
    await x.store.answer("a", hold, { answer: "allow_once" });
    expect(sent).toEqual([{ id: listSample.result.tasks[0].id, hold: "H-1", seq: 1, answer: "allow_once" }]);
    x.dispose();
  });
});
