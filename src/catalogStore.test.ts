import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createCatalog } from "./catalogStore";
import type { Ask } from "./taskStore";

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());
const start = (answer: (node: string, method: string) => unknown) => createRoot((dispose) => {
  const [nodes, setNodes] = createSignal([{ id: "a", name: "a" }, { id: "b", name: "b" }]), asked: string[] = [];
  const ask = (async (n: string, m: string) => { asked.push(`${n} ${m}`); return answer(n, m); }) as Ask;
  return { dispose, setNodes, asked, cat: createCatalog({ nodes, ask }) };
});
const no = (code: string) => { throw new Error(`the server refused it: ${code}: words`); };
const data = (m: string) => (m === "role.list" ? { roles: [] } : m === "learn.list" ? { items: [] } : {});

it("each part of each node for itself: absent where unknown, there when only the words were missing (#142)", async () => {
  const x = start((n, m) => (m === "harness.find" ? no("invalid_params") : n === "b" || m === "learn.list" ? no("unknown_method") : data(m)));
  await vi.advanceTimersByTimeAsync(0);
  expect([x.cat.having("roles"), x.cat.having("learned"), x.cat.having("index")].map((l) => l.map((n) => n.id))).toEqual([["a"], [], ["a", "b"]]);
  x.dispose();
});
it("a node that never answered is known as such, not as one with nothing", async () => {
  const x = start((n, m) => (n === "b" ? no("timeout") : data(m)));
  await vi.advanceTimersByTimeAsync(0);
  expect(x.cat.nodes().find((n) => n.id === "b")!.roles).toMatchObject({ is: "lost" });
  expect(x.cat.having("roles").map((n) => n.id)).toEqual(["a"]);
  x.setNodes([{ id: "b", name: "b" }]);
  await vi.advanceTimersByTimeAsync(0);
  expect([x.cat.having("roles"), x.cat.offers("roles")]).toEqual([[], true]);
  x.dispose();
});
it("a slow node is not asked over again while it still answers, and its answer counts", async () => {
  const x = start((n, m) => (n === "a" && m === "role.list" ? new Promise((ok) => setTimeout(() => ok({ roles: [] }), 50_000)) : data(m)));
  await vi.advanceTimersByTimeAsync(49_000);
  expect(x.asked.filter((q) => q === "a role.list")).toHaveLength(1);
  await vi.advanceTimersByTimeAsync(1000);
  expect(x.cat.having("roles").map((n) => n.id)).toContain("a");
  x.dispose();
});
