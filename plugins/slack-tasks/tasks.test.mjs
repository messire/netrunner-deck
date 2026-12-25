import { afterEach, describe, expect, it, vi } from "vitest";
import { parts, say, valueIn } from "../slack-common/slack.mjs";
import { BLOCKED_MS, QUIET_MS, RETRIES_MS, chain, due, failed, message, pickMain, plain, taskOf } from "./tasks.mjs";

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
    const task = { given: { main: "m" }, asked: false };
    const list = (status) => [{ pane_id: "m", status: "idle" }, { pane_id: "w", started_by: "m", status }, { pane_id: "x", status: "working" }];
    expect(chain(list("idle"), "m").map((a) => a.pane_id)).toEqual(["m", "w"]);
    const seen = {};
    expect(due(task, list("blocked"), 0, seen)).toBeNull();
    expect(due(task, list("blocked"), BLOCKED_MS, seen)).toBe("asks");
    expect(due({ ...task, asked: true }, list("blocked"), BLOCKED_MS * 2, seen)).toBeNull();
    expect(due(task, list("working"), 0, seen)).toBeNull();
    expect(due(task, list("idle"), 1, seen)).toBeNull();
    expect(due(task, list("idle"), 1 + QUIET_MS, seen)).toBe("silent");
  });

  it("tries again only what Slack did not take for certain, and not forever", () => {
    const e = (outcome, more) => Object.assign(new Error("fetch failed", { cause: { code: "ECONNREFUSED" } }), { outcome, ...more });
    const reason = "fetch failed: ECONNREFUSED";
    expect(RETRIES_MS.map((_, i) => failed(e("temporary"), i + 1, 1000))).toEqual(RETRIES_MS.map((ms, i) => ({ mark: "-retry", reason, attempt: i + 1, next: 1000 + ms })));
    expect(failed(e("temporary"), RETRIES_MS.length + 1, 0)).toEqual({ mark: "-failed", reason });
    expect(failed(e("temporary", { retryAfter: 90 }), 1, 0).next).toBe(90_000);
    expect(failed(e("permanent"), 1, 0)).toEqual({ mark: "-failed", reason });
    expect(failed(e("unknown", { sent: "9.9" }), 1, 0)).toEqual({ mark: "-unknown", reason, sent: "9.9" });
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

  describe("tells what became of a message", () => {
    afterEach(() => { vi.unstubAllGlobals(); vi.unstubAllEnvs(); });
    /** The error of a message of two parts, when Slack answers so. */
    const post = async (...answers) => {
      vi.stubEnv("DECK_SLACK_BOT_TOKEN", "xoxb-test");
      vi.stubEnv("HERDR_SOCKET_PATH", "");
      const calls = vi.fn(async () => { const a = answers.shift(); if (a instanceof Error) throw a; return a; });
      vi.stubGlobal("fetch", calls);
      const e = await say({ channel: "C1", thread: "1.1", text: "x".repeat(12_000), within: 1000 }).then(() => null, (e) => e);
      return { outcome: e.outcome, sent: e.sent, calls: calls.mock.calls.length };
    };
    const refusal = (error) => Response.json({ ok: false, error });
    const net = (cause) => Object.assign(new TypeError("fetch failed"), { cause });

    it.each([
      ["a refusal", refusal("not_in_channel"), "permanent"],
      ["a refusal that passes", refusal("ratelimited"), "temporary"],
      ["an error inside Slack", refusal("internal_error"), "unknown"],
      ["haste", new Response("", { status: 429 }), "temporary"],
      ["a server error", new Response("", { status: 503 }), "unknown"],
      ["no JSON", new Response("<html>"), "unknown"],
      ["JSON that says nothing", Response.json(null), "unknown"],
      ["no address", net({ code: "ENOTFOUND", syscall: "getaddrinfo" }), "temporary"],
      ["no connection", net({ code: "UND_ERR_CONNECT_TIMEOUT" }), "temporary"],
      ["none to any address", net({ code: "ETIMEDOUT", errors: [{ syscall: "connect" }, { syscall: "connect" }] }), "temporary"],
      ["a connection that broke off", net({ code: "ECONNRESET", syscall: "read" }), "unknown"],
      ["no answer in time", new DOMException("aborted", "TimeoutError"), "unknown"],
    ])("%s", async (_, answer, outcome) => {
      expect(await post(answer)).toEqual({ outcome, sent: undefined, calls: 1 });
    });

    it("a part of it is out: unknown, whatever stopped the rest", async () => {
      expect(await post(Response.json({ ok: true, ts: "9.9" }), refusal("ratelimited"))).toEqual({ outcome: "unknown", sent: "9.9", calls: 2 });
    });

    it("no key: nothing was sent", async () => {
      vi.stubEnv("DECK_SLACK_BOT_TOKEN", "");
      vi.stubEnv("HOME", "/nowhere");
      vi.stubEnv("USERPROFILE", "/nowhere");
      await expect(say({ channel: "C1", text: "x" })).rejects.toMatchObject({ outcome: "permanent" });
    });
  });
});
