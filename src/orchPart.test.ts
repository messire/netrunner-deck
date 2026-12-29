import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

vi.mock("./api", () => ({ api: {} }));
const { createPart } = await import("./orchPart");
beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

it("a node slower than the clock is waited for, and its answer is shown (#142)", async () => {
  let asked = 0;
  const x = createRoot((dispose) => ({ dispose, part: createPart(() => "a", () => { asked++; return new Promise<number>((ok) => setTimeout(() => ok(asked), 9000)); }, 4000) }));
  await vi.advanceTimersByTimeAsync(8500);
  expect([asked, x.part.part().is]).toEqual([1, "asking"]);
  await vi.advanceTimersByTimeAsync(500);
  expect(x.part.data()).toBe(1);
  await vi.advanceTimersByTimeAsync(4000);
  expect(asked).toBe(2);
  x.dispose();
});
it("another question makes the older answer count for nothing", async () => {
  const x = createRoot((dispose) => { const [key, setKey] = createSignal("a"); return { dispose, setKey, part: createPart(key, () => { const k = key(); return new Promise<string>((ok) => setTimeout(() => ok(k), k === "a" ? 5000 : 1000)); }) }; });
  await vi.advanceTimersByTimeAsync(10);
  x.setKey("b");
  await vi.advanceTimersByTimeAsync(6000);
  expect(x.part.data()).toBe("b");
  x.dispose();
});
