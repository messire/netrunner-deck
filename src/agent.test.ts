import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import {
  agentStatus, allow, answerQuestions, applyMsg, askSummary, clearErrors, deny, echoesSince, emptyAgent, foldAgentLine, foldChat, isHeadlessAgent, nextMode, questionsOf, unread, withChat, liveOf,
  type AgentLive,
} from "./agent";

// The recorded Claude Code session the server's tests use too
// (AskUserQuestion, then a Write that asked for permission).
const FIXTURE = readFileSync(fileURLToPath(new URL("../server/crates/deck-agent/fixtures/ask-then-write.jsonl", import.meta.url)), "utf8");
const msgs = FIXTURE.trim().split("\n").map((l) => JSON.parse(l) as Record<string, unknown>);

/** The fixture as a subscriber sees it: numbered events, a `deck_resolved` after each request. */
function stream(epoch = "e1"): unknown[] {
  const out: unknown[] = [{ id: "s", result: { pane_id: "p", epoch, connected: true, status: "idle", session_id: null } }];
  let seq = 0;
  for (const m of msgs) {
    out.push({ event: "deck.agent.event", data: { pane_id: "p", epoch, seq: ++seq, msg: m } });
    if (m.type === "control_request") out.push({ event: "deck.agent.event", data: { pane_id: "p", epoch, seq: ++seq, msg: { type: "deck_resolved", request_id: m.request_id } } });
  }
  return out;
}

const fold = (lines: unknown[], from?: AgentLive) => lines.reduce<AgentLive | undefined>((a, l) => foldAgentLine(a, l), from)!;

describe("one message after another", () => {
  const all = (list: Record<string, unknown>[], from = emptyAgent("e")) => list.reduce((a, m) => applyMsg(a, m), from);
  const words = (session_id: string, uuid: string) => ({ type: "assistant", uuid, session_id, message: { id: uuid, content: [{ type: "text", text: uuid }] } });
  it("one it had taken already is echoed and ends without a turn", () => {
    const replay = { type: "user", uuid: "u1", isReplay: true, message: { role: "user", content: "do it" } };
    const done = { type: "command_lifecycle", command_uuid: "u1", state: "completed" };
    expect(agentStatus(all([replay]))).toBe("working");
    expect(agentStatus(all([replay, done]))).toBe("idle");
    // In a running turn, seen from its start or not, it ends nothing.
    expect(agentStatus(all([{ type: "system", subtype: "init" }, replay, done]))).toBe("working");
    expect(agentStatus(all([words("s", "a"), replay, done]))).toBe("working");
    expect(agentStatus(all([replay, { ...done, state: "started" }]))).toBe("working");
    expect(agentStatus(all([{ type: "system", subtype: "init" }, { type: "result", subtype: "success" }, replay, done]))).toBe("idle");
  });
  it("the node's record says how it stands, whatever its stream thinks", () => {
    const base = { ...emptyAgent(), sessionId: "s" };
    const chat = { older: false, live: all([words("s", "a")]) };
    expect(agentStatus(withChat(base, chat)!)).toBe("idle");
    expect(agentStatus(withChat({ ...base, busy: true }, { older: false, live: emptyAgent("e") })!)).toBe("working");
  });
  it("another session in the pane takes nothing over from the one before", () => {
    const a = all([words("s1", "one"), { type: "system", subtype: "init", session_id: "s2" }]);
    expect(a.said).toEqual([]);
    expect(all([words("s2", "two")], a).said.map((x) => x.text)).toEqual(["two"]);
    // Its record knows of the other one first.
    const chat = { older: false, live: all([words("s1", "one")]) };
    expect(withChat({ ...emptyAgent(), sessionId: "s2" }, chat)!.said).toEqual([]);
    expect(withChat({ ...emptyAgent(), sessionId: "s1" }, chat)!.said).toHaveLength(1);
  });
});

describe("foldAgentLine over a real session", () => {
  it("follows status, asks, streaming text and the session's meta", () => {
    const lines = stream();
    const seen: string[] = [];
    let a: AgentLive | undefined;
    let maxStreaming = "";
    for (const l of lines) {
      a = foldAgentLine(a, l);
      const st = agentStatus(a);
      if (seen[seen.length - 1] !== st) seen.push(st);
      if (a.streaming.length > maxStreaming.length) maxStreaming = a.streaming;
    }
    expect(seen).toEqual(["idle", "working", "blocked", "working", "blocked", "working", "idle"]);
    expect(a!.sessionId).toBe("60eef6dd-b9b4-4735-8aa2-174874c082f1");
    expect(a!.model).toBeTruthy();
    expect(a!.permissionMode).toBe("default");
    expect(a!.commands).toEqual([{ name: "review", description: "review a pull request", argumentHint: "" }]);
    expect(a!.models[0].value).toBe("default");
    expect(a!.asks).toEqual([]);
    // The last reply is kept as said (the chat hides it once the transcript has it), and is not being written any more.
    const lastText = [...msgs].reverse().find((m) => m.type === "assistant" && (m as any).message.content.some((b: any) => b.type === "text")) as any;
    expect([a!.streaming, a!.said.at(-1)!.text]).toEqual(["", lastText.message.content.find((b: any) => b.type === "text").text]);
    expect(maxStreaming.length).toBeGreaterThan(0);
  });

  it("holds the open request with what the card needs", () => {
    const lines = stream();
    const at = lines.findIndex((l) => (l as { data?: { msg?: { type?: string } } }).data?.msg?.type === "control_request");
    const a = fold(lines.slice(0, at + 1));
    expect(agentStatus(a)).toBe("blocked");
    expect(a.asks).toHaveLength(1);
    expect(a.asks[0].tool).toBe("AskUserQuestion");
    const qs = questionsOf(a.asks[0]);
    expect(qs[0].options.map((o) => o.label)).toEqual(["a.txt", "b.txt"]);
    const r = answerQuestions(a.asks[0], { [qs[0].question]: ["b.txt"] });
    expect(r.behavior).toBe("allow");
    expect((r.updatedInput as { answers: Record<string, string> }).answers).toEqual({ [qs[0].question]: "b.txt" });
    expect((r.updatedInput as { questions: unknown[] }).questions).toBeTruthy();
  });

  it("skips replayed events and starts over on a new epoch", () => {
    const lines = stream();
    const once = fold(lines);
    const twice = fold(lines.slice(1), once); // a reconnect replays the same epoch
    expect(twice).toEqual(once);
    const fresh = foldAgentLine(once, { event: "deck.agent.reset", data: { pane_id: "p", epoch: "e2" } });
    expect(fresh.epoch).toBe("e2");
    expect(fresh.commands).toEqual([]);
    expect(fresh.connected).toBe(true);
  });
});

describe("applyMsg", () => {
  it("settings, host state, stderr and failed results", () => {
    let a = applyMsg(emptyAgent("e"), { type: "deck_settings", permission_mode: "plan", model: "sonnet" });
    expect([a.permissionMode, a.model]).toEqual(["plan", "sonnet"]);
    a = applyMsg(a, { type: "deck_host", state: "running" });
    expect(a.host.state).toBe("running");
    a = applyMsg(a, { type: "user", message: { content: "hi" } });
    expect(agentStatus(a)).toBe("working");
    a = applyMsg(a, { type: "deck_host", state: "log", detail: "Invalid API key" });
    a = applyMsg(a, { type: "result", subtype: "success", is_error: true, result: "Not logged in · Please run /login" });
    expect(agentStatus(a)).toBe("idle");
    expect(a.notes.map((n) => n.kind)).toEqual(["log", "error"]);
    a = applyMsg(a, { type: "deck_host", state: "exited", detail: "code 1" });
    expect(a.host).toEqual({ state: "exited", detail: "code 1" });
  });

  it("a failed result's note goes once the agent moves on or the account changes", () => {
    const limited = (): AgentLive => {
      let a = applyMsg(emptyAgent("e"), { type: "deck_host", state: "log", detail: "stderr line" });
      a = applyMsg(a, { type: "assistant", error: "rate_limit", message: { content: [{ type: "text", text: "You've hit your limit" }] } });
      a = applyMsg(a, { type: "result", subtype: "success", is_error: true, result: "You've hit your 5-hour limit · resets 3am" });
      expect(a.notes.map((n) => n.kind)).toEqual(["log", "error"]);
      return a;
    };
    expect(applyMsg(limited(), { type: "user", message: { content: "again" } }).notes.map((n) => n.kind)).toEqual(["log"]);
    expect(applyMsg(limited(), { type: "stream_event", event: { type: "message_start" } }).notes.map((n) => n.kind)).toEqual(["log"]);
    expect(applyMsg(limited(), { type: "assistant", message: { content: [{ type: "text", text: "hi" }] } }).notes.map((n) => n.kind)).toEqual(["log"]);
    expect(clearErrors(limited()).notes.map((n) => n.kind)).toEqual(["log"]);
    const clean = emptyAgent();
    expect(clearErrors(clean)).toBe(clean);
  });

  it("a tool result is not a new turn; a cancel closes the ask", () => {
    let a = applyMsg(emptyAgent(), { type: "user", message: { content: [{ type: "tool_result", tool_use_id: "t" }] } });
    expect(a.busy).toBe(false);
    a = applyMsg(a, { type: "user", isReplay: true, message: { content: "<local-command-stdout>Set model to `opus`</local-command-stdout>" } });
    expect(a.busy).toBe(false);
    a = applyMsg(a, { type: "control_request", request_id: "q", request: { subtype: "can_use_tool", tool_name: "Bash", input: { command: "ls" } } });
    expect(agentStatus(a)).toBe("blocked");
    a = applyMsg(a, { type: "control_cancel_request", request_id: "q" });
    expect(a.asks).toEqual([]);
  });

  it("the link note", () => {
    const a = foldAgentLine(emptyAgent("e"), { event: "deck.agent.link", data: { error: "offline" } });
    expect(a.linkError).toBe("offline");
    const b = foldAgentLine(a, { id: "s", result: { epoch: "e", connected: true } });
    expect(b.linkError).toBeNull();
  });
});

describe("answers and labels", () => {
  const ask = { requestId: "r", tool: "Write", input: { file_path: "/a.txt", content: "hi" }, description: "a.txt", suggestions: [{ type: "setMode", mode: "acceptEdits", destination: "session" }], toolUseId: "t", more: false, answerable: true };
  it("allow / deny / remember", () => {
    expect(allow(ask)).toEqual({ behavior: "allow", updatedInput: ask.input });
    expect(allow(ask, ask.input, true).updatedPermissions).toEqual(ask.suggestions);
    expect(deny("no").behavior).toBe("deny");
  });
  it("card summaries", () => {
    expect(askSummary(ask)).toEqual({ head: "write /a.txt", body: "hi" });
    expect(askSummary({ ...ask, tool: "Bash", input: { command: "ls -la", description: "List files" } })).toEqual({ head: "List files", body: "ls -la" });
    expect(askSummary({ ...ask, tool: "ExitPlanMode", input: { plan: "1. do it" } }).body).toBe("1. do it");
    expect(askSummary({ ...ask, tool: "mcp__x__y", input: {}, description: "" }).head).toBe("mcp__x__y");
  });
  it("modes and agent label", () => {
    expect(nextMode("default")).toBe("acceptEdits");
    expect(nextMode("plan")).toBe("default");
    expect(nextMode(null)).toBe("acceptEdits");
    expect(isHeadlessAgent("deck-claude")).toBe(true);
    expect(isHeadlessAgent("claude")).toBe(false);
  });
});

describe("sign-in needed", () => {
  const init = (tokenSource: string) => ({ type: "control_response", response: { subtype: "success", request_id: "deck-init", response: { account: { apiProvider: "firstParty", tokenSource } } } });
  it("follows Claude Code's own verdict", () => {
    let a = applyMsg(emptyAgent("e"), init("none"));
    expect(a.auth).toBeTruthy();
    a = applyMsg(a, { type: "result", subtype: "success", is_error: true, result: "Authentication required · Sign in again to continue" });
    expect(a.auth).toBeTruthy();
    a = applyMsg(applyMsg(emptyAgent("e"), init("claude.ai")), { type: "assistant", error: "authentication_failed", message: { content: [] } });
    expect(a.auth).toBeTruthy();
    a = applyMsg(a, { type: "result", subtype: "success", is_error: false, result: "hi" });
    expect(a.auth).toBeNull();
    expect(applyMsg(emptyAgent("e"), init("claude.ai")).auth).toBeNull();
  });
  it("a fresh claude (restarted after a sign-in) clears an old refusal until its init says otherwise", () => {
    let a = applyMsg(emptyAgent("e"), { type: "assistant", error: "authentication_failed", message: { content: [] } });
    expect(a.auth).toBeTruthy();
    a = applyMsg(a, { type: "deck_host", state: "running", detail: null });
    expect(a.auth).toBeNull();
    expect(applyMsg(a, init("none")).auth).toBeTruthy();
  });
  it("clears when claude starts again signed in (its account has an email, no tokenSource)", () => {
    const signedIn = { type: "control_response", response: { subtype: "success", request_id: "deck-init", response: { account: { email: "a@example.com", subscriptionType: "Claude Team", apiProvider: "firstParty" } } } };
    const a = applyMsg(applyMsg(emptyAgent("e"), init("none")), signedIn);
    expect(a.auth).toBeNull();
  });
  it("the host's running note names the session", () => {
    const a = applyMsg(emptyAgent("e"), { type: "deck_host", state: "running", detail: null, session_id: "s-9" });
    expect([a.sessionId, a.host.state]).toEqual(["s-9", "running"]);
  });
});

describe("meter (ADR 0007)", () => {
  it("takes the context window from a result and the 5-hour use from rate limit events", () => {
    let a = emptyAgent("e");
    expect(a.meter).toEqual({ contextWindow: null, fiveHourPct: null });
    a = applyMsg(a, { type: "rate_limit_event", rate_limit_info: { status: "allowed_warning", rateLimitType: "five_hour", utilization: 0.42 } });
    expect(a.meter.fiveHourPct).toBeCloseTo(42);
    a = applyMsg(a, { type: "rate_limit_event", rate_limit_info: { status: "allowed", rateLimitType: "seven_day", utilization: 0.9 } });
    expect(a.meter.fiveHourPct).toBeCloseTo(42);
    a = applyMsg(a, { type: "result", subtype: "success", result: "ok", modelUsage: { "claude-x": { contextWindow: 1000000 }, haiku: { contextWindow: 200000 } } });
    expect(a.meter.contextWindow).toBe(1_000_000);
  });
  it("seeds from the server's summary", () => {
    const a = foldAgentLine(undefined, { result: { epoch: "e", connected: true, meter: { context_window: 200000, five_hour_pct: 12 } } });
    expect(a.meter).toEqual({ contextWindow: 200000, fiveHourPct: 12 });
  });
});

describe("the chat on screen (ADR 0017)", () => {
  const record = { pane_id: "p", away: false, session: "s", connected: true, status: "blocked" as const, model: "opus", mode: "plan", host: null, main: false, started_by: null, failed: false, asks: [{ request_id: "r", tool: "Bash", answerable: true }], notes: [], dirs: null, auth: { id: "e/4" } };
  const message = (uuid: string, text: string) => ({ type: "assistant", uuid, message: { id: `m-${uuid}`, content: text ? [{ type: "text", text }] : [{ type: "tool_use", id: "t", name: "Bash", input: {} }] } });
  const event = (seq: number, msg: unknown) => ({ event: "deck.chat.event", data: { seq, msg } });
  const snapshot = (o: object) => ({ event: "deck.chat.snapshot", data: { epoch: "e", seq: 0, resumed: false, meter: {}, events: [], ...o } });

  it("the record says what is asked and who is signed in", () => {
    const a = liveOf(record);
    expect([a.busy, a.sessionId, a.model, a.permissionMode, a.auth]).toEqual([true, "s", "opus", "plan", "e/4"]);
    // Without its input it cannot be answered, whatever the flag says.
    expect(a.asks[0]).toMatchObject({ requestId: "r", more: true, answerable: false });
  });
  it("its stream adds the details and does not change what the record says", () => {
    const c = foldChat(undefined, false, [snapshot({ seq: 1, events: [{ seq: 1, msg: message("a", "hello") }] }), event(2, { type: "result", subtype: "success", result: "ok" })]);
    const a = withChat(liveOf(record), c)!;
    expect([a.said.map((x) => x.text), a.busy, a.asks.length]).toEqual([["hello"], true, 1]);
  });
  it("a repeated event counts once; a snapshot that does not resume starts anew", () => {
    let c = foldChat(undefined, false, [snapshot({}), event(1, message("a", "one")), event(1, message("a", "one"))]);
    expect(c.live.said).toHaveLength(1);
    c = foldChat(c, false, [snapshot({ epoch: "f", seq: 1, events: [{ seq: 1, msg: message("b", "two") }] })]);
    expect(c.live.said.map((x) => x.text)).toEqual(["two"]);
    expect(foldChat(c, true, []).live.said).toEqual([]);
  });
  it("a host that is not there yet is no error; a broken link is, until it is back", () => {
    const absent = { event: "deck.chat.absent", data: {} }, lost = { event: "deck.chat.link", data: { error: "ssh exited" } };
    const c = foldChat(undefined, false, [snapshot({}), absent]);
    expect(c.live.linkError).toBeNull();
    const broken = foldChat(c, false, [lost]);
    expect(broken.live.linkError).toBe("ssh exited");
    expect(foldChat(broken, false, [snapshot({ resumed: true })]).live.linkError).toBeNull();
    // The server is back before the host: it answers. And a link that breaks again is lost again.
    expect(foldChat(broken, false, [absent]).live.linkError).toBeNull();
    expect(foldChat(broken, false, [absent, lost]).live.linkError).toBe("ssh exited");
  });
  it("what the page has is not said twice, and nothing after it is missing", () => {
    const { said } = foldChat(undefined, false, [snapshot({}), event(1, message("a", "one")), event(2, message("b", "")), event(3, message("c", "three"))]).live;
    const shown = (...ids: string[]) => unread(said, (s) => ids.includes(s.uuid)).map((s) => s.text);
    expect([shown(), shown("a"), shown("b"), shown("c")]).toEqual([["one", "three"], ["three"], ["three"], []]);
  });
  it("an older server's stream carries all of it", () => {
    const a = withChat(liveOf(record), foldChat(undefined, true, stream()))!;
    expect(a.epoch).toBe("e1");
    expect(a.commands.length).toBeGreaterThan(0);
  });

  it("no echoed message is lost between two looks", () => {
    const say = (a: AgentLive, text: string) => applyMsg(a, { type: "user", uuid: `u-${text}`, message: { role: "user", content: text } });
    const echo = (text: string) => ({ uuid: `u-${text}`, text });
    const one = say(emptyAgent("e"), "first");
    const three = say(say(one, "second"), "second");
    expect(echoesSince(three, 1)).toEqual([echo("second"), echo("second")]);
    expect(echoesSince(three, 3)).toEqual([]);
    // A new session's count begins anew.
    expect(echoesSince(one, 3)).toEqual([echo("first")]);
  });
});
