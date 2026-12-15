import { describe, expect, it } from "vitest";
import { logLines, pluginHooks, toggledOff, unknownMethod, type IceRule, type PluginLog } from "./ice";

const rule = (id: string, on: boolean): IceRule => ({ id, on, action: "ask", tools: "Bash", patterns: [], reason: "", builtin: true });

describe("ICE", () => {
  it("switching a rule gives the new off list", () => {
    const rules = [rule("a", true), rule("b", false), rule("c", true)];
    expect(toggledOff(rules, "a")).toEqual(["a", "b"]);
    expect(toggledOff(rules, "b")).toEqual([]);
  });
  it("an old server is told apart from a failure", () => {
    expect(unknownMethod("unknown variant `deck.guard.get`")).toBe(true);
    expect(unknownMethod("unknown machine method deck.guard.get")).toBe(true);
    expect(unknownMethod("connection refused")).toBe(false);
  });
});

describe("CYBERWARE", () => {
  it("hooks in one line", () => {
    expect(pluginHooks({ plugin_id: "x", name: "x", version: "1", plugin_root: "/p", enabled: true,
      events: [{ on: "pane.agent_status_changed" }, { on: "pane.agent_status_changed" }], actions: [{ id: "a", title: "A" }] }))
      .toBe("pane.agent_status_changed · 1 action");
  });
  it("log lines, newest first, last line of output", () => {
    const l = (t: number, x: Partial<PluginLog>): PluginLog => ({ log_id: String(t), plugin_id: "x", status: "succeeded", started_unix_ms: t, ...x });
    expect(logLines([l(1, { stdout: "a\nb" }), l(2, { event: "pane.exited", status: "failed", exit_code: 1, stderr: "boom" })]))
      .toEqual(["pane.exited: failed (1) · boom", "startup: succeeded · b"]);
  });
});
