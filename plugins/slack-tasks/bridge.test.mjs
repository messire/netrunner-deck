// The programs themselves against an imitation of Slack and of deck-server.
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer as http } from "node:http";
import { createServer as net } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, beforeEach, expect, it } from "vitest";

const HERE = fileURLToPath(new URL(".", import.meta.url));
const until = async (what, look) => {
  for (const end = Date.now() + 8000; Date.now() < end;) { const v = look(); if (v) return v; await new Promise((r) => setTimeout(r, 20)); }
  throw new Error(`timed out: ${what}`);
};

let dir, slack, deck, env, running;

/** Slack: the Web API, an upload address and Socket Mode, all on one port. */
function fakeSlack() {
  const s = { calls: [], acks: [], uploads: [], sockets: [], refuse: {} };
  s.server = http((req, res) => {
    let body = "";
    req.setEncoding("utf8").on("data", (c) => (body += c)).on("end", () => {
      if (req.url === "/upload") { s.uploads.push(body); res.end("OK"); return; }
      const method = req.url.replace("/api/", "");
      if (s.silent === method) return;
      const params = Object.fromEntries(new URLSearchParams(body));
      s.calls.push({ method, params, token: req.headers.authorization });
      const port = s.server.address().port;
      const answer = {
        "auth.test": { user_id: "BOT" },
        "apps.connections.open": { url: `ws://127.0.0.1:${port}/socket` },
        "chat.postMessage": { ts: "9.9", channel: params.channel?.replace(/^U/, "D") },
        "users.info": { user: { profile: { display_name: s.users?.[params.user] ?? "" } } },
        "files.getUploadURLExternal": { upload_url: `http://127.0.0.1:${port}/upload`, file_id: "F1" },
      }[method] ?? {};
      res.end(JSON.stringify(s.refuse[method] ? { ok: false, error: s.refuse[method] } : { ok: true, ...answer }));
    });
  });
  s.server.on("upgrade", (req, socket) => {
    const accept = createHash("sha1").update(`${req.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest("base64");
    socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
    socket.on("error", () => {});
    socket.on("data", (d) => {
      // Receipts are short: one masked frame each, several may come at once.
      for (let at = 0; at + 6 <= d.length;) {
        const long = (d[at + 1] & 127) === 126;
        const size = long ? d.readUInt16BE(at + 2) : d[at + 1] & 127;
        const mask = at + (long ? 4 : 2);
        const data = d.subarray(mask + 4, mask + 4 + size).map((b, i) => b ^ d[mask + (i % 4)]);
        if ((d[at] & 15) === 1) s.acks.push(JSON.parse(Buffer.from(data).toString()).envelope_id);
        at = mask + 4 + size;
      }
    });
    s.sockets.push(socket);
    s.send(socket, { type: "hello" });
  });
  s.send = (socket, message) => {
    const data = Buffer.from(JSON.stringify(message));
    const head = data.length < 126 ? Buffer.from([0x81, data.length]) : Buffer.from([0x81, 126, data.length >> 8, data.length & 255]);
    socket.write(Buffer.concat([head, data]));
  };
  s.event = (id, event) => s.send(s.sockets.at(-1), { type: "events_api", envelope_id: id, payload: { event } });
  s.said = () => s.calls.filter((c) => c.method === "chat.postMessage").map((c) => c.params);
  return s;
}

function fakeDeck() {
  const d = { agents: [], sent: [], enabled: true, persona: { enabled: false, text: "" }, asks: [], reports: [], fail: null };
  d.server = net((c) => {
    c.on("error", () => {});
    c.on("data", (line) => {
      const { id, method, params } = JSON.parse(line);
      if (method === "deck.agent.send") d.sent.push(params);
      if (method === "deck.persona.report") d.reports.push(params);
      if (method === "deck.ask") d.asks.push(params);
      const error = d.fail?.[method];
      if (error) { c.end(`${JSON.stringify({ id, error })}\n`); return; }
      const styled = () => JSON.stringify(Object.fromEntries(Object.entries(JSON.parse(params.prompt).blocks).map(([n, b]) => [n, `${d.break ? "7" : "Indeed"}, ${b}`])));
      const result = { "deck.persona.get": { ...d.persona, state_dir: join(dir, "bot"), config_dirs: [join(dir, "config")] }, "deck.ask": method === "deck.ask" && { text: styled() }, "deck.agent.list": { agents: d.agents }, "plugin.list": { plugins: [{ plugin_id: params.plugin_id, enabled: d.enabled }] } }[method] ?? {};
      c.end(`${JSON.stringify({ id, result })}\n`);
    });
  });
  return d;
}

function run(script, args = [], input = "") {
  const child = spawn(process.execPath, [join(HERE, script), ...args], { env });
  running.push(child);
  const p = { child, out: "", err: "" };
  child.stdout.on("data", (c) => (p.out += c));
  child.stderr.on("data", (c) => (p.err += c));
  p.code = new Promise((r) => child.on("close", r));
  child.stdin.end(input);
  return p;
}

beforeEach(async () => {
  running = [];
  dir = mkdtempSync(join(tmpdir(), "deck-slack-"));
  for (const d of ["config", "state", "home"]) mkdirSync(join(dir, d));
  writeFileSync(join(dir, "config", "config.json"), JSON.stringify({ allow: ["U1"], lang: "en" }));
  slack = fakeSlack();
  deck = fakeDeck();
  await new Promise((r) => slack.server.listen(0, "127.0.0.1", r));
  const path = join(dir, "deck.sock");
  await new Promise((r) => deck.server.listen(process.platform === "win32" ? `\\\\.\\pipe\\${path}` : path, r));
  env = {
    PATH: process.env.PATH, SystemRoot: process.env.SystemRoot, HOME: join(dir, "home"), USERPROFILE: join(dir, "home"),
    HERDR_SOCKET_PATH: path, HERDR_PLUGIN_CONFIG_DIR: join(dir, "config"), HERDR_PLUGIN_STATE_DIR: join(dir, "state"),
    DECK_SLACK_API: `http://127.0.0.1:${slack.server.address().port}/api/`, DECK_SLACK_TICK_MS: "50",
    DECK_SLACK_BOT_TOKEN: "xoxb-test", DECK_SLACK_APP_TOKEN: "xapp-test",
  };
});

afterEach(async () => {
  for (const c of running) c.kill();
  for (const s of slack.sockets) s.destroy();
  slack.server.close();
  deck.server.close();
  await Promise.all(running.map((c) => c.exitCode ?? c.signalCode ?? new Promise((r) => c.on("close", r))));
  rmSync(dir, { recursive: true, force: true });
});

const task = { type: "app_mention", user: "U1", channel: "C1", ts: "1.1", text: "<@BOT> collect the report" };
const MAIN = { pane_id: "m", main: true, connected: true, status: "working", last_activity_ms: 1 };

it("a task goes to MAIN once and its answer to the thread it came from", async () => {
  deck.agents = [MAIN];
  run("bridge.mjs");
  await until("it listens", () => slack.sockets.length);
  slack.event("e1", { ...task, user: "U2", ts: "1.0" });
  slack.event("e2", task);
  slack.event("e3", task);
  await until("receipts", () => slack.acks.length === 3);
  await until("MAIN has it", () => deck.sent.length);
  await new Promise((r) => setTimeout(r, 200));
  expect(deck.sent).toHaveLength(1);
  expect(deck.sent[0].pane_id).toBe("m");
  expect(deck.sent[0].from).toBeUndefined();
  expect(deck.sent[0].text.startsWith("collect the report\n")).toBe(true);
  expect(slack.calls.find((c) => c.method === "apps.connections.open").token).toBe("Bearer xapp-test");
  expect(slack.said()).toEqual([]);

  // The command as MAIN was told it.
  const [, script, file] = /node "([^"]+)" "([^"]+)"/.exec(deck.sent[0].text);
  expect(script.endsWith("/slack-tasks/reply.mjs")).toBe(true);
  writeFileSync(join(dir, "r.txt"), "rows");
  const reply = run("reply.mjs", [file, "--file", join(dir, "r.txt")], "**Done**\n");
  expect(await reply.code).toBe(0);
  expect(slack.said()).toEqual([{ channel: "C1", thread_ts: "1.1", markdown_text: "**Done**" }]);
  expect(slack.uploads).toEqual(["rows"]);
  expect(slack.calls.at(-1).params).toMatchObject({ channel_id: "C1", thread_ts: "1.1" });
});

it("without a MAIN it says so once, keeps the task over a restart and gives it later", async () => {
  const first = run("bridge.mjs");
  await until("it listens", () => slack.sockets.length);
  slack.event("e1", task);
  await until("it says so", () => slack.said().length);
  first.child.kill();
  await first.code;
  run("bridge.mjs");
  await until("it listens again", () => slack.sockets.length > 1);
  await new Promise((r) => setTimeout(r, 200));
  expect(slack.said()).toHaveLength(1);
  deck.agents = [MAIN];
  await until("MAIN has it", () => deck.sent.length);
});

it("two servers of one machine give a task on once", async () => {
  deck.agents = [MAIN];
  run("bridge.mjs");
  run("bridge.mjs");
  await until("both listen", () => slack.sockets.length === 2);
  // Slack may send the same one again to the other connection.
  for (const [i, socket] of slack.sockets.entries()) slack.send(socket, { type: "events_api", envelope_id: `e${i}`, payload: { event: task } });
  await until("MAIN has it", () => deck.sent.length);
  await new Promise((r) => setTimeout(r, 300));
  expect(deck.sent).toHaveLength(1);
});

it("connects again when Slack asks for it", async () => {
  run("bridge.mjs");
  await until("it listens", () => slack.sockets.length);
  await new Promise((r) => setTimeout(r, 100));
  slack.send(slack.sockets[0], { type: "disconnect", reason: "refresh_requested" });
  await until("a second connection", () => slack.sockets.length > 1);
});

it("a key revoked while it listens ends it too", async () => {
  const bridge = run("bridge.mjs");
  await until("it listens", () => bridge.err.includes("listening"));
  slack.refuse["apps.connections.open"] = "token_revoked";
  slack.sockets[0].destroy();
  expect(await bridge.code).toBe(1);
  expect(bridge.err.trim()).toMatch(/key was revoked: ask the user to renew it in KEY VAULT$/);
});

it("speaks once for a task that all left without an answer, over a restart too", async () => {
  // Given long ago; a second task shows that looks go on.
  const dirOf = join(dir, "state", "tasks");
  mkdirSync(dirOf);
  writeFileSync(join(dirOf, "C1-1.1.json"), JSON.stringify({ id: "C1-1.1", channel: "C1", ts: "1.1", thread: "1.1", text: "x", files: [], at: Date.now() }));
  writeFileSync(join(dirOf, "C1-1.1.silent"), "");
  deck.agents = [MAIN];
  run("bridge.mjs");
  await until("it listens", () => slack.sockets.length);
  slack.event("e1", { ...task, ts: "2.2" });
  await until("MAIN has the other", () => deck.sent.length);
  expect(deck.sent).toHaveLength(1);
  expect(deck.sent[0].text).toContain("C1-2.2.json");
  expect(slack.said()).toEqual([]);
});

it("ends when deck-server is gone", async () => {
  const bridge = run("bridge.mjs");
  await until("it listens", () => slack.sockets.length);
  deck.server.close();
  expect(await bridge.code).toBe(1);
  expect(bridge.err).toContain("deck-server is gone");
});

it("without the keys it says which one is missing", async () => {
  delete env.DECK_SLACK_APP_TOKEN;
  const bridge = run("bridge.mjs");
  expect(await bridge.code).not.toBe(0);
  expect(bridge.err.trim()).toMatch(/DECK_SLACK_APP_TOKEN is not in this machine's KEY VAULT$/);
});

it("a key that Slack refuses ends it, so that CYBERWARE shows it", async () => {
  slack.refuse["apps.connections.open"] = "invalid_auth";
  const bridge = run("bridge.mjs");
  expect(await bridge.code).toBe(1);
  expect(bridge.err.trim()).toMatch(/ask the user to renew it in KEY VAULT$/);
});

it("sends as the bot only while that is switched on, and never hides a failure", async () => {
  const send = "../slack-send/send.mjs";
  // The key from KEY VAULT's own file.
  delete env.DECK_SLACK_BOT_TOKEN;
  mkdirSync(join(dir, "home", ".claude"));
  writeFileSync(join(dir, "home", ".claude", ".env"), 'export DECK_SLACK_BOT_TOKEN="xoxb-vault"\n');
  const on = run(send, ["--channel", "C1", "--thread", "5.5"], "hello");
  expect(await on.code).toBe(0);
  expect(slack.said()).toEqual([{ channel: "C1", thread_ts: "5.5", markdown_text: "hello" }]);
  expect(slack.calls.at(-1).token).toBe("Bearer xoxb-vault");

  // A file alone to a person: their direct chat has to be opened first.
  const file = join(dir, "report.txt");
  writeFileSync(file, "42");
  expect(await run(send, ["--channel", "U7", "--file", file]).code).toBe(0);
  expect(slack.said().at(-1)).toEqual({ channel: "U7", markdown_text: "report.txt" });
  expect(slack.calls.at(-1)).toMatchObject({ method: "files.completeUploadExternal", params: { channel_id: "D7" } });
  expect(await run(send, ["--channel", "C1", "--file", file]).code).toBe(0);
  expect(slack.said()).toHaveLength(2);

  slack.refuse["chat.postMessage"] = "not_in_channel";
  const refused = run(send, ["--channel", "C2"], "hello");
  expect(await refused.code).toBe(1);
  expect(refused.err).toContain("ask the user to invite it");

  deck.enabled = false;
  const before = slack.calls.length;
  const off = run(send, ["--channel", "C1"], "hello");
  expect(await off.code).toBe(1);
  expect(off.err).toContain("switched off");
  expect(slack.calls).toHaveLength(before);
});

it("sends in the channels the user listed only, an answer to a task anywhere", async () => {
  writeFileSync(join(dir, "config", "config.json"), JSON.stringify({ allow: ["U1"], channels: ["C1"] }));
  expect(await run("../slack-send/send.mjs", ["--channel", "C1"], "hello").code).toBe(0);
  for (const args of [["--channel", "C2"], ["--channel", "C2", "--react", "eyes", "--ts", "1.1"]]) {
    const other = run("../slack-send/send.mjs", args, "hello");
    expect(await other.code).toBe(1);
    expect(other.err).toContain("nothing was sent: the user lets the bot write in C1 only");
  }
  writeFileSync(join(dir, "t.json"), JSON.stringify({ id: "x", channel: "C3", ts: "1.1", thread: "1.1", text: "x", files: [], at: 1 }));
  expect(await run("reply.mjs", [join(dir, "t.json")], "done").code).toBe(0);
  expect(slack.said().map((m) => m.channel)).toEqual(["C1", "C3"]);
  // What the server cannot tell now holds no message back.
  deck.fail = { "deck.persona.get": { code: "internal", message: "personas.json: unreadable" } };
  expect(await run("../slack-send/send.mjs", ["--channel", "C1"], "again").code).toBe(0);
});

it("the persona is in every message of the bot while it is on, from the next one after a change", async () => {
  const send = async (...args) => { const p = run("../slack-send/send.mjs", ["--channel", "C1", ...args.slice(1)], args[0]); expect(await p.code).toBe(0); return [slack.said().at(-1).markdown_text, p.out]; };
  const PLAIN = "The report for `main` is ready.";
  // Off, or on without a text: nothing is asked.
  expect((await send(PLAIN))[0]).toBe(PLAIN);
  deck.persona = { enabled: true, text: " \n" };
  expect((await send(PLAIN))[0]).toBe(PLAIN);
  expect(deck.asks).toEqual([]);

  deck.persona = { enabled: true, text: "calm" };
  expect((await send(PLAIN))[0]).toBe(`Indeed, ${PLAIN}`);
  expect(deck.asks[0].within_ms).toBeGreaterThan(3500);
  expect(deck.asks[0].within_ms).toBeLessThanOrEqual(5000);
  expect(deck.asks[0].system).toContain("calm");
  expect(deck.reports.at(-1).error).toBeUndefined();
  deck.persona = { enabled: true, text: "loud" };
  await send(PLAIN);
  expect(deck.asks[1].system).toContain("loud");
  expect(deck.asks[1].system).not.toContain("calm");
  expect((await send(PLAIN, "--verbatim"))[0]).toBe(PLAIN);
  expect(deck.asks).toHaveLength(2);
  await send(PLAIN, "--rules", "no jokes");
  expect(JSON.parse(deck.asks[2].prompt).rules).toBe("no jokes");

  // A part that was changed too much stays plain, and that is told.
  deck.break = true;
  const [kept, told] = await send("The report has 3 rows.");
  expect(kept).toBe("The report has 3 rows.");
  expect(told).toContain("without the bot's persona: in 1 of its parts, a number changed");
  expect(deck.reports.at(-1).error).toContain("a number changed");
  deck.break = false;

  // Its failure is told, and never holds the message back.
  deck.fail = { "deck.ask": { code: "timeout", message: "no answer within 5 seconds" } };
  const [text, out] = await send(PLAIN);
  expect(text).toBe(PLAIN);
  expect(out).toContain("sent without the bot's persona: no answer within 5 seconds");
  expect(deck.reports.at(-1).error).toBe("no answer within 5 seconds");
  // A deck-server that has no personas yet.
  deck.fail = { "deck.persona.get": { code: "invalid_request", message: "invalid request: unknown variant `deck.persona.get`" } };
  expect(await send(PLAIN)).toEqual([PLAIN, "sent as the bot (ts 9.9)\n"]);

  deck.fail = null;
  deck.persona = { enabled: false, text: "loud" };
  const asked = deck.asks.length;
  expect((await send(PLAIN))[0]).toBe(PLAIN);
  expect(deck.asks).toHaveLength(asked);
});

it("the bridge's own phrases and an answer have it, the task given to MAIN does not", async () => {
  deck.persona = { enabled: true, text: "a very secret manner" };
  run("bridge.mjs");
  await until("it listens", () => slack.sockets.length);
  slack.event("e1", task);
  await until("it says so", () => slack.said().length);
  slack.event("e2", { ...task, ts: "2.2" });
  await until("it says so again", () => slack.said().length === 2);
  expect(JSON.parse(deck.asks[0].prompt).context).toMatchObject({ isOwnerRecipient: true, isAutomatedMessage: true, isDelegatedMessage: false });
  for (const { markdown_text } of slack.said()) expect(markdown_text).toMatch(/^Indeed, No MAIN is open/);
  // The phrase is asked for once.
  expect(deck.asks).toHaveLength(1);

  deck.agents = [MAIN];
  await until("MAIN has both", () => deck.sent.length === 2);
  for (const { text } of deck.sent) {
    expect(text.startsWith("collect the report\n")).toBe(true);
    expect(text).toContain("--verbatim");
    expect(text).not.toContain("secret manner");
  }
  const [, , file] = /node "([^"]+)" "([^"]+)"/.exec(deck.sent[0].text);
  const reply = run("reply.mjs", [file], "The rows are in.");
  expect(await reply.code).toBe(0);
  expect(slack.said().at(-1)).toEqual({ channel: "C1", thread_ts: "1.1", markdown_text: "Indeed, The rows are in." });
  expect(JSON.parse(deck.asks.at(-1).prompt).context).toMatchObject({ isOwnerRecipient: true, isFirstBotMessageInThread: false, isAutomatedMessage: false, isDelegatedMessage: true });
});

it("the persona gets the facts of each message, and only those that are known", async () => {
  const context = () => JSON.parse(deck.asks.at(-1).prompt).context;
  const send = async (...args) => { const p = run("../slack-send/send.mjs", args, "The report is ready."); expect(await p.code).toBe(0); };
  const now = () => `${Date.now() / 1000 + 1}`;
  deck.persona = { enabled: true, text: "calm" };
  writeFileSync(join(dir, "config", "config.json"), JSON.stringify({ allow: ["U1", "U2"], owner: "U1", names: { U1: "Ann" } }));
  slack.users = { U2: "Bob\n<!here>" };

  // To its owner's direct chat, then the same chat by its own id.
  await send("--channel", "U1", "--why", "delegated");
  const direct = { ownerDisplayName: "Ann", recipientDisplayName: "Ann", isOwnerRecipient: true, isDirectMessage: true, isFirstBotMessageInThread: null, isAutomatedMessage: false, isDelegatedMessage: true, isTopLevelMessage: true };
  expect(context()).toEqual(direct);
  await send("--channel", "D1");
  expect(context()).toEqual({ ...direct, isAutomatedMessage: null, isDelegatedMessage: null });
  // No id reaches the model.
  expect(deck.asks.at(-1).prompt).not.toMatch(/U1|D1/);

  // A channel: who it is for only when that is said.
  await send("--channel", "C1", "--why", "automatic");
  expect(context()).toEqual({ ownerDisplayName: "Ann", recipientDisplayName: null, isOwnerRecipient: null, isDirectMessage: false, isFirstBotMessageInThread: null, isAutomatedMessage: true, isDelegatedMessage: false, isTopLevelMessage: true });
  await send("--channel", "C1", "--thread", now(), "--to", "U2");
  expect(context()).toMatchObject({ recipientDisplayName: "Bob !here", isOwnerRecipient: false, isFirstBotMessageInThread: true, isTopLevelMessage: false });
  await send("--channel", "C1", "--to", "U2");
  expect(slack.calls.filter((c) => c.method === "users.info")).toHaveLength(1);
  // Under its own message it is not the first; of a thread older than what it remembers it does not know.
  await send("--channel", "C1", "--thread", "9.9");
  expect(context().isFirstBotMessageInThread).toBe(false);
  await send("--channel", "C1", "--thread", "5.5");
  expect(context().isFirstBotMessageInThread).toBe(null);

  // Without the right to read names, and without an owner in the settings.
  writeFileSync(join(dir, "config", "config.json"), JSON.stringify({ allow: ["U1", "U2"] }));
  slack.refuse["users.info"] = "missing_scope";
  await send("--channel", "U3");
  await send("--channel", "U3");
  expect(context()).toMatchObject({ ownerDisplayName: null, recipientDisplayName: null, isOwnerRecipient: null });
  expect(slack.calls.filter((c) => c.method === "users.info")).toHaveLength(2);
  expect(await run("../slack-send/send.mjs", ["--channel", "C1", "--why", "perhaps"], "x").code).toBe(1);

  // A name that does not come holds up neither the message nor the command.
  slack.silent = "users.info";
  const began = Date.now();
  await send("--channel", "U4");
  expect(context().recipientDisplayName).toBe(null);
  expect(Date.now() - began).toBeLessThan(4000);
  // Its time comes out of the one wait there is, not on top of it.
  expect(deck.asks.at(-1).within_ms).toBeLessThanOrEqual(4001);
});

it("of messages at the same moment one is the first in the thread, and one that failed does not count", async () => {
  deck.persona = { enabled: true, text: "calm" };
  const thread = `${Date.now() / 1000 + 5}`;
  const send = () => run("../slack-send/send.mjs", ["--channel", "C1", "--thread", thread], "The report is ready.").code;
  slack.refuse["chat.postMessage"] = "not_in_channel";
  expect(await send()).toBe(1);
  delete slack.refuse["chat.postMessage"];
  deck.asks.length = 0;
  expect(await Promise.all([send(), send(), send(), send()])).toEqual([0, 0, 0, 0]);
  expect(deck.asks.map((q) => JSON.parse(q.prompt).context.isFirstBotMessageInThread).sort()).toEqual([false, false, false, true]);
  // Written while the persona was off: it counts all the same.
  const other = `${Date.now() / 1000 + 6}`;
  deck.persona = { enabled: false, text: "calm" };
  await run("../slack-send/send.mjs", ["--channel", "C1", "--thread", other], "One is done.").code;
  deck.persona = { enabled: true, text: "calm" };
  await run("../slack-send/send.mjs", ["--channel", "C1", "--thread", other], "Two are done.").code;
  expect(JSON.parse(deck.asks.at(-1).prompt).context.isFirstBotMessageInThread).toBe(false);
});

it("the preview shows the styled text with a persona that is not saved, and sends nothing", async () => {
  const p = run("../slack-common/preview.mjs", [], JSON.stringify({ text: "calm", message: "All of it is done." }));
  expect(await p.code).toBe(0);
  expect(JSON.parse(p.out)).toMatchObject({ text: "Indeed, All of it is done.", why: null, left: [], ms: expect.any(Number) });
  writeFileSync(join(dir, "config", "config.json"), JSON.stringify({ allow: ["U1"], names: { U1: "Ann", U2: "Bob" } }));
  const known = {
    owner: ["Ann", true, true, null, null, null, true], colleague: ["Bob", false, true, null, null, null, true],
    first: ["Bob", false, false, true, null, null, false], reply: ["Bob", false, false, false, null, null, false],
    automatic: [null, null, false, null, true, false, true], delegated: ["Bob", false, true, null, false, true, true],
  };
  for (const [scene, facts] of Object.entries(known)) {
    const shown = run("../slack-common/preview.mjs", [], JSON.stringify({ text: "calm", message: "All of it is done.", scene }));
    expect(await shown.code).toBe(0);
    expect([scene, ...Object.values(JSON.parse(shown.out).context)]).toEqual([scene, "Ann", ...facts]);
  }
  expect(slack.said()).toEqual([]);
});

it("the module names the connector's tools that write as the user, not a draft or reading", () => {
  const manifest = readFileSync(join(HERE, "../slack-send/herdr-plugin.toml"), "utf8");
  const tools = new RegExp(`^(?:${/^tools = "\(\?i\)(.*)"$/m.exec(manifest)[1]})$`, "i");
  const named = (tool) => tools.test(`mcp__claude_ai_Slack__slack_${tool}`);
  for (const tool of ["send_message", "schedule_message", "add_reaction", "complete_file_upload"]) expect(named(tool)).toBe(true);
  for (const tool of ["send_message_draft", "read_thread", "search_public", "get_file_upload_url"]) expect(named(tool)).toBe(false);
});
