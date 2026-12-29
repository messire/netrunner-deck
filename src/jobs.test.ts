import { expect, it, vi } from "vitest";

const machine = vi.fn(async (_server: string, method: string, _params: unknown) => { if (method.endsWith("export.start")) throw new Error("stop here"); return {}; });
vi.mock("./api", () => ({ api: { machine } }));
const { runTransfer } = await import("./jobs");

it("the source is told where a transfer goes, before anything leaves (#133)", async () => {
  await runTransfer({ kind: "repo", from: "a", to: "b", fromName: "a", toName: "b", exportParams: { kind: "repo", repo: "/w" }, move: false, onStep: () => {} }).catch(() => {});
  expect(machine.mock.calls[0]).toEqual(["a", "deck.transfer.export.start", { kind: "repo", repo: "/w", to: "b" }]);
});
