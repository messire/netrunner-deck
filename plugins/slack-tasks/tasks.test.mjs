import { linkSync, mkdtempSync, readFileSync, readdirSync, rmSync, unlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { parts, say, valueIn } from "../slack-common/slack.mjs";
import { BLOCKED_MS, QUIET_MS, RETRIES_MS, chain, due, failed, message, pickMain, plain, taskOf } from "./tasks.mjs";
import { Tasks } from "./store.mjs";

vi.mock("node:fs", async (original) => { const fs = await original(); return { ...fs, ...Object.fromEntries(["linkSync", "readFileSync", "rmSync", "writeFileSync"].map((name) => [name, vi.fn(fs[name])])) }; });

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

describe("the store", () => {
  const DAY = 86_400_000;
  const NOW = Date.now();
  let dir, tasks;
  const file = (name) => join(dir, "tasks", name);
  const files = () => readdirSync(join(dir, "tasks")).sort();
  const put = (id, at, ...marks) => {
    tasks.add({ id, at, text: "x" });
    for (const mark of marks) writeFileSync(file(`${id}.${mark}`), mark === "given" ? '{"main":"m"}' : "");
  };
  const ids = (of = tasks, now = NOW) => of.open(now).map((t) => t.id);
  /** The tasks whose text was read meanwhile. */
  const read = (what) => {
    readFileSync.mockClear();
    what();
    return readFileSync.mock.calls.map(([path]) => String(path)).filter((path) => path.endsWith(".json"));
  };
  beforeEach(() => { dir = mkdtempSync(join(tmpdir(), "deck-tasks-")); tasks = new Tasks(dir); });
  afterEach(() => rmSync(dir, { recursive: true, force: true }));

  // (What is counted is reads: two sizes show that they do not grow. The tasks that are done lie there from before: written
  // plainly, as `add` waits for the disk with each of them, and a slow one took longer than a test may.)
  it.each([10, 200])("a look reads the open task only, next to %i that are done", (count) => {
    for (let i = 0; i < count; i++) {
      writeFileSync(file(`C1-${i}.1.json`), JSON.stringify({ id: `C1-${i}.1`, at: NOW, text: "x" }));
      writeFileSync(file(`C1-${i}.1.${i % 2 ? "answered" : "silent"}`), "");
    }
    put("C1-open.1", NOW, "given");
    expect(read(() => expect(ids()).toEqual(["C1-open.1"]))).toEqual([file("C1-open.1.json")]);
    expect(read(() => tasks.clean(NOW))).toHaveLength(count + 1);
    expect(read(() => tasks.clean(NOW))).toEqual([]);
    put("C1-new.1", NOW);
    expect(read(() => tasks.clean(NOW))).toEqual([file("C1-new.1.json")]);
  });

  it("gives the open ones in their order, with what became of them", () => {
    put("C1-2.1", NOW - 1, "asks");
    put("C1-1.1", NOW - 2, "given", "asks-failed", "silent-sending");
    put("C1-3.1", NOW, "silent-unknown", "silent-retry", "silent-failed");
    put("C1-4.1", NOW, "silent", "silent-retry");
    expect(tasks.open(NOW)).toEqual([
      { id: "C1-1.1", at: NOW - 2, text: "x", asked: false, given: { main: "m" } },
      { id: "C1-2.1", at: NOW - 1, text: "x", asked: true, given: null },
      { id: "C1-3.1", at: NOW, text: "x", asked: false, given: null },
    ]);
    expect(tasks.add({ id: "C1-4.1", at: NOW })).toBe(false);
  });

  it("sees what another program does between two looks, and a task once it is whole", () => {
    const other = new Tasks(dir);
    put("C1-1.1", NOW);
    expect(ids(other)).toEqual(["C1-1.1"]);
    Tasks.answered(tasks.path("C1-1.1"));
    expect(ids(other)).toEqual([]);
    const whole = JSON.stringify({ id: "C1-2.1", at: NOW });
    writeFileSync(file("C1-2.1.json"), whole.slice(0, 9));
    other.clean(NOW);
    expect(ids(other)).toEqual([]);
    writeFileSync(file("C1-2.1.json"), whole);
    expect(ids(other)).toEqual(["C1-2.1"]);
    // The time was not taken from the part.
    other.clean(NOW + 31 * DAY);
    expect(files()).toEqual([]);
  });

  it("keeps a task and its marks for 30 days from when it came, over a restart too", () => {
    const marks = ["given", "asks", "noMain-retry", "silent-failed", "silent-sending", "silent-unknown"];
    put("C1-1.1", NOW - 30 * DAY, ...marks);
    put("C1-2.1", NOW - 29 * DAY, "answered");
    tasks.clean(NOW);
    expect(ids()).toEqual(["C1-1.1"]);
    expect(files()).toHaveLength(9);
    expect(ids(tasks, NOW + 1)).toEqual([]);
    new Tasks(dir).clean(NOW + 1);
    expect(files()).toEqual(["C1-2.1.answered", "C1-2.1.json"]);
    // The first one's memory of what the other cleared away does no harm.
    tasks.clean(NOW + 1);
    tasks.clean(NOW + 2 * DAY);
    expect(files()).toEqual([]);
  });

  it("clears away by their age what has no task and what cannot be read", () => {
    const old = new Date(NOW - 31 * DAY);
    for (const name of ["C1-1.1.answered", "C1-2.1.json", "C1-3.1.answered", "C1-4.1.json"]) writeFileSync(file(name), "");
    for (const name of ["C1-1.1.answered", "C1-2.1.json"]) utimesSync(file(name), old, old);
    tasks.clean(NOW);
    expect(files()).toEqual(["C1-3.1.answered", "C1-4.1.json"]);
  });

  it("a clearing that stops midway leaves no task without its marks", () => {
    for (let i = 0; i < 8; i++) put(`C1-${i}.1`, NOW - 31 * DAY, "given", "answered", "asks");
    const real = rmSync.getMockImplementation();
    const begun = new Set();
    rmSync.mockImplementation((path, how) => {
      const id = path.slice(0, path.lastIndexOf("."));
      if (begun.has(id)) throw new Error("stopped");
      begun.add(id);
      real(path, how);
    });
    try { tasks.clean(NOW); } finally { rmSync.mockImplementation(real); }
    expect(files()).toHaveLength(24);
    expect(files().filter((name) => name.endsWith(".json"))).toEqual([]);
  });

  it("a full disk does not hold a phrase back for good", () => {
    const real = writeFileSync.getMockImplementation();
    writeFileSync.mockImplementationOnce((path, _, how) => {
      real(path, "", how);
      throw Object.assign(new Error("ENOSPC"), { code: "ENOSPC", syscall: "write" });
    });
    expect(() => tasks.reserve("C1-1.1.silent", { attempt: 1 })).toThrow("ENOSPC");
    expect(files()).toEqual([]);
    expect(tasks.reserve("C1-1.1.silent", { attempt: 1 })).toBe(true);
    expect(tasks.reserve("C1-1.1.silent", { attempt: 1 })).toBe(false);
  });

  it.each(["the disk is full", "a crash"])("a write cut off by %s hides nothing: the same again is taken once", (how) => {
    const real = writeFileSync.getMockImplementation();
    const cutOff = () => writeFileSync.mockImplementationOnce((path, text, opts) => {
      real(path, text.slice(0, 9), opts);
      // A crash clears nothing away.
      if (how === "a crash") rmSync.mockImplementationOnce(() => {});
      throw Object.assign(new Error("ENOSPC"), { code: "ENOSPC", syscall: "write" });
    });
    const task = { id: "C1-1.1", at: NOW, text: "x" };
    cutOff();
    expect(() => tasks.add(task)).toThrow("ENOSPC");
    expect(ids()).toEqual([]);
    const after = new Tasks(dir);
    expect(after.add(task)).toBe(true);
    expect(after.add(task)).toBe(false);
    expect(ids(after)).toEqual(["C1-1.1"]);

    cutOff();
    expect(() => after.give("C1-1.1", { main: "m" })).toThrow("ENOSPC");
    expect(after.open(NOW)[0].given).toBeNull();
    expect(after.give("C1-1.1", { main: "m" })).toBe(true);
    expect(after.give("C1-1.1", { main: "other" })).toBe(false);
    expect(after.open(NOW)[0].given).toEqual({ main: "m" });
    // What the crash left goes with time.
    after.clean(NOW + 31 * DAY);
    after.clean(Date.now() + 62 * DAY);
    expect(files()).toEqual([]);
  });

  it("without hard links it is still created once, and a write that fails leaves nothing", () => {
    const [link, write] = [linkSync, writeFileSync].map((f) => f.getMockImplementation());
    linkSync.mockImplementation(() => { throw Object.assign(new Error("EPERM"), { code: "EPERM" }); });
    try {
      const task = { id: "C1-1.1", at: NOW, text: "x" };
      writeFileSync.mockImplementationOnce(write).mockImplementationOnce((fd) => {
        write(fd, "{");
        throw Object.assign(new Error("ENOSPC"), { code: "ENOSPC", syscall: "write" });
      });
      expect(() => tasks.add(task)).toThrow("ENOSPC");
      expect(files()).toEqual([]);
      expect(tasks.add(task)).toBe(true);
      expect(tasks.add(task)).toBe(false);
      expect(ids()).toEqual(["C1-1.1"]);
      expect(files()).toEqual(["C1-1.1.json"]);
    } finally { linkSync.mockImplementation(link); }
  });

  it("goes on when another bridge clears away the same", () => {
    const other = new Tasks(dir);
    for (const id of ["C1-1.1", "C1-2.1", "C1-3.1"]) put(id, NOW - 31 * DAY, "answered");
    // While this one reads the first, the other takes the second away in part.
    const real = readFileSync.getMockImplementation();
    readFileSync.mockImplementationOnce((...args) => {
      unlinkSync(file("C1-2.1.json"));
      return real(...args);
    });
    tasks.clean(NOW);
    other.clean(NOW);
    expect(files().filter((name) => !name.startsWith("C1-2.1"))).toEqual([]);
    tasks.clean(NOW + 31 * DAY);
    expect(files()).toEqual([]);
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
