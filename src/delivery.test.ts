import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { emptyAgent, type AgentLive } from "./agent";
import { ASK_MS, type Fate } from "./confirm";
import { IDLE_MS, LOOK_MS, createDelivery, cutOf, retryOf, type Outgoing } from "./delivery";
import { wording } from "./lexicon/copy";
import { NotConfirmed } from "./node";
import type { Pending } from "./pending";
import type { ChatItem } from "./transcript";

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => { vi.useRealTimers(); });

const user = (key: string, text: string): ChatItem => ({ kind: "user", key, ts: Date.now(), text, images: [], files: [] });
const words = (text: string, o: Partial<Outgoing> = {}): Outgoing => ({ text, images: [], attached: [], items: [], ...o });
const A = { pane: "a", session: "s-a" }, B = { pane: "b", session: "s-b" };
const flush = () => vi.advanceTimersByTimeAsync(0);

/** Two chats at rest over a node that answers a command only when the test says so. */
function desk() {
  const live = (session: string): AgentLive => ({ ...emptyAgent("h1"), connected: true, sessionId: session });
  const agents: Record<string, AgentLive | undefined> = { a: live("s-a"), b: live("s-b") };
  const sent: { pane: string; method: string; params?: Record<string, unknown>; ok: () => void; no: (e: unknown) => void }[] = [];
  const server = { epoch: "n1" as string | undefined }, node = { fate: { state: "unknown", written: false } as Fate, asked: [] as string[] };
  const d = createDelivery({
    command: (pane, method, params) => new Promise<void>((ok, no) => { sent.push({ pane, method, params, ok, no }); }),
    agent: (pane) => agents[pane], server: () => server.epoch,
    fate: async (_, uuid) => { node.asked.push(uuid); return node.fate; },
  });
  const states = (pane = "a") => d.of(pane).map((m) => m.state);
  const change = (pane: string, o: Partial<AgentLive>) => { agents[pane] = { ...agents[pane]!, ...o }; };
  return { d, agents, change, sent, server, node, states, first: (pane = "a") => d.of(pane)[0] };
}

describe("a message that is sent", () => {
  it("stands in its queue at once, and is handed over with who has it", async () => {
    const t = desk(), file = { id: "f", name: "a.txt", size: 1, sent: 1, path: "/up/a.txt" };
    const done = t.d.send(A, words("go", { attached: [file], images: ["data:image/png;base64,AAAA"] }));
    expect(t.first()).toMatchObject({ text: "go", files: ["a.txt"], attached: [file], state: "sending" });
    expect(t.sent[0]).toMatchObject({ pane: "a", method: "send", params: { uuid: t.first().uuid, images: [{ media_type: "image/png", data: "AAAA" }] } });
    expect(t.sent[0].params?.text).toContain("/up/a.txt");
    t.sent[0].ok(); await done;
    expect(t.first()).toMatchObject({ state: "queued", given: { server: "n1", host: "h1" } });
  });
  it("is of the host it was given to, not of the one that came before the answer", async () => {
    const t = desk();
    void t.d.send(A, words("go"));
    t.change("a", { epoch: "h2" }); t.server.epoch = "n2";
    t.sent[0].ok(); await flush();
    expect(t.first().given).toEqual({ server: "n1", host: "h1" });
  });
  it("that was refused failed, with the reason; it is not sent again by itself", async () => {
    const t = desk();
    void t.d.send(A, words("go"));
    t.sent[0].no(new Error("the server refused deck.agent.send: no such pane"));
    await vi.advanceTimersByTimeAsync(600_000);
    expect(t.first()).toMatchObject({ state: "failed", error: "no such pane" });
    expect(t.sent).toHaveLength(1);
  });
  it("that nobody confirmed is not confirmed, and is not sent again by itself", async () => {
    const t = desk();
    void t.d.send(A, words("go"));
    t.sent[0].no(new NotConfirmed("the link broke"));
    await vi.advanceTimersByTimeAsync(600_000);
    expect([t.states(), t.sent.length]).toEqual([["unsure"], 1]);
  });
  it("and was said again by the agent stays taken, but not against a refusal", async () => {
    for (const [end, state] of [[null, "taken"], [new NotConfirmed("cut"), "taken"], [new Error("no"), "failed"]] as const) {
      const t = desk();
      void t.d.send(A, words("go"));
      t.d.heard("a", [{ uuid: t.first().uuid!, text: "go" }]);
      if (end) t.sent[0].no(end); else t.sent[0].ok();
      await flush();
      expect(t.states()).toEqual([state]);
    }
  });
  it("goes when the transcript has it, and its late end does not bring it back", async () => {
    const t = desk();
    void t.d.send(A, words("go"));
    t.d.read("a", [user(t.first().uuid!, "go")], () => false);
    t.sent[0].no(new Error("no")); await flush();
    expect(t.d.of("a")).toEqual([]);
  });
});

describe("a chat that was left", () => {
  it("gets the ends of its own messages, in any order, and no other chat does", async () => {
    const t = desk();
    void t.d.send(A, words("one")); void t.d.send(B, words("two")); void t.d.send(A, words("three"));
    const b = t.d.of("b");
    t.sent[2].ok(); t.sent[0].no(new Error("no")); await flush();
    expect(t.states("a")).toEqual(["failed", "queued"]);
    expect(t.d.of("b")).toBe(b);
    t.sent[1].no(new NotConfirmed("cut")); await flush();
    expect([t.states("a"), t.states("b")]).toEqual([["failed", "queued"], ["unsure"]]);
  });
  it("its message is not sent again, taken back or heard from another", async () => {
    const t = desk();
    void t.d.send(A, words("go")); t.sent[0].no(new Error("no")); await flush();
    const { id, uuid } = t.first();
    expect([t.d.retry(B, id), t.d.takeBack("b", id)]).toEqual(["gone", undefined]);
    t.d.heard("b", [{ uuid: uuid!, text: "go" }]);
    expect([t.states(), t.sent.length]).toEqual([["failed"], 1]);
  });
});

describe("sent again at the user's word", () => {
  const ended = async (t: ReturnType<typeof desk>, o: Partial<Outgoing> = {}, why: Error = new NotConfirmed("cut")) => { void t.d.send(A, words("go", o)); await flush(); t.sent.at(-1)!.no(why); await flush(); return t.first(); };
  it("goes once, however often it is pressed, under the same uuid", async () => {
    const t = desk(), m = await ended(t);
    expect([t.d.retry(A, m.id), t.d.retry(A, m.id)]).toEqual(["sent", "gone"]);
    expect([t.sent.length, t.sent[1].params?.uuid, t.states()]).toEqual([2, m.uuid, ["sending"]]);
    t.sent[1].ok(); await flush();
    expect([t.d.retry(A, m.id), t.states()]).toEqual(["gone", ["queued"]]);
  });
  it("plain words go to whatever session is there now; an answer or an edit only to its own", async () => {
    const plain = desk(), m = await ended(plain);
    expect(plain.d.retry({ ...A, session: "s-new" }, m.id)).toBe("sent");
    const answer = desk(), r = await ended(answer, { reply: { message: "u1", session: "s-a", by: "assistant", at: 1, quote: "q" } });
    expect([answer.d.retry({ ...A, session: "s-new" }, r.id), answer.states(), answer.sent.length]).toEqual(["moved", ["unsure"], 1]);
    expect(answer.d.retry(A, r.id)).toBe("sent");
    const edit = desk(), e = await ended(edit, { edit: { key: "u1", at: "u0" } });
    expect(edit.d.retry({ ...A, session: "s-new" }, e.id)).toBe("moved");
  });
  it("the end of the attempt before does not count for the new one", async () => {
    // The agent took it, a hook blocked it, and the answer to the command is still on its way.
    const t = desk();
    void t.d.send(A, words("go"));
    t.d.heard("a", [{ uuid: t.first().uuid!, text: "go" }]);
    t.node.fate = { state: "passed", written: false };
    const stop = t.d.confirm("a", () => true);
    await vi.advanceTimersByTimeAsync(ASK_MS); stop();
    expect(t.first()).toMatchObject({ state: "unsure", spent: true });
    expect(t.d.retry(A, t.first().id)).toBe("sent");
    expect(t.sent[1].params?.uuid).not.toBe(t.sent[0].params?.uuid);
    t.sent[0].no(new Error("no")); await flush();
    expect(t.states()).toEqual(["sending"]);
    t.sent[1].ok(); await flush();
    expect(t.states()).toEqual(["queued"]);
  });
  it("is decided by the message as it stands", () => {
    const m = (state: Pending["state"], session?: string): Pending => ({ id: "a", text: "go", images: [], files: [], at: 0, state, session });
    expect((["sending", "queued", "taken", "failed", "unsure"] as const).map((s) => retryOf(m(s), "s"))).toEqual(["gone", "gone", "gone", "sent", "sent"]);
    expect([retryOf(undefined, "s"), retryOf(m("failed", "s"), "s"), retryOf(m("failed", "other"), "s")]).toEqual(["gone", "sent", "moved"]);
  });
});

describe("taken back", () => {
  it("comes with all that was written, once, and only when it is not on its way", async () => {
    const t = desk(), file = { id: "f", name: "a.txt", size: 1, sent: 1, path: "/up/a.txt" };
    void t.d.send(A, words("go", { attached: [file], images: ["x"], edit: { key: "u1", at: "u0" } })); await flush();
    const { id } = t.first();
    expect(t.d.takeBack("a", id)).toBeUndefined();
    t.sent[0].no(new Error("no")); await flush();
    expect(t.d.takeBack("a", id)).toMatchObject({ text: "go", attached: [file], images: ["x"], edit: { key: "u1", at: "u0" }, session: "s-a" });
    expect([t.d.takeBack("a", id), t.d.retry(A, id), t.d.of("a")]).toEqual([undefined, "gone", []]);
  });
});

describe("an edit", () => {
  const edit = { edit: { key: "u1", at: null } };
  it("stops the turn first and goes when it is over", async () => {
    const t = desk(); t.change("a", { busy: true });
    void t.d.send(A, words("new", edit));
    expect(t.sent.map((s) => s.method)).toEqual(["interrupt"]);
    t.sent[0].ok(); await vi.advanceTimersByTimeAsync(1000);
    expect(t.sent).toHaveLength(1);
    t.change("a", { busy: false }); await vi.advanceTimersByTimeAsync(200);
    expect(t.sent[1]).toMatchObject({ method: "rewind", params: { text: "new", at: "" } });
  });
  it("of a turn that does not end, or was not stopped, is not sent", async () => {
    const t = desk(); t.change("a", { busy: true });
    void t.d.send(A, words("new", edit)); t.sent[0].ok();
    await vi.advanceTimersByTimeAsync(IDLE_MS + 200);
    expect(t.first()).toMatchObject({ state: "failed", error: wording.comms.editStuck });
    // Not confirmed is only the interrupt: the edit itself surely did not go.
    expect(t.d.retry(A, t.first().id)).toBe("sent");
    t.sent[1].no(new NotConfirmed("cut")); await flush();
    expect([t.states(), t.sent.map((s) => s.method)]).toEqual([["failed"], ["interrupt", "interrupt"]]);
  });
  it("does not go into another session that began while it waited", async () => {
    for (const session of ["s-new", null]) {
      const t = desk(); t.change("a", { busy: true });
      void t.d.send(A, words("new", edit)); t.sent[0].ok();
      t.change("a", { busy: false, sessionId: session }); await vi.advanceTimersByTimeAsync(200);
      expect(t.first()).toMatchObject({ state: "failed", error: wording.comms.replyMoved });
      expect(t.sent).toHaveLength(1);
    }
  });
  it("goes also where the node never said which session it is", async () => {
    const t = desk(); t.change("a", { sessionId: null });
    void t.d.send(A, words("new", edit)); await flush();
    expect(t.sent.map((s) => s.method)).toEqual(["rewind"]);
  });
  it("hides what it replaces until the chat has the new branch, or the edit failed", () => {
    const m = (key: string, state: Pending["state"]): Pending => ({ id: key, text: "", images: [], files: [], at: 0, state, edit: { key, at: null } });
    const old = [user("u1", "one"), user("u2", "two"), user("u3", "three")];
    expect(cutOf([], old, null)).toBeNull();
    for (const s of ["sending", "queued", "taken"] as const) expect(cutOf([m("u2", s)], old, null)).toBe("u2");
    for (const s of ["failed", "unsure"] as const) expect(cutOf([m("u2", s)], old, "u2")).toBeNull();
    expect(cutOf([m("u3", "sending"), m("u2", "queued")], old, null)).toBe("u2");
    // The node knows that it is written before its line is read.
    expect(cutOf([], old, "u2")).toBe("u2");
    expect(cutOf([m("u3", "sending")], old, "u2")).toBe("u2");
    expect(cutOf([], [user("u1", "one"), user("n2", "new")], "u2")).toBeNull();
  });
});

describe("a chat at rest", () => {
  it("has its node asked what became of what waits, until it is left", async () => {
    const t = desk();
    void t.d.send(A, words("go")); expect(t.d.waits("a")).toBe(false);
    t.sent[0].ok(); await flush(); expect(t.d.waits("a")).toBe(true);
    let ready = false;
    const stop = t.d.confirm("a", () => ready);
    await vi.advanceTimersByTimeAsync(ASK_MS); expect(t.node.asked).toEqual([]);
    ready = true;
    await vi.advanceTimersByTimeAsync(ASK_MS - LOOK_MS); expect(t.node.asked).toEqual([]);
    stop(); await vi.advanceTimersByTimeAsync(600_000); expect(t.node.asked).toEqual([]);
    const again = t.d.confirm("a", () => true);
    t.node.fate = { state: "dropped", written: false };
    await vi.advanceTimersByTimeAsync(ASK_MS); again();
    expect([t.node.asked, t.states(), t.d.waits("a")]).toEqual([[t.first().uuid], ["failed"], false]);
  });
  it("whose host said a uuid again knows messages by it: another client's same words are not this one", async () => {
    const t = desk();
    void t.d.send(A, words("one")); t.d.heard("a", [{ uuid: t.first().uuid!, text: "one" }]);
    void t.d.send(A, words("go"));
    t.d.heard("a", [{ uuid: "elsewhere", text: "go" }]);
    expect(t.states()).toEqual(["taken", "sending"]);
  });
});
