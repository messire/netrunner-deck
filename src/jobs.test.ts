import { beforeEach, expect, it, vi } from "vitest";
import type { MachineJob } from "./api";

type Answer = MachineJob | Error;
/** What the two machines answer; a test changes what it is about. */
let packed: MachineJob, arrived: MachineJob, removed: Answer, refused: Error | null;
const answer = (a: Answer) => { if (a instanceof Error) throw a; return a; };
const machine = vi.fn(async (server: string, method: string, params: { job?: string }): Promise<unknown> => {
  switch (method) {
    case "deck.transfer.export.start": if (refused) throw refused; return { job: "export" };
    case "deck.transfer.import.start": return { job: "import" };
    case "deck.transfer.remove.start": return { job: "remove" };
    case "deck.transfer.status": return answer(params.job === "export" ? packed : params.job === "import" ? arrived : removed);
    default: return { server };
  }
});
const transferRelay = async () => ({ relay: "r" });
const transferRelayStatus = async () => ({ sent: 1, size: 1, done: true });
vi.mock("./api", () => ({ api: { machine, transferRelay, transferRelayStatus } }));
const { runTransfer } = await import("./jobs");
const { harnessRemoval } = await import("./transfer");

const to = { from: "a", to: "b", fromName: "a", toName: "b", onStep: () => {} };
const asked = (method: string) => machine.mock.calls.filter((c) => c[1] === `deck.transfer.${method}`).map((c) => c[2]);

beforeEach(() => {
  machine.mockClear();
  packed = { state: "done", size: 1 };
  arrived = { state: "done" };
  removed = { state: "done" };
  refused = null;
});

it("the source is told where a transfer goes, before anything leaves (#133)", async () => {
  refused = new Error("stop here");
  await runTransfer({ kind: "repo", ...to, exportParams: { kind: "repo", repo: "/w" }, move: false }).catch(() => {});
  expect(machine.mock.calls[0]).toEqual(["a", "deck.transfer.export.start", { kind: "repo", repo: "/w", to: "b" }]);
});

const moveHarness = (items: string[]) =>
  runTransfer({ kind: "harness", ...to, exportParams: { kind: "harness", items }, move: true, removeParams: harnessRemoval });

it("a move of the harness removes only what was copied whole (#171)", async () => {
  packed = { ...packed, incomplete: ["skills/c"] };
  arrived = { state: "done", copied: ["skills/a", "skills/c"], skipped: ["skills/b"], renamed: [] };
  await moveHarness(["skills/a", "skills/b", "skills/c", "skills/gone"]);
  expect(asked("remove.start")).toEqual([{ kind: "harness", items: ["skills/a"] }]);
});

it("a move where everything was skipped asks for no removal (#171)", async () => {
  arrived = { state: "done", copied: [], skipped: ["skills/b"], renamed: [] };
  await moveHarness(["skills/b"]);
  expect(asked("remove.start")).toEqual([]);
});
