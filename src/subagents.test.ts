import { describe, expect, it } from "vitest";
import { applyMsg, emptyAgent } from "./agent";
import { ChatBuilder, parseLine, taskNotes } from "./transcript";
import { subAgents } from "./subagents";

const line = (o: unknown) => JSON.stringify(o);
const agentCall = (id: string, input: Record<string, unknown>, ts = 1) =>
  line({ type: "assistant", uuid: `a-${id}`, timestamp: ts, message: { id: `m-${id}`, content: [{ type: "tool_use", id, name: "Agent", input }] } });
const result = (id: string, text: string, ts = 2) =>
  line({ type: "user", uuid: `r-${id}`, timestamp: ts, message: { content: [{ type: "tool_result", tool_use_id: id, content: text }] } });
const NOTE = (task: string, tool: string, status = "completed") =>
  `<task-notification>\n<task-id>${task}</task-id>\n<tool-use-id>${tool}</tool-use-id>\n<status>${status}</status>\n<summary>Agent "x" ${status}</summary>\n<result>found 3</result>\n</task-notification>`;

function chat(lines: string[]) {
  const b = new ChatBuilder();
  b.push(lines.flatMap(parseLine));
  return b.state();
}

describe("task notifications in the transcript", () => {
  it("are read from a user message and not shown as one", () => {
    const s = chat([line({ type: "user", uuid: "n", timestamp: 5, message: { content: NOTE("a1", "t1") } })]);
    expect(s.items).toEqual([]);
    expect(s.taskNotes).toEqual([{ taskId: "a1", toolUseId: "t1", status: "completed", summary: 'Agent "x" completed', ts: 5 }]);
  });
  it("tolerate a missing tool-use id", () => {
    expect(taskNotes("<task-notification><task-id>b</task-id><status>failed</status></task-notification>", 1)[0]).toMatchObject({ taskId: "b", status: "failed" });
  });
});

describe("subAgents", () => {
  it("a foreground agent runs until its result", () => {
    const run = chat([agentCall("t1", { description: "Search code", prompt: "find X", subagent_type: "Explore" })]);
    expect(subAgents(run.items, run.taskNotes)).toMatchObject([{ key: "t1", type: "Explore", label: "Search code", state: "running", background: false }]);
    const done = chat([agentCall("t1", { description: "Search code", prompt: "find X" }), result("t1", "It is in a.ts")]);
    expect(subAgents(done.items, done.taskNotes)[0]).toMatchObject({ state: "done", summary: "It is in a.ts" });
  });

  it("a background agent runs past its launch result until its notification", () => {
    const launched = [agentCall("t1", { description: "Investigate 1", prompt: "p", run_in_background: true }), result("t1", "Async agent launched successfully.\nagentId: a1 (internal)")];
    const s1 = chat(launched);
    expect(subAgents(s1.items, s1.taskNotes)[0]).toMatchObject({ state: "running", background: true });
    const s2 = chat([...launched, line({ type: "user", uuid: "n", timestamp: 9, message: { content: NOTE("a1", "", "failed") } })]);
    expect(subAgents(s2.items, s2.taskNotes)[0]).toMatchObject({ state: "failed", ended: 9 });
  });

  it("live task events add progress, nested agents and ends", () => {
    let a = emptyAgent("e");
    a = applyMsg(a, { type: "system", subtype: "task_started", task_id: "a1", tool_use_id: "t1", description: "Investigate 1", subagent_type: "general-purpose", is_backgrounded: true }, 100);
    a = applyMsg(a, { type: "system", subtype: "task_progress", task_id: "a1", tool_use_id: "t1", last_tool_name: "Grep", usage: { total_tokens: 12000, tool_uses: 4, duration_ms: 3000 } }, 200);
    a = applyMsg(a, { type: "system", subtype: "task_started", task_id: "a2", description: "Nested", subagent_type: "Explore", spawn_depth: 1 }, 300);
    const s = chat([agentCall("t1", { description: "Investigate 1", prompt: "p", run_in_background: true }), result("t1", "Async agent launched successfully.\nagentId: a1")]);
    const list = subAgents(s.items, s.taskNotes, a.tasks);
    expect(list).toHaveLength(2);
    expect(list[0]).toMatchObject({ key: "t1", state: "running", lastTool: "Grep", tokens: 12000, toolUses: 4 });
    expect(list[1]).toMatchObject({ key: "a2", type: "Explore", depth: 1, state: "running" });
    a = applyMsg(a, { type: "system", subtype: "task_notification", task_id: "a1", tool_use_id: "t1", status: "completed", summary: "done", output_file: "" }, 400);
    expect(subAgents(s.items, s.taskNotes, a.tasks).find((x) => x.key === "t1")).toMatchObject({ state: "done", summary: "done" });
  });

  it("running tasks stop when their claude exits", () => {
    let a = applyMsg(emptyAgent("e"), { type: "system", subtype: "task_started", task_id: "a1", description: "x" }, 1);
    a = applyMsg(a, { type: "deck_host", state: "exited", detail: "1" }, 2);
    expect(a.tasks.a1).toMatchObject({ status: "stopped", ended: 2 });
  });
});
