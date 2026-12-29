// The programs themselves against an imitation of Slack and of deck-server.
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync, rmdirSync, writeFileSync } from "node:fs";
import { createServer as http } from "node:http";
import { createServer as net } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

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
      if (method === "chat.postMessage" && s.post) { s.post(res); return; }
      const port = s.server.address()?.port; // None once the test has closed it.
      const answer = {
        "auth.test": { user_id: "BOT" },
        "apps.connections.open": { url: `ws://127.0.0.1:${port}/socket` },
        "chat.postMessage": { ts: "9.9", channel: params.channel?.replace(/^U/, "D") },
        "users.info": { user: { profile: { display_name: s.users?.[params.user] ?? "" } } },
        "files.getUploadURLExternal": { upload_url: `http://127.0.0.1:${port}/upload`, file_id: "F1" },
      }[method] ?? {};
      if (s.refuse[method]) res.setHeader("retry-after", "1");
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
  const d = { agents: [], sent: [], enabled: true, persona: { enabled: false, text: "" }, asks: [], reports: [], fail: null, looks: 0 };
  d.server = net((c) => {
    c.on("error", () => {});
    c.on("data", (line) => {
      const { id, method, params } = JSON.parse(line);
      if (method === "deck.agent.send") d.sent.push(params);
      if (method === "deck.persona.report") d.reports.push(params);
      if (method === "deck.agent.list") d.looks++;
      if (method === "deck.ask") { d.asks.push(params); d.asked?.(); }
      const error = d.fail?.[method] ?? d.refuse?.(method, params);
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
  expect(deck.sent[0].origin).toBe("slack");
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

it("a task that is refused holds up none of the others, and is given once that passes", async () => {
  const dirOf = join(dir, "state", "tasks");
  mkdirSync(dirOf);
  for (const [n, id] of ["C1-1.1", "C1-2.2"].entries()) writeFileSync(join(dirOf, `${id}.json`), JSON.stringify({ id, channel: "C1", ts: id.slice(3), thread: id.slice(3), text: "x", files: [], at: Date.now() - 1000 + n }));
  deck.agents = [MAIN];
  const first = (s) => s.text.includes("C1-1.1.json");
  deck.refuse = (method, params) => method === "deck.agent.send" && first(params) && { code: "refused", message: "not now" };
  // The first look only: what comes after it does not count.
  env.DECK_SLACK_TICK_MS = "3000";
  const bridge = run("bridge.mjs");
  await until("both were tried", () => deck.sent.length === 2);
  expect(deck.looks).toBe(1);
  expect(deck.sent.map(first)).toEqual([true, false]);
  await until("the refusal is told", () => bridge.err.includes("C1-1.1: not now"));
  deck.refuse = null;
  await until("the first one too", () => deck.sent.length === 3);
  expect(first(deck.sent[2])).toBe(true);
}, 15_000);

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

it.each(["auth.test", "apps.connections.open"])("a refusal of the key by %s ends it at the first try", async (method) => {
  slack.refuse[method] = "invalid_auth";
  const bridge = run("bridge.mjs");
  expect(await bridge.code).toBe(1);
  expect(slack.calls.filter((c) => c.method === method)).toHaveLength(1);
});

it.each([
  ["auth.test", "hangs"], ["apps.connections.open", "hangs"],
  ["auth.test", "ratelimited"], ["apps.connections.open", "ratelimited"], ["apps.connections.open", "internal_error"],
])("%s: %s is tried again after a pause, and tasks arrive then", async (method, what) => {
  env.DECK_SLACK_OPEN_MS = "500";
  if (what === "hangs") slack.silent = method;
  else slack.refuse[method] = what;
  deck.agents = [MAIN];
  const bridge = run("bridge.mjs");
  await until("the first try failed", () => /timeout|refused/.test(bridge.err));
  expect(bridge.child.exitCode).toBe(null);
  slack.silent = null;
  slack.refuse = {};
  await until("it listens", () => bridge.err.includes("listening"));
  slack.event("e1", task);
  await until("MAIN has it", () => deck.sent.length);
}, 15_000);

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
  expect(deck.asks[0]).toMatchObject({ component: "slack", origin: "slack", for: "styling" });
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

/** What the bridge says itself, and what becomes of that when Slack or the bridge fails. */
describe("the bridge's own phrases", () => {
  const ID = "C1-1.1";
  const at = (name) => join(dir, "state", "tasks", name);
  // A `.tmp` is a mark being written: it counts for nothing (store.mjs).
  const marks = (word) => readdirSync(at("")).filter((name) => name.startsWith(`${ID}.${word}`) && !name.endsWith(".tmp"));
  const kept = (name) => JSON.parse(readFileSync(at(`${ID}.${name}`), "utf8"));
  const looks = (n) => { const end = deck.looks + n; return until("more looks", () => deck.looks >= end); };
  /** The programs' clock goes on by this much; `timeouts` run faster by that factor. */
  let ahead = 0;
  const skip = (ms) => {
    ahead += ms;
    writeFileSync(join(dir, "ahead.next"), String(ahead));
    // Windows refuses while a program is just reading the old one.
    for (let tries = 0; ; tries++) {
      try { return renameSync(join(dir, "ahead.next"), join(dir, "ahead")); }
      catch (e) {
        if (tries === 400 || !["EPERM", "EACCES", "EBUSY"].includes(e.code)) throw e;
        Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 5);
      }
    }
  };
  const clock = (timeouts = 1) => {
    ahead = 0;
    skip(0);
    writeFileSync(join(dir, "clock.mjs"), `import { readFileSync } from "node:fs";
      const now = Date.now, timeout = AbortSignal.timeout;
      Date.now = () => now() + Number(readFileSync(${JSON.stringify(join(dir, "ahead"))}, "utf8"));
      AbortSignal.timeout = (ms) => timeout.call(AbortSignal, ms / ${timeouts});`);
    env.NODE_OPTIONS = `--import ${pathToFileURL(join(dir, "clock.mjs"))}`;
  };
  /** A task that is due to hear `word`, once the bridge has looked for a while. */
  const waiting = (word) => {
    mkdirSync(at(""), { recursive: true });
    writeFileSync(at(`${ID}.json`), JSON.stringify({ id: ID, channel: "C1", ts: "1.1", thread: "1.1", user: "U1", text: "x", files: [], at: Date.now() }));
    if (word !== "noMain") writeFileSync(at(`${ID}.given`), JSON.stringify({ main: "m", server: env.HERDR_SOCKET_PATH }));
    deck.agents = { noMain: [], asks: [{ ...MAIN, status: "blocked" }], silent: [{ ...MAIN, status: "idle" }] }[word];
  };
  const becomesDue = async (word) => { if (word !== "noMain") { await looks(2); skip(100_000); } };
  const busy = (res) => { res.writeHead(429, { "retry-after": "40" }); res.end(); };

  beforeEach(() => clock());

  it.each(["noMain", "asks", "silent"])("%s is said again after a refusal that passes, and then once", async (word) => {
    waiting(word);
    slack.post = busy;
    run("bridge.mjs");
    await becomesDue(word);
    await until("refused", () => marks(word).includes(`${ID}.${word}-retry`));
    expect(kept(`${word}-retry`)).toMatchObject({ attempt: 1, reason: "Slack answered 429 to chat.postMessage" });
    slack.post = null;
    // Slack asked for 40 seconds, more than the first pause.
    skip(35_000);
    await looks(3);
    expect(slack.said()).toHaveLength(1);
    skip(10_000);
    await until("said", () => marks(word).includes(`${ID}.${word}`));
    expect(kept(word)).toEqual({ ts: "9.9" });
    skip(4_000_000);
    await looks(3);
    expect(slack.said()).toHaveLength(2);
    expect(marks(word)).not.toContain(`${ID}.${word}-sending`);
    expect(deck.sent).toEqual([]);
    if (word !== "noMain") return;
    deck.agents = [MAIN];
    await until("MAIN has it", () => deck.sent.length);
    await looks(2);
    expect(deck.sent).toHaveLength(1);
  });

  it("a refusal for good is given up with its reason, over a restart too", async () => {
    waiting("silent");
    slack.refuse["chat.postMessage"] = "not_in_channel";
    const first = run("bridge.mjs");
    await becomesDue("silent");
    await until("given up", () => marks("silent").includes(`${ID}.silent-failed`));
    skip(4_000_000);
    await looks(3);
    expect(first.err.match(/C1-1\.1\.silent given up: .*the bot is not in that channel/g)).toHaveLength(1);
    first.child.kill();
    await first.code;
    run("bridge.mjs");
    await looks(2);
    await becomesDue("silent");
    await looks(3);
    expect(slack.said()).toHaveLength(1);
    expect(marks("silent")).toEqual([`${ID}.silent-failed`]);
  });

  it.each([["no answer in time", () => {}], ["a connection that breaks off", (res) => res.destroy()]])("%s: it may have arrived, so it is not said again", async (_, post) => {
    clock(40);
    waiting("silent");
    slack.post = post;
    const bridge = run("bridge.mjs");
    await becomesDue("silent");
    await until("unknown", () => marks("silent").includes(`${ID}.silent-unknown`));
    expect(kept("silent-unknown").reason).toBeTruthy();
    skip(4_000_000);
    await looks(3);
    expect(slack.said()).toHaveLength(1);
    expect(marks("silent")).toEqual([`${ID}.silent-unknown`]);
    expect(bridge.err.match(/silent may have arrived/g)).toHaveLength(1);
  });

  it("two bridges say it once, and give the task on once when MAIN comes meanwhile", async () => {
    let answer = null;
    slack.post = (res) => { answer = res; };
    waiting("noMain");
    run("bridge.mjs");
    run("bridge.mjs");
    await until("both listen", () => slack.sockets.length === 2);
    await until("one says it", () => answer);
    await looks(6);
    expect(marks("noMain")).toEqual([`${ID}.noMain-sending`]);
    deck.agents = [MAIN];
    await until("MAIN has it", () => deck.sent.length);
    answer.end(JSON.stringify({ ok: true, ts: "9.9", channel: "C1" }));
    await until("said", () => marks("noMain").includes(`${ID}.noMain`));
    await looks(4);
    expect(slack.said()).toHaveLength(1);
    expect(deck.sent).toHaveLength(1);
  });

  it.each(["noMain", "silent"])("while Slack takes its time for %s, another task still reaches MAIN", async (word) => {
    let answer = null;
    slack.post = (res) => { answer = res; };
    waiting(word);
    run("bridge.mjs");
    await until("it listens", () => slack.sockets.length);
    await becomesDue(word);
    await until("Slack has it", () => answer);
    deck.agents = [MAIN];
    slack.event("e1", { ...task, ts: "2.2" });
    await until("MAIN has the other", () => deck.sent.some(({ text }) => text.includes("C1-2.2.json")));
    expect(marks(word)).toEqual([`${ID}.${word}-sending`]);
    expect(slack.said()).toHaveLength(1);
  });

  it("a task that is given on while the phrase gets its voice has a MAIN: nothing is said", async () => {
    waiting("noMain");
    deck.persona = { enabled: true, text: "calm" };
    // By another server's bridge.
    deck.asked = () => writeFileSync(at(`${ID}.given`), JSON.stringify({ main: "m", server: "another" }));
    run("bridge.mjs");
    await until("the phrase gets its voice", () => deck.asks.length);
    await until("let go", () => !marks("noMain").includes(`${ID}.noMain-sending`));
    expect(marks("noMain")).toEqual([]);
    expect(slack.said()).toEqual([]);
  });

  it("an attempt that a crash cut off is neither a success nor repeated", async () => {
    waiting("silent");
    writeFileSync(at(`${ID}.silent-sending`), JSON.stringify({ at: 1, attempt: 1 }));
    const bridge = run("bridge.mjs");
    await becomesDue("silent");
    await looks(4);
    expect(slack.said()).toEqual([]);
    expect(marks("silent")).toEqual([`${ID}.silent-sending`]);
    expect(bridge.err.match(/C1-1\.1\.silent: unfinished attempt/g)).toHaveLength(1);
  });

  it("an answer that comes first ends it: before the next attempt, and while the phrase gets its voice", async () => {
    waiting("silent");
    slack.post = busy;
    run("bridge.mjs");
    await becomesDue("silent");
    await until("refused", () => marks("silent").includes(`${ID}.silent-retry`));
    slack.post = null;
    deck.persona = { enabled: true, text: "calm" };
    deck.asked = () => writeFileSync(at(`${ID}.answered`), "");
    skip(50_000);
    await until("the phrase gets its voice", () => deck.asks.length);
    await until("let go", () => !marks("silent").includes(`${ID}.silent-sending`));
    // The bot has not written in that thread.
    expect(readdirSync(join(dir, "bot", "threads"))).toEqual([]);
    rmSync(at(`${ID}.answered`));
    deck.asked = null;
    slack.post = busy;
    // A look may have seen the answer: then the rest is counted anew.
    await becomesDue("silent");
    await until("refused again", () => slack.said().length === 2 && !marks("silent").includes(`${ID}.silent-sending`));
    slack.post = null;
    writeFileSync(at(`${ID}.answered`), "");
    skip(4_000_000);
    await looks(3);
    expect(slack.said()).toHaveLength(2);
    expect(kept("silent-retry").attempt).toBe(2);
  });

  it("clears old tasks away at the start and every hour", async () => {
    const old = () => writeFileSync(at("C1-0.1.json"), JSON.stringify({ id: "C1-0.1", at: 1 }));
    waiting("noMain");
    old();
    run("bridge.mjs");
    await until("cleared away", () => !existsSync(at("C1-0.1.json")));
    old();
    await looks(3);
    expect(existsSync(at("C1-0.1.json"))).toBe(true);
    skip(3_600_000);
    await until("cleared away again", () => !existsSync(at("C1-0.1.json")));
    expect(existsSync(at(`${ID}.json`))).toBe(true);
  });

  it("what Slack took stays taken while the disk cannot note it", async () => {
    let answer = null;
    slack.post = (res) => { answer = res; };
    waiting("noMain");
    const bridge = run("bridge.mjs");
    await until("one says it", () => answer);
    mkdirSync(at(`${ID}.noMain`));
    answer.end(JSON.stringify({ ok: true, ts: "9.9", channel: "C1" }));
    await until("it cannot be noted", () => bridge.err.includes(`${ID}.noMain: `));
    await looks(3);
    expect(bridge.err.match(/C1-1\.1\.noMain: /g)).toHaveLength(1);
    rmdirSync(at(`${ID}.noMain`));
    await until("noted", () => existsSync(at(`${ID}.noMain`)));
    await looks(2);
    expect(kept("noMain")).toEqual({ ts: "9.9" });
    expect(slack.said()).toHaveLength(1);
  });

  it.each(["noMain", "asks", "silent"])("a mark from before counts as said: %s", async (word) => {
    waiting(word);
    // Empty or a number, as older versions left them.
    writeFileSync(at(`${ID}.${word}`), "");
    for (const more of ["json", "given"]) if (existsSync(at(`${ID}.${more}`))) writeFileSync(at(`C1-2.2.${more}`), readFileSync(at(`${ID}.${more}`), "utf8").replaceAll("1.1", "2.2"));
    writeFileSync(at(`C1-2.2.${word}`), "1766600000000");
    run("bridge.mjs");
    await becomesDue(word);
    await looks(3);
    expect(slack.said()).toEqual([]);
  });
});
