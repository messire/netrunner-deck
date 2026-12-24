import { describe, expect, it } from "vitest";
import { logLines, pluginHooks, pluginState, toggledOff, unknownMethod, type IceRule, type PluginLog } from "./ice";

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
  it("a plugin shows how its startup command does, only while it is on", () => {
    const [one, two] = [{ command: ["one"] }, { command: ["two"] }];
    const p = { plugin_id: "x", name: "x", version: "1", plugin_root: "/p", enabled: true, startup: [one, two] };
    const l = (t: number, status: string, x: Partial<PluginLog> = {}): PluginLog => ({ log_id: String(t), plugin_id: "x", event: "startup", command: ["one"], status, started_unix_ms: t, ...x });
    expect(pluginState(p, [l(1, "failed"), l(2, "running"), l(3, "failed", { plugin_id: "y" }), l(4, "failed", { event: "pane.exited" })])).toBe("running");
    expect(pluginState(p, [l(2, "failed"), l(1, "running")])).toBe("failed");
    expect(pluginState(p, [l(1, "succeeded")])).toBeNull();
    expect(pluginState(p, [l(1, "failed", one), l(2, "running", two)])).toBe("failed");
    expect(pluginState(p, [l(1, "running", one), l(2, "succeeded", two)])).toBe("running");
    expect(pluginState({ ...p, startup: [two] }, [l(1, "failed", one), l(2, "running", two)])).toBe("running");
    expect(pluginState(p, [])).toBeNull();
    expect(pluginState({ ...p, enabled: false }, [l(1, "failed")])).toBeNull();
  });
});
