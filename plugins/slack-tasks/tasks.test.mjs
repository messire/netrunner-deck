import { describe, expect, it } from "vitest";
import { parts, valueIn } from "../slack-common/slack.mjs";
import { BLOCKED_MS, QUIET_MS, chain, due, message, pickMain, plain, taskOf } from "./tasks.mjs";

const mention = { type: "app_mention", user: "U1", channel: "C1", ts: "1.2", text: "<@B> look at <https://x.io/a|x.io/a> &amp; tell" };

describe("tasks", () => {
  it("takes only what a listed person wrote to the bot", () => {
    expect(taskOf(mention, ["U1"], "B")).toMatchObject({ id: "C1-1.2", thread: "1.2", inThread: false, text: "look at https://x.io/a & tell" });
    expect(taskOf(mention, ["U2"], "B")).toBeNull();
    expect(taskOf({ ...mention, bot_id: "X" }, ["U1"], "B")).toBeNull();
    expect(taskOf({ ...mention, type: "message", channel_type: "channel" }, ["U1"], "B")).toBeNull();
    expect(taskOf({ ...mention, type: "message", channel_type: "im", subtype: "message_changed" }, ["U1"], "B")).toBeNull();
    expect(taskOf({ ...mention, type: "message", channel_type: "im", thread_ts: "0.9" }, ["U1"], "B")).toMatchObject({ thread: "0.9", inThread: true });
    expect(taskOf({ ...mention, text: "<@B>" }, ["U1"], "B")).toBeNull();
  });

  it("reads Slack's marks", () => {
    expect(plain("<https://a.b/c|the page> in <#C9|dev> &lt;x&gt;")).toBe("the page (https://a.b/c) in #dev (C9) <x>");
  });

  it("puts the words of the user first and the way back after them", () => {
    const text = message(taskOf(mention, ["U1"], "B"), "node reply.mjs t.json");
    expect(text.startsWith("look at https://x.io/a & tell\n")).toBe(true);
    expect(text).toContain("\nnode reply.mjs t.json\n");
  });

  it("goes to the configured MAIN or the last active one", () => {
    const agents = [
      { pane_id: "a", main: true, connected: true, last_activity_ms: 1 },
      { pane_id: "b", main: true, connected: true, last_activity_ms: 5 },
      { pane_id: "c", main: false, connected: true, last_activity_ms: 9 },
      { pane_id: "d", main: true, connected: false, last_activity_ms: 9 },
    ];
    expect(pickMain(agents, null).pane_id).toBe("b");
    expect(pickMain(agents, "a").pane_id).toBe("a");
    expect(pickMain(agents, "gone")).toBeNull();
    expect(pickMain([], null)).toBeNull();
  });

  it("speaks up once for a question and once for a silence", () => {
    const task = { state: "given", main: "m", told: null };
    const list = (status) => [{ pane_id: "m", status: "idle" }, { pane_id: "w", started_by: "m", status }, { pane_id: "x", status: "working" }];
    expect(chain(list("idle"), "m").map((a) => a.pane_id)).toEqual(["m", "w"]);
    const seen = {};
    expect(due(task, list("blocked"), 0, seen)).toBeNull();
    expect(due(task, list("blocked"), BLOCKED_MS, seen)).toBe("asks");
    expect(due({ ...task, told: "asks" }, list("blocked"), BLOCKED_MS * 2, seen)).toBeNull();
    expect(due(task, list("working"), 0, seen)).toBeNull();
    expect(due(task, list("idle"), 1, seen)).toBeNull();
    expect(due(task, list("idle"), 1 + QUIET_MS, seen)).toBe("silent");
    expect(due({ ...task, told: "silent" }, list("idle"), 9 * QUIET_MS, seen)).toBeNull();
  });
});

describe("slack", () => {
  it("finds a key as deck-server does", () => {
    const env = "# A=no\nexport A='one two'\nB = 2\nC=\n";
    expect(valueIn(env, "A")).toBe("one two");
    expect(valueIn(env, "B")).toBe("2");
    expect(valueIn(env, "C")).toBeNull();
    expect(valueIn(env, "D")).toBeNull();
  });

  it("cuts a long text at line ends", () => {
    expect(parts("aaaa\nbbbb\ncccc", 10)).toEqual(["aaaa\nbbbb", "cccc"]);
    expect(parts("x".repeat(25), 10).join("")).toBe("x".repeat(25));
    expect(parts("  ")).toEqual([]);
  });
});
