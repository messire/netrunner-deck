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
      const params = Object.fromEntries(new URLSearchParams(body));
      s.calls.push({ method, params, token: req.headers.authorization });
      const port = s.server.address().port;
      const answer = {
        "auth.test": { user_id: "BOT" },
        "apps.connections.open": { url: `ws://127.0.0.1:${port}/socket` },
        "chat.postMessage": { ts: "9.9", channel: params.channel?.replace(/^U/, "D") },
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
      const styled = () => JSON.stringify(Object.fromEntries(Object.entries(JSON.parse(params.prompt).blocks).map(([n, b]) => [n, `Indeed, ${b}`])));
      const result = { "deck.persona.get": d.persona, "deck.ask": method === "deck.ask" && { text: styled() }, "deck.agent.list": { agents: d.agents }, "plugin.list": { plugins: [{ plugin_id: params.plugin_id, enabled: d.enabled }] } }[method] ?? {};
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
  expect(deck.asks[0]).toMatchObject({ within_ms: 5000 });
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
});

it("the preview shows the styled text with a persona that is not saved, and sends nothing", async () => {
  const p = run("../slack-common/preview.mjs", [], JSON.stringify({ text: "calm", message: "All of it is done." }));
  expect(await p.code).toBe(0);
  expect(JSON.parse(p.out)).toMatchObject({ text: "Indeed, All of it is done.", why: null, left: [], ms: expect.any(Number) });
  expect(slack.calls).toEqual([]);
});

it("the module names the connector's tools that write as the user, not a draft or reading", () => {
  const manifest = readFileSync(join(HERE, "../slack-send/herdr-plugin.toml"), "utf8");
  const tools = new RegExp(`^(?:${/^tools = "\(\?i\)(.*)"$/m.exec(manifest)[1]})$`, "i");
  const named = (tool) => tools.test(`mcp__claude_ai_Slack__slack_${tool}`);
  for (const tool of ["send_message", "schedule_message", "add_reaction", "complete_file_upload"]) expect(named(tool)).toBe(true);
  for (const tool of ["send_message_draft", "read_thread", "search_public", "get_file_upload_url"]) expect(named(tool)).toBe(false);
});
