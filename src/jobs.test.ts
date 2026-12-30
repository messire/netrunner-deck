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
const { everything, harnessRemoval, planOf, removeParams } = await import("./transfer");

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

const plan = planOf({ label: "atlas", root: "/w/atlas", branches: [{ workspaceId: "w1", path: "/w/atlas", branch: "main", root: true, sessions: [] }] }, everything());
const close = vi.fn(async () => {});
const moveRepo = () => runTransfer({
  kind: "repo", ...to, exportParams: { kind: "repo", repo: "/w/atlas" }, move: true, beforeRemove: close,
  removeParams: (a, p) => removeParams(plan, a, p),
});

it("a move says so when it packs and gives back what the source packed (#172)", async () => {
  packed = { ...packed, fingerprint: { repo: "r" } };
  const r = await moveRepo();
  expect(asked("export.start")).toEqual([{ kind: "repo", repo: "/w/atlas", to: "b", move: true }]);
  expect(asked("remove.start")).toMatchObject([{ whole: true, expect: { repo: "r" } }]);
  expect(r.left).toBeUndefined();
});

it("what arrived is still told when the source refuses, breaks off or cannot close (#172)", async () => {
  packed = { ...packed, fingerprint: {} };
  arrived = { state: "done", path: "/home/me/atlas" };
  removed = { state: "failed", message: "nothing was removed" };
  expect(await moveRepo()).toMatchObject({ arrived, left: "nothing was removed" });
  removed = new Error("link down");
  expect(await moveRepo()).toMatchObject({ arrived, left: "link down" });
  machine.mockClear();
  close.mockRejectedValueOnce(new Error("busy"));
  expect(await moveRepo()).toMatchObject({ arrived, left: "busy" });
  expect(asked("remove.start")).toEqual([]);
  expect(asked("cancel")).toEqual([]);
});

it("a source that does not say what it packed keeps everything, also what runs there (#172)", async () => {
  close.mockClear();
  const r = await moveRepo();
  expect(r.left).toMatch(/older than this Deck/);
  expect(asked("remove.start")).toEqual([]);
  expect(close).not.toHaveBeenCalled();
});
