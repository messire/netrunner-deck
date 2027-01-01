import { readFileSync } from "node:fs";
import { createRoot, createSignal } from "solid-js";
import { describe, expect, it } from "vitest";
import said from "./fixtures/constructs-rpc.json";
import { noteOf } from "./decisions";
import { kept, snapshot } from "./kept";

describe("a wish that was not confirmed", () => {
  const sent = { pane: "a|p1", name: "atlas", text: "watch the builds" };
  it("is not simply sent again; other words are another wish", () => {
    expect(doubtOf(sent, " watch the builds\n")).toBe(sent);
    expect([doubtOf(sent, "watch the tests"), doubtOf(null, sent.text)]).toEqual([null, null]);
  });
  it("is kept with the draft", () => {
    expect(parseDoubt(JSON.stringify(sent))).toEqual(sent);
    for (const v of [null, "", "{}", "[1]", "{\"pane\":1}"]) expect(parseDoubt(v)).toBeNull();
  });
});
import { marked } from "marked";
import { wording } from "./lexicon/copy";
import { aimAt, brokenOf, callText, cardOf, linkedBot, chatBot, dateOf, does, doubtOf, parseDoubt, triggerOf, grouped, holdsOf, lastOf, lifeOf, linesOf, mainAct, moveConstruct, needsUser, newConstructText, nodeNamed, parsePeriod, periodOf, placed, relayed, slotsOf, span, strayed, tasksSorted, unsettledOf, wakesOf, type ArchivePage, type BackupList, type BotLife, type BotTask, type Construct, type ConstructDetails, type ConstructNode, type Hold, type LedgerBots, type LedgerPage, type ListSays, type Migration, type NodeSays, type Placed, type Postmortem, type Restored, type Verified } from "./constructs";

const bot = (o: Partial<Construct> = {}): Construct => ({
  id: "bot-1", name: "Shop PR Reviewer", about: "", owner: "me", version: 1, last_version: 1, revision: 1, trigger: { kind: "interval", every_s: 60 }, desired: "active", state: "active",
  reason: null, waiting: null, running: null, listening: null, next_ms: null, last_ok_ms: null, failures: 0, last_run: { at_ms: 88_000, ms: 5, ok: true, reason: null, kind: "check", events: 0 },
  pending: 0, attention: 0, asks: [], ai_today: 0, ai_total: 0, ai_per_day: 50, trial: "ok", tested: true, leaving: null, arriving: false, ...o,
});
const node = (o: Partial<ConstructNode> = {}): ConstructNode => ({ id: "a", name: "Remote", at: 90_000, error: null, old: false, bots: [bot()], broken: [], skew: 0, features: [], holds: [], archived: 0, migration: null, ice: true, ...o });
const at = (b: Partial<Construct>, n: Partial<ConstructNode> = {}): Placed => ({ id: "k", bot: bot(b), node: node(n) });

describe("a link to a bot's card (#71)", () => {
  it("is written as the instruction of the bots says, and survives the chat's markdown", () => {
    const help = readFileSync(new URL("../docs/constructs.md", import.meta.url), "utf8");
    const link = /`(\[NAME\]\(#construct\/ID\))`/.exec(help)![1].replace("ID", "bot-1");
    const href = /href="([^"]*)"/.exec(marked.parse(link, { async: false }) as string)![1];
    expect(linkedBot(href)).toBe("bot-1");
    for (const other of ["https://example.com/#construct/bot-1", "#construct/", "#construct/a/b", "#top", ""]) expect(linkedBot(other)).toBeNull();
  });
  it("leads to the bot on the chat's node, else to where it is now", () => {
    const here = { ...at({}, { id: "a" }), id: "a|bot-1" }, there = { ...at({}, { id: "b" }), id: "b|bot-1" };
    expect(cardOf("bot-1", [here, there], "b")).toBe(there);
    expect(cardOf("bot-1", [{ ...here, bot: bot({ leaving: "B" }) }, there], "c")).toBe(there);
    expect(cardOf("bot-2", [here, there], "a")).toBeUndefined();
  });
  it("is opened by App in CONSTRUCTS", () => {
    const app = readFileSync(new URL("./App.tsx", import.meta.url), "utf8");
    expect(app).toMatch(/const bot = linkedBot\(href\);\s*if \(bot\) showBot\(bot\);/);
    expect(app).toMatch(/<Constructs [^\n]*asked=\{askedBot\(\)\}/);
  });
});

describe("groups", () => {
  it("a bot between two runs is active; the same name on two nodes stays two", () => {
    const g = grouped([node(), node({ id: "b", name: "Local", bots: [bot(), bot({ id: "bot-2", state: "failed" })] })]);
    expect(g.map((x) => [x.id, x.items.map((i) => i.id)])).toEqual([["failed", ["b|bot-2"]], ["active", ["b|bot-1", "a|bot-1"]]]);
  });
  it("a node that does not answer is unknown, never active or failed", () => {
    const g = grouped([node({ error: "offline", bots: [bot(), bot({ id: "x", state: "failed" })] })]);
    expect(g.map((x) => x.id)).toEqual(["unknown"]);
    expect(noteOf([node({ error: "offline", bots: [bot({ state: "failed" })] })])).toEqual({ count: 0, alarms: [] });
    expect(lastOf(at({}, { error: "offline" }), 150_000)).toContain("1 min");
  });
  it("the strip counts the active ones and says what is wrong", () => {
    const n = noteOf([node({ bots: [bot(), bot({ id: "2", state: "failed" }), bot({ id: "3", attention: 1 })] })]);
    expect(n.count).toBe(2);
    expect(n.alarms.map((a) => [a.kind, a.count])).toEqual([["failed", 1], ["input", 1]]);
    expect(noteOf([node({ bots: [bot({ asks: [{ version: 2, wants: ["network"] }] })] })]).alarms.map((a) => a.kind)).toEqual(["input"]);
  });
});

describe("records a node could not load", () => {
  it("are told per node, also when both have the same id, and make no card", () => {
    const nodes = [node({ broken: [{ id: "bot-9", reason: "bad json" }] }), node({ id: "b", name: "Local", error: "offline", bots: [], broken: [{ id: "bot-9", reason: "no file" }] }), node({ id: "c" })];
    expect(brokenOf(nodes)).toEqual([
      { id: "a", name: "Remote", stale: false, records: [{ id: "bot-9", reason: "bad json" }] },
      { id: "b", name: "Local", stale: true, records: [{ id: "bot-9", reason: "no file" }] },
    ]);
    expect(grouped(nodes).flatMap((g) => g.items.map((x) => x.id))).toEqual(["a|bot-1", "c|bot-1"]);
  });
});

describe("a card", () => {
  it("says when and what", () => {
    expect(lastOf(at({}), 100_000)).toMatch(/12s/);
    // The node's clock is a minute ahead: its own times count.
    expect(lastOf(at({ last_run: { ...bot().last_run!, at_ms: 148_000 } }, { skew: 60_000 }), 100_000)).toMatch(/12s/);
    expect(lastOf(at({ state: "failed", reason: "Connection timeout" }), 0)).toBe("Connection timeout");
    expect([periodOf({ kind: "interval", every_s: 60 }), periodOf({ kind: "interval", every_s: 3600 }), periodOf({ kind: "interval", every_s: 90 })].map((x) => x.replace(/^\S+ /, ""))).toEqual(["1 min", "1 h", "90 s"]);
    expect([5_000, 120_000, 7_200_000, 180_000_000].map(span)).toEqual(["5s", "2 min", "2 h", "2 d"]);
  });
  it("has one button for its state, and none that sends an unknown write again", () => {
    expect([at({}), at({ state: "paused" }), at({ state: "failed" }), at({ state: "failed", attention: 1 }), at({ state: "stopped", tested: false }), at({}, { error: "x" }), at({ leaving: "b" })].map(mainAct))
      .toEqual(["pause", "start", "retry", "details", "details", null, null]);
  });
  it("reads a period as people write it", () => {
    expect([parsePeriod("5 min"), parsePeriod("every 2h"), parsePeriod("3s"), parsePeriod("soon")]).toEqual([{ kind: "interval", every_s: 300 }, { kind: "interval", every_s: 7200 }, null, null]);
    expect(parsePeriod("0 9 * * 1-5 Europe/Belgrade")).toEqual({ kind: "cron", cron: "0 9 * * 1-5", tz: "Europe/Belgrade" });
  });
});

/** Two nodes as `move_to.rs` behaves; `fail` breaks a call once, `lost` does it and loses the answer. */
function nodes(o: { fail?: string; lost?: string; trial?: string } = {}) {
  type N = { arriving: boolean; leaving: boolean; running: boolean; tested: boolean };
  const at: Record<string, N | null> = { a: { arriving: false, leaving: false, running: true, tested: true }, b: null };
  const log: string[] = [];
  let bothRan = false;
  const call = async (n: string, method: string) => {
    log.push(`${n}.${method}`);
    if (o.fail === `${n}.${method}`) { o.fail = undefined; throw new Error("cut"); }
    const x = at[n];
    let r: unknown = {};
    if (method === "receive") at[n] ??= { arriving: true, leaving: false, running: false, tested: false };
    else if (method === "gone") { if (x && !x.leaving) throw new Error("not moving"); at[n] = null; }
    else if (method === "refuse") { if (x && !x.arriving) throw new Error("not moving"); at[n] = null; }
    else if (!x) throw new Error("not_found: there is no bot bot-1 on this node");
    else if (method === "trial") x.tested = o.trial !== "failed";
    else if (method === "leave") { x.leaving = true; x.running = false; r = { stopped: true }; }
    else if (method === "stay") { x.leaving = false; x.running = true; }
    else if (method === "settle") { x.arriving = false; x.running = true; }
    if (["get", "receive"].includes(method)) r = { ...at[n], trial: { state: o.trial ?? "ok", reason: "no gh" } };
    if (at.a?.running && at.b?.running) bothRan = true;
    if (o.lost === `${n}.${method}`) { o.lost = undefined; throw new Error("cut"); }
    return r;
  };
  return { at, log, call, both: () => bothRan, go: () => moveConstruct(call, "bot-1", "a", "b", "B", 0) };
}

describe("a move", () => {
  const there = (n: ReturnType<typeof nodes>) => [n.at.a, n.at.b?.running, n.both()];
  it("tries it there, stops it here, hands it over", async () => {
    const n = nodes();
    await n.go();
    expect(there(n)).toEqual([null, true, false]);
    expect(n.log.indexOf("b.trial")).toBeLessThan(n.log.indexOf("a.leave"));
  });
  it("tells the old node what the new one does, so that nothing it has is lost there", async () => {
    const n = nodes(), asked: unknown[] = [];
    await moveConstruct(async (at, method, params) => { if (method === "leave") asked.push(params); const r = await n.call(at, method); return method === "node" ? { features: ["life"] } : r; }, "bot-1", "a", "b", "B", 0);
    expect(asked).toEqual([{ id: "bot-1", to: "B", features: ["life"] }]);
  });
  it("a trial that fails there leaves the old one as it was", async () => {
    const n = nodes({ trial: "failed" });
    await expect(n.go()).rejects.toThrow("no gh");
    expect([n.at.a?.running, n.at.b, n.log.includes("a.leave")]).toEqual([true, null, false]);
  });
  for (const step of ["a.files", "b.receive", "b.trial", "a.leave", "a.handover", "b.accept", "a.gone", "b.settle"])
    for (const how of ["fail", "lost"] as const)
      it(`${how === "fail" ? "cut before" : "answer lost after"} ${step}: never both, and the same call ends it`, async () => {
        const n = nodes({ [how]: step });
        await expect(n.go()).rejects.toThrow("cut");
        expect(n.both()).toBe(false);
        // Before the old one is gone everything is as before; after it nothing runs until the move goes on.
        expect(!!n.at.a?.running || !!n.at.b?.running).toBe(!["a.gone", "b.settle"].includes(step) || (step === "b.settle" && how === "lost"));
        if (step === "b.settle" && how === "lost") return;
        await n.go();
        expect(there(n)).toEqual([null, true, false]);
      });
});

describe("an agent's request for another node", () => {
  const list = [{ id: "a", name: "Local" }, { id: "b", name: "VPS" }];
  const run = async (method: string, params: Record<string, unknown>, to = "vps", taken = true) => {
    const calls: [string, string, Record<string, unknown>][] = [];
    await relayed({ source: "a", deck: "d", nodes: list, job: { id: 7, node: to, method, params }, move: async (...x) => x,
      call: async (n, m, p) => { calls.push([n, m, p]); return m === "relay.take" ? { taken } : { ok: 1 }; } });
    return calls;
  };
  it("goes to the node it names, marked as foreign, and is answered", async () => {
    expect(await run("create", { spec: 1 })).toEqual([["a", "relay.take", { relay_id: 7, deck: "d" }], ["b", "create", { spec: 1, foreign: true, made_by: null }], ["a", "relay.answer", { relay_id: 7, result: { ok: 1 } }]]);
  });
  it("one that another Deck took is left alone; an unknown name is an answer", async () => {
    expect(await run("list", {}, "vps", false)).toHaveLength(1);
    const c = await run("list", {}, "mars");
    expect((c[1][2].error as { message: string }).message).toContain("Local, VPS");
    expect(() => nodeNamed([...list, { id: "c", name: "vps" }], "VPS", "a")).toThrow("more than one");
  });
  it("what only the user may do is refused, whatever its node lets by", async () => {
    for (const method of ["approve", "hold.answer", "migration.undo"]) {
      const c = await run(method, { id: "bot-1" });
      expect([c.length, c.some(([, m]) => m === method), !!c[1][2].error]).toEqual([2, false, true]);
    }
  });
  it("a comparison and a no to the advice are the user's; the plan and the advice are not (#229)", async () => {
    const goes = async (method: string, more: object) => (await run(method, { id: "bot-1", ...more })).some(([, m]) => m === method);
    expect([await goes("compare", {}), await goes("compare", { confirm: true }), await goes("advise", {}), await goes("advise", { declined: true })]).toEqual([true, false, true, false]);
  });
  it("a move goes through the user's question", async () => {
    expect((await run("move", { id: "bot-1", to: "vps" }, ""))[1][2].result).toEqual(["bot-1", "a", "b"]);
  });
});

describe("a chat that wakes itself", () => {
  const job = { id: "1a2b3c4d", cron: "*/5 * * * *", prompt: "/review", created_ms: 0, ends_ms: 604_800_000 };
  const chat = (o = {}) => at(chatBot({ pane_id: "w1:p3", session_id: "s", status: "idle", connected: true, failed: false, last_ms: 88_000, jobs: [job], ...o }, "a|w1:p3", "PR bot"));
  it("stands among the bots, active between two runs, and opens its run", () => {
    const x = chat();
    expect(noteOf([node({ bots: [x.bot] })])).toEqual({ count: 1, alarms: [] });
    expect([x.bot.name, periodOf(x.bot.trigger).replace(/^\S+ /, ""), mainAct(x), x.bot.chat?.pane]).toEqual(["PR bot", "5 min", "open", "a|w1:p3"]);
    expect(lastOf(x, 100_000)).toMatch(/12s/);
  });
  it("says when it waits for the user, runs, failed or never ran", () => {
    const line = (o: object) => lastOf(chat(o), 100_000);
    expect(new Set([line({}), line({ status: "blocked" }), line({ status: "working" }), line({ failed: true }), line({ connected: false }), line({ last_ms: null })]).size).toBe(6);
    expect(noteOf([node({ bots: [chat({ status: "blocked" }).bot] })]).alarms.map((a) => a.kind)).toEqual(["input"]);
    expect(noteOf([node({ bots: [chat({ failed: true }).bot] })]).alarms.map((a) => a.kind)).toEqual(["failed"]);
  });
  it("reads a cron line as a period only when it is one", () => {
    expect(["* * * * *", "*/2 * * * *", "7 */3 * * *", "*/7 * * * *", "0 9 * * 1-5", "0 9 * * *"].map(triggerOf)).toEqual([
      { kind: "interval", every_s: 60 }, { kind: "interval", every_s: 120 }, { kind: "interval", every_s: 10_800 }, { kind: "cron", cron: "*/7 * * * *" }, { kind: "cron", cron: "0 9 * * 1-5" }, { kind: "cron", cron: "0 9 * * *" }]);
  });
});

/** JSON as TypeScript reads it: a word is any string, and a list may be empty. */
type Loose<T> = T extends string ? string : T extends (infer U)[] ? Loose<U>[] : T extends object ? { [K in keyof T]: Loose<T[K]> } : T;

/** One of each, as the server's file has them. */
const settled = {
  hold: said["hold.list"].holds[0],
  task: said["task.list"].tasks[0],
};

describe("what a server gives (ADR 0016)", () => {
  it("has the shape of the types: the server's own test holds the same file", () => {
    // `get` says of a trial how it went, `list` only its state.
    const list: Loose<ListSays> = said.list, get: Loose<Omit<ConstructDetails, "trial">> = said.get;
    const node: Loose<NodeSays> = said.node, ledger: Loose<LedgerPage> = said["ledger.search"], tasks: Loose<BotTask>[] = said["task.list"].tasks;
    const holds: Loose<Hold>[] = said["hold.list"].holds, archive: Loose<ArchivePage> = said["archive.list"], migration: Loose<Migration> = said["migration.get"];
    expect([list.bots[0].id, get.runs?.length, node.features?.includes("life"), ledger.records.length, tasks.length, holds[0].id, archive.more, migration.version]).toEqual(["bot-18f", 1, true, 2, 1, "H-7", false, 1]);
  });
  it("the ledger's bots, copies and postmortems too", () => {
    const bots: Loose<LedgerBots> = said["ledger.bots"], copies: Loose<BackupList> = said["backup.list"], checked: Loose<Verified> = said["ledger.verify"];
    const back: Loose<Restored> = said["backup.restore"], look: Loose<Postmortem> = said.postmortem;
    expect([bots.bots[0].here, copies.copies[0].name, checked.ok, back.restored, look.state]).toEqual([true, checked.name, true, false, "none"]);
  });
  it("a bot of a new server has its life, its queue and its next step; an older one says none of it and offers none", () => {
    const b = said.list.bots[0] as Construct, w = wording.constructs;
    expect(lifeOf(b.life!.spec)).toBe(w.lifeUntil("merged and deployed"));
    expect(slotsOf(b.queue!)).toBe([w.slots(1, 3), w.queued(1), w.heldTasks(1)].join(" · "));
    expect([does(node(), "life"), does(node({ features: ["life"] }), "life"), does(node({ features: ["life"], old: true }), "life")]).toEqual([false, true, false]);
    expect(lastOf(at({ life: undefined, queue: undefined }), 100_000)).toMatch(/12s/);
  });
});

const hold = (o: Partial<Hold> = {}): Hold => ({ ...(settled.hold as Hold), bot: "bot-1", ...o });
describe("a bot with a life (#121)", () => {
  const life = (o: Partial<BotLife>): BotLife => ({ spec: { kind: "once", end: "stop" }, last_look: null, proof: null, ending: null, ended: null, ...o });
  it("an ended one says how it ended and is never simply started", () => {
    const x = at({ state: "stopped", life: life({ ending: "ended", ended: { outcome: "expired", at_ms: 40_000, reason: null, proof: null, end: "stop" } }) });
    expect(lastOf(x, 100_000)).toBe(wording.constructs.endedAs(wording.constructs.outcomes.expired, "1 min"));
    expect([mainAct(x), mainAct(at({ life: life({ ending: "draining" }) }))]).toEqual(["details", "details"]);
  });
  it("its holds and its unknown writes are told apart, though `attention` counts both", () => {
    const x = at({ attention: 3 }, { holds: [hold(), hold({ id: "H-8", state: "later" }), hold({ id: "H-9", bot: "bot-2" })] });
    expect([holdsOf(x).map((h) => h.id), unsettledOf(x), needsUser(x), mainAct(x)]).toEqual([["H-7"], 1, true, "details"]);
    const off = at({ attention: 1 }, { holds: [hold({ state: "later" })] });
    expect([unsettledOf(off), needsUser(off), mainAct(off)]).toEqual([0, false, "pause"]);
  });
  it("says when its life ends", () => {
    const w = wording.constructs, day = "2027-01-31T18:00:00Z";
    expect([lifeOf(undefined), lifeOf({ kind: "persistent", end: "stop" }), lifeOf({ kind: "once", end: "stop" })]).toEqual([null, null, w.lifeOnce]);
    expect(lifeOf({ kind: "until", id: "x", end: "stop", deadline: day })).toBe(`${w.lifeUntil("x")} · ${w.lifeBy(dateOf(day))}`);
    expect(dateOf("soon")).toBe("soon");
  });
  it("tasks: those that need the user first, then by priority; a failed one can be tried again, so it is not over", () => {
    const t = (key: string, state: BotTask["state"], o: Partial<BotTask> = {}): BotTask => ({ ...(settled.task as BotTask), key, state, ...o });
    const { open, over } = tasksSorted([t("d1", "done", { progress_ms: 1 }), t("f", "failed"), t("q", "queued"), t("q9", "queued", { priority: 9 }), t("r", "running"), t("h", "held"), t("d2", "cancelled", { progress_ms: 2 })]);
    expect([open.map((x) => x.key), over.map((x) => x.key)]).toEqual([["h", "r", "q9", "q", "f"], ["d2", "d1"]]);
  });
  it("shows a call as it would run, all of it, and any evidence as lines", () => {
    expect(callText({ tool: "Bash", call: { command: "rm -rf a\n  b", timeout: 5 } })).toBe("rm -rf a\n  b\ntimeout: 5");
    expect(callText({ tool: "mcp__mail__send", call: { to: "a@x", cc: ["b@x"] } })).toBe('to: a@x\ncc: ["b@x"]');
    expect([callText({ tool: "X", call: {} }), callText({ tool: "X", call: undefined as never })]).toEqual(["X", "X"]);
    expect(linesOf({ url: "u", none: null, list: [], n: 0, in: { a: 1 }, off: false })).toEqual(["url: u", "n: 0", "in: a: 1"]);
  });
});

describe("a command and the bot it is meant for (#106)", () => {
  it("goes out only for what the user saw", () => {
    const aim = aimAt(at({}));
    expect(strayed(aim, at({}))).toBeNull();
    expect([strayed(aim, undefined), strayed(aim, at({}, { error: "offline" })), strayed(aim, at({ version: 2 }))]).toEqual(["gone", "lost", "changed"]);
    // Every event raises the revision: no sign that it is another one.
    expect(strayed(aim, at({ revision: 9 }))).toBeNull();
    const other = at({ trigger: { kind: "live" } });
    expect([strayed(aim, other), strayed(aim, other, true)]).toEqual([null, "changed"]);
  });
  it("the same id on two nodes is two bots", () => {
    const ids = placed([node(), node({ id: "b", name: "Local" })]).map((x) => x.id);
    expect(new Set(ids).size).toBe(2);
  });
  it("a row stays with its bot when its neighbour goes or changes its group, and what was captured of it does not follow", () => {
    createRoot((dispose) => {
      const three = ["1", "2", "3"].map((id) => bot({ id, name: id }));
      const [nodes, set] = createSignal([node({ bots: three })]);
      const rows = kept(() => placed(nodes()), "id");
      const [, second, third] = rows();
      const aim = aimAt(second), seen = snapshot(second);
      set([node({ bots: [bot({ id: "2", name: "2", version: 2 }), bot({ id: "3", name: "3", state: "paused" })] })]);
      expect([rows()[0] === second, rows()[1] === third, second.bot.id, second.bot.version]).toEqual([true, true, "2", 2]);
      expect([aim.bot, aim.version, seen.bot.version, strayed(aim, second)]).toEqual(["2", 1, 1, "changed"]);
      dispose();
    });
  });
});

describe("what sets a bot to work (#222)", () => {
  const wakes = { by: "check" as const, idle_calls_per_day: 0, why: "A program looks." };
  const idle = { compared: true, n: 0, keys: [], why: "" };
  const spec = { work: { agent: {} } } as unknown as ConstructDetails["spec"];
  it("says why, what a quiet day costs and what the trial saw", () => {
    expect(wakesOf({ version: 1, spec, wakes, trial: { version: 1, state: "ok", wakes, idle } })).toEqual({ why: "A program looks.", calls: "no AI calls", trial: "a second look found nothing new" });
    const time = { ...wakes, by: "time" as const, idle_calls_per_day: 48 };
    expect(wakesOf({ version: 1, spec, wakes: time, trial: { version: 1, state: "ok", wakes: time } })).toMatchObject({ calls: "up to 48 AI calls a day", trial: null });
    expect(wakesOf({ version: 1, spec, wakes, trial: { version: 1, state: "ok", idle: { ...idle, n: 4, keys: ["a", "b", "c"] } } })!.trial).toBe("a second look found 4 to work on again: a, b, c");
    expect(wakesOf({ version: 1, spec, wakes, trial: { version: 1, state: "ok", idle: { ...idle, compared: false, why: "it did not answer" } } })!.trial).toContain("it did not answer");
  });
  it("does not promise a quiet day when the trial found work twice, but for a bot without a model", () => {
    const trial = { version: 1, state: "ok", wakes, idle: { ...idle, n: 1, keys: ["a"] } };
    expect(wakesOf({ version: 1, spec, wakes, trial })!.calls).toBe("not certain: see what its trial saw");
    const script = { work: {} } as unknown as ConstructDetails["spec"];
    expect(wakesOf({ version: 1, spec: script, wakes, trial })!.calls).toBe("no AI calls");
  });
  it("names the version when another one was tried, and says nothing of a failed trial", () => {
    const other = { version: 2, state: "ok", wakes: { ...wakes, idle_calls_per_day: 48 }, idle };
    expect(wakesOf({ version: 1, spec, wakes, trial: other })!.trial).toBe("version 2 · up to 48 AI calls a day · a second look found nothing new");
    expect(wakesOf({ version: 1, spec, wakes, trial: { ...other, state: "failed" } })!.trial).toBeNull();
  });
  it("shows none of it for an older server", () => { expect(wakesOf({ version: 1, spec, trial: { state: "ok" } })).toBeNull(); });
});

describe("a new bot (#119)", () => {
  const repo = (path: string) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8").replace(/\\?\r?\n/g, " ");
  const WISHES = ["Is the shop up?", "Tell me when acme/app#12 is deployed", "Watch the shop until Friday evening", "Answer questions in our support channel"];
  it.each(WISHES)("hands on the wish and nothing that decides: %s", (wish) => {
    const [first, rest] = newConstructText(`  ${wish} `).split("\n\n");
    expect(first).toBe(wish);
    // Whatever the wish: a rule in here would be a second one beside `construct help`.
    expect(rest).toBe(newConstructText("x").split("\n\n")[1]);
    expect(rest).not.toMatch(/once|until|deadline|persistent|interval|webhook/i);
  });
  it("leads from MAIN, a chat, the window and a refused /loop to one strategy", () => {
    const text = (path: string, from: string, to: string) => { const all = repo(path), i = all.indexOf(from); return all.slice(i, all.indexOf(to, i)); };
    const agent = "server/crates/deck-agent/src/";
    const entries = {
      main: text(`${agent}orchestra.rs`, "pub fn main_prompt", " } "), chat: text(`${agent}meter.rs`, "`deck-server construct` makes and manages bots", "Once you have"),
      loop: text(`${agent}work.rs`, "pub fn loop_problem", " } "), window: newConstructText("x"),
    };
    for (const [name, says] of Object.entries(entries)) {
      expect(says, name).toContain("construct help");
      // The strategy is on that page only: a second one beside it would be another answer.
      expect(says, name).not.toMatch(/idle_calls|matters|cursor|without the model/);
    }
    const page = readFileSync(new URL("../docs/constructs.md", import.meta.url), "utf8").replace(/\r/g, "");
    const making = page.slice(page.indexOf("## Making one"), page.indexOf("\n## bot.json"));
    expect(making).toContain("](#first-a-signal-without-the-model)");
    const strategy = making.slice(making.indexOf("### First a signal without the model"), making.indexOf("### Four examples"));
    for (const rule of ["Never invent a check", "Compare what matters", "Time is news too", "Not known is not nothing", "writes nothing outside", "idle_calls_per_day", "makes sure none was missed"]) expect(strategy).toContain(rule);
    for (const rule of ["Then the least that can do it", "`program`", "`ask`", "`limited`", "`whole`", "The program collects, the model judges", "What could not be fetched is said", "no saving"]) expect(strategy).toContain(rule);
  });
  it("sends a worker to the same text as MAIN does for a free request, and it has the four answers", () => {
    const main = repo("server/crates/deck-agent/src/orchestra.rs"), help = repo("docs/constructs.md");
    const words = "to one worker, the wish word for word; it begins with `deck-server construct help` and decides by that alone";
    expect(newConstructText("x")).toContain(words);
    expect(main).toContain(words);
    for (const life of ["no bot: one look", "`until`", "`deadline`", "`persistent`", "`once`"]) expect(help).toContain(life);
  });
});
