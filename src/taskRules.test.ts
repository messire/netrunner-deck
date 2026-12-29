import { describe, expect, it } from "vitest";
import holdsSample from "../server/fixtures/orch/deck.task.holds.json";
import listSample from "../server/fixtures/orch/deck.task.list.json";
import policySample from "../server/fixtures/orch/deck.policy.get.json";
import showSample from "../server/fixtures/orch/deck.task.show.json";
import { choiceText, holdBlock, isNarrowed, isOpenEffect, placedTasks, recoveryOf, ruleLines, rulesAt, standsText, taskNews, taskNote, type TaskNode } from "./taskRules";
import { wording } from "./lexicon/copy";
import type { PolicyFile, Task, TaskHold, TaskShort } from "./tasks";

const tasks = listSample.result.tasks as TaskShort[], holds = holdsSample.result.holds as unknown as TaskHold[], shown = showSample.result.task as unknown as Task;
const NOW = listSample.result.now_ms, ROOT = tasks[0].id;
const node = (o: Partial<TaskNode> = {}): TaskNode => ({ id: "n1", name: "one", error: null, skew: 0, tasks, holds, ...o });
const plainTask = (id: string, o: Partial<TaskShort> = {}): TaskShort => ({ ...tasks[1], id, parent: null, wait: null, moved_ms: NOW, ...o });
const names = { providers: { codex: "Codex", claude: "Claude Code" }, accounts: { "codex:7a0c1d52-0000-4000-8000-000000000002": "two@example.com" } };

describe("where the tasks stand (#142)", () => {
  it("a tree stays together under what needs the user, with the parts under their task", () => {
    expect(placedTasks([node()]).map((x) => [x.t.title, x.depth, x.group, x.asks])).toEqual([["Login page", 0, "you", 2], ["Build it", 1, "you", 0], ["Review it", 1, "you", 0]]);
    expect(taskNote([node()])).toMatchObject({ count: 1, alarms: [{ kind: "input", count: 2 }] });
  });
  it("a part whose task is kept from us stands for itself; nothing of the missing one is counted or named", () => {
    const hidden = node({ tasks: tasks.slice(1), holds: [] }), all = placedTasks([hidden]);
    expect(all.map((x) => x.depth)).toEqual([0, 0]);
    expect(taskNote([hidden])).toEqual({ count: 2, alarms: [] });
  });
  it("without contact nobody knows, so nothing is asked; what was over stays over", () => {
    const all = placedTasks([node({ error: "no answer", tasks: [...tasks, plainTask("d", { at: "done" })] })]);
    expect(new Set(all.map((x) => x.group))).toEqual(new Set(["lost", "over"]));
    expect(all.every((x) => x.asks === 0)).toBe(true);
  });
  it("a question put off asks nothing now; waiting for a limit is not the user's turn", () => {
    const wait = (on: "user" | "account") => plainTask("t", { at: "waiting", wait: { on, what: "", until_ms: null, looks: 1 } });
    const later = { ...holds[1], subject: { of: "task" as const, task: "t", attempt: "t/a1" } };
    const asks = (t: TaskShort, h: TaskHold[]) => placedTasks([node({ tasks: [t], holds: h })])[0].asks;
    expect([asks(wait("user"), [later]), asks(wait("user"), [{ ...later, state: "open" }]), asks(wait("user"), []), asks(wait("account"), [])]).toEqual([0, 1, 1, 0]);
  });
  it("a circle of parents neither hangs nor doubles a row", () => {
    const loop = [plainTask("a", { parent: "b" }), plainTask("b", { parent: "a" }), plainTask("c")];
    expect(placedTasks([node({ tasks: loop, holds: [] })]).map((x) => x.t.id)).toEqual(["c"]);
  });
  it("says what it waits for and until when, by this computer's clock", () => {
    const t = plainTask("t", { at: "waiting", wait: { on: "account", what: "", until_ms: NOW + 3_600_000 + 60_000, looks: 1 } });
    expect(standsText(t, NOW, 60_000)).toMatch(/^its quota is used up · until .+ \(1 h\)$/);
  });
});

describe("what is told", () => {
  it("each new need once; a node heard for the first time and one without contact tell nothing", () => {
    const first = taskNews(new Map(), [node({ holds: [] })]);
    expect(first.fresh).toEqual([]);
    const second = taskNews(first.told, [node()]);
    expect(second.fresh.map((x) => x.t.id)).toEqual([ROOT]);
    expect(taskNews(second.told, [node()]).fresh).toEqual([]);
    const gone = taskNews(second.told, [node({ error: "x", holds: [] })]);
    expect([gone.fresh, taskNews(gone.told, [node()]).fresh]).toEqual([[], []]);
  });
});

describe("a task that changes hands", () => {
  it("tells why, from whom, to whom, and how far it is", () => {
    expect(recoveryOf(shown)).toMatchObject({ why: "limit", from: { provider: "claude" }, to: { provider: "codex" }, step: "going" });
    expect(recoveryOf({ ...shown, at: "starting" })?.step).toBe("starting");
    expect(recoveryOf({ ...shown, at: "interrupted" })).toMatchObject({ step: "choosing", to: null, from: { provider: "codex" } });
    expect([recoveryOf({ ...shown, at: "done" }), recoveryOf({ ...shown, switches: [] })]).toEqual([null, null]);
  });
  it("names an identity by its title, and one nobody named not by its id", () => {
    expect(choiceText(shown.attempt!, names)).toBe("Codex · demo-large · two@example.com");
    expect(choiceText(shown.switches[0].from, names)).toBe("Claude Code · opus · an identity without a name");
  });
});

it("asks how something ended only when nobody can still see it end", () => {
  const e = (state: "begun" | "unknown" | "done", attempt: string) => ({ state, attempt: `${ROOT}/${attempt}` }), at = shown.attempt!;
  expect([e("begun", "a2"), e("begun", "a1"), e("unknown", "a2"), e("done", "a1")].map((x) => isOpenEffect(x, shown))).toEqual([false, true, true, false]);
  expect(isOpenEffect(e("begun", "a2"), { ...shown, attempt: { ...at, ended_ms: 1 } })).toBe(true);
  expect(isOpenEffect(e("begun", "a2"), { ...shown, at: "cancelled" })).toBe(true);
});
it("a class or a task above narrows it", () => expect([isNarrowed({ class: null, parent: null }), isNarrowed({ class: "private", parent: null }), isNarrowed({ class: null, parent: ROOT })]).toEqual([false, true, true]));
it("a stop without a reason ends with no colon", () => expect(wording.work.stopped("X", "")).toBe("X stopped"));

describe("the rules of a folder", () => {
  const file = policySample.result.file as PolicyFile;
  it("those of the folder and above, and the task's own; none of another folder", () => {
    expect(rulesAt({ ...file, node: { network: "deny" } }, "/work/acme/.worktrees/login", {}).map((l) => l.level)).toEqual(["node", "project", "task"]);
    expect(rulesAt(file, "/work/acme-two")).toEqual([]);
    expect(rulesAt({ ...file, projects: { "C:\\Work\\Acme\\": {} } }, "c:/Work/Acme/src").length).toBe(1);
    expect(rulesAt(null, "/work/acme")).toEqual([]);
  });
  it("an empty list allows none, and what is not said is not listed", () => {
    expect(ruleLines({ models: [] }, names)).toEqual([["MODELS", "none"]]);
    expect(ruleLines(file.projects["/work/acme"], names)).toContainEqual(["MERGE", "no"]);
  });
});

it("an answer is only for what was read", () => {
  const seen = holds[0];
  expect(holdBlock(seen, node())).toBeNull();
  expect(holdBlock(seen, node({ holds: [{ ...seen, seq: 2 }] }))).toBe("changed");
  expect(holdBlock(seen, node({ holds: [] }))).toBe("gone");
  expect(holdBlock(seen, node({ error: "x" }))).toBe("lost");
  expect(holdBlock(seen, node({ holds: [{ ...seen, subject: { of: "task", task: "another", attempt: "" } }] }))).toBe("gone");
});
