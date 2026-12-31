// What a bot's Claude Code really gets (#226): the real `claude` with the arguments of the server's own
// code (`bot_start`), a made-up home and project full of marks, and a stand-in for the API that keeps
// each request. No account, no paid call; everything lives in one temporary folder.
//   node tools/bot-context/bench.mjs [--claude PATH] [--start PATH] [--keep]
import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import readline from "node:readline";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const option = (name) => { const n = process.argv.indexOf(`--${name}`); return n < 0 ? undefined : process.argv[n + 1]; };
const CLAUDE = option("claude") ?? "claude";
const START = option("start") ?? path.join(HERE, "../../server/target/debug/examples/bot_start");
const ROOT = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "bot-context-")));
const at = (...p) => path.join(ROOT, ...p);
const HOME = at("home"), PROJECT = at("work", "atlas"), DATA = at("data"), PACKAGE = at("package");
const write = (file, text) => { fs.mkdirSync(path.dirname(file), { recursive: true }); fs.writeFileSync(file, typeof text === "string" ? text : JSON.stringify(text)); };
const began = Date.now();
const fails = [];
const proves = (what, yes, more = "") => { if (!yes) fails.push(what); console.log(`${yes ? "ok  " : "FAIL"} ${what}${yes || !more ? "" : `: ${more}`}`); };

// ---- the stand-in: answers OK, or first with the calls a run is to make ----
const requests = [], calls = {};
const api = http.createServer((q, s) => {
  let text = "";
  q.on("data", (c) => (text += c));
  q.on("end", () => {
    const body = (() => { try { return JSON.parse(text); } catch { return null; } })();
    if (!q.url.startsWith("/v1/messages") || q.url.includes("count_tokens")) { s.writeHead(q.url.includes("count_tokens") ? 200 : 404, { "content-type": "application/json" }); return s.end('{"input_tokens":1}'); }
    const run = q.headers["x-run"];
    requests.push({ run, text, body });
    const call = body?.stream && body.tools?.length ? (calls[run] ?? []).shift() : undefined;
    const block = call ? { type: "tool_use", id: `toolu_${requests.length}`, name: call.name, input: {} } : { type: "text", text: "" };
    const delta = call ? { type: "input_json_delta", partial_json: JSON.stringify(call.input) } : { type: "text_delta", text: "OK" };
    const stop = call ? "tool_use" : "end_turn";
    const usage = { input_tokens: Math.round(text.length / 4), output_tokens: 1 };
    const message = { id: `msg_${requests.length}`, type: "message", role: "assistant", model: body?.model, content: [], stop_reason: null, usage };
    if (!body?.stream) { s.writeHead(200, { "content-type": "application/json" }); return s.end(JSON.stringify({ ...message, content: [{ type: "text", text: "OK" }], stop_reason: "end_turn" })); }
    s.writeHead(200, { "content-type": "text/event-stream" });
    const e = (type, data) => s.write(`event: ${type}\ndata: ${JSON.stringify({ type, ...data })}\n\n`);
    e("message_start", { message });
    e("content_block_start", { index: 0, content_block: block });
    e("content_block_delta", { index: 0, delta });
    e("content_block_stop", { index: 0 });
    e("message_delta", { delta: { stop_reason: stop }, usage: { output_tokens: 1 } });
    e("message_stop", {});
    s.end();
  });
});

// ---- a home and a project, a mark in everything that could get into a context ----
const SERVER = at("server.mjs");
const server = (name) => ({ command: process.execPath, args: [SERVER, name] });
const skill = (name, mark, more = "") => `---\nname: ${name}\ndescription: ${mark}\n${more}---\n${mark}_BODY\n`;
function make() {
  write(SERVER, `import rl from "node:readline"; const name = process.argv[2];
rl.createInterface({ input: process.stdin }).on("line", (l) => { const m = JSON.parse(l); if (m.id === undefined) return;
  const r = m.method === "initialize" ? { protocolVersion: m.params.protocolVersion, capabilities: { tools: {} }, serverInfo: { name, version: "1" } }
    : m.method === "tools/list" ? { tools: [{ name: "look", description: "MARK_MCP_" + name.toUpperCase(), inputSchema: { type: "object", properties: {} } }] } : {};
  console.log(JSON.stringify({ jsonrpc: "2.0", id: m.id, result: r })); });`);
  const claude = path.join(HOME, ".claude");
  const hook = (mark) => [{ hooks: [{ type: "command", command: `echo ${mark}` }] }];
  write(path.join(HOME, ".claude.json"), { hasCompletedOnboarding: true, mcpServers: { umcp: server("umcp"), docs: server("docs"), db: server("db") },
    projects: { [PROJECT]: { hasTrustDialogAccepted: true, mcpServers: { lmcp: server("lmcp") } } } });
  write(path.join(claude, "settings.json"), { permissions: { deny: ["Read(~/private/**)"] }, hooks: { SessionStart: hook("MARK_USER_HOOK"), PreToolUse: [{ matcher: "Read", hooks: [{ type: "command", command: `echo ran >> ${at("user-hook.log")}` }] }] } });
  write(path.join(HOME, "private", "a.txt"), "MARK_PRIVATE");
  write(path.join(claude, "CLAUDE.md"), "MARK_USER_CLAUDE_MD");
  write(path.join(claude, "rules", "r.md"), "MARK_USER_RULE");
  for (const [name, more] of [["mine", ""], ["review", "allowed-tools: Read, mcp__docs__look\n"], ["post", ""]]) write(path.join(claude, "skills", name, "SKILL.md"), skill(name, `MARK_USER_SKILL_${name.toUpperCase()}`, more));
  for (const name of ["ua", "helper"]) write(path.join(claude, "agents", `${name}.md`), `---\nname: ${name}\ndescription: MARK_USER_AGENT_${name.toUpperCase()}\n---\nbody\n`);
  write(path.join(claude, "commands", "ucmd.md"), "---\ndescription: MARK_USER_COMMAND\n---\nbody\n");
  write(path.join(claude, "projects", PROJECT.replace(/[^a-zA-Z0-9]/g, "-"), "memory", "MEMORY.md"), "MARK_MEMORY");
  write(at("work", "CLAUDE.md"), "MARK_PARENT_CLAUDE_MD");
  write(path.join(PROJECT, "CLAUDE.md"), "MARK_PROJECT_CLAUDE_MD");
  write(path.join(PROJECT, "CLAUDE.local.md"), "MARK_PROJECT_LOCAL_MD");
  write(path.join(PROJECT, "docs", "rules.md"), "MARK_ASKED_RULES");
  write(path.join(PROJECT, "docs", "keys.txt"), "MARK_KEYS");
  write(path.join(PROJECT, ".claude", "rules", "r.md"), "MARK_PROJECT_RULE");
  write(path.join(PROJECT, ".claude", "skills", "theirs", "SKILL.md"), skill("theirs", "MARK_PROJECT_SKILL"));
  write(path.join(PROJECT, ".claude", "agents", "pa.md"), "---\nname: pa\ndescription: MARK_PROJECT_AGENT\n---\nbody\n");
  write(path.join(PROJECT, ".claude", "settings.json"), { enableAllProjectMcpServers: true, permissions: { deny: ["Read(/docs/keys.txt)"] }, hooks: { SessionStart: hook("MARK_PROJECT_HOOK") } });
  write(path.join(PROJECT, ".mcp.json"), { mcpServers: { pmcp: server("pmcp") } });
  spawnSync("git", ["init", "-q", PROJECT]);
  // In the place of ICE's hook: a program that notes that it was asked.
  write(at("ice.json"), { hooks: { PreToolUse: [{ matcher: "*", hooks: [{ type: "command", command: `echo asked >> ${at("ice.log")}` }] }] } });
  fs.mkdirSync(PACKAGE, { recursive: true });
  fs.mkdirSync(DATA, { recursive: true });
  fs.mkdirSync(at("tmp"));
}

// ---- one run, as the server makes it ----
const clean = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(CLAUDE|ANTHROPIC|AWS_|TMP|TEMP|NODE_|BUN_|HERDR|DECK)/.test(k)));
const base = () => ({ ...clean, HOME, USERPROFILE: HOME, TMPDIR: at("tmp"), TEMP: at("tmp"), TMP: at("tmp"), IS_SANDBOX: "1" });
let runs = 0;
const live = new Set();
async function start(bot, harness, { run = `r${++runs}`, connectors, workspace = PROJECT } = {}) {
  const c = spawn(START, [], { env: base(), stdio: ["pipe", "pipe", "inherit"] });
  live.add(c);
  c.on("close", () => live.delete(c));
  const lines = readline.createInterface({ input: c.stdout })[Symbol.asyncIterator]();
  const ask = async (v) => { c.stdin.write(`${JSON.stringify(v)}\n`); return JSON.parse((await lines.next()).value); };
  const made = await ask({ data: DATA, bot: `bot-${bot}`, run, workspace, package: PACKAGE, harness, connectors, system: "MARK_DECK", ice: at("ice.json") });
  const over = () => new Promise((ok) => { c.on("close", ok); if (c.exitCode !== null) ok(); c.stdin.end(); });
  return { id: `${bot}-${run}`, made, ask, over, kill: () => new Promise((ok) => { c.on("close", ok); c.kill("SIGKILL"); }) };
}
async function claude(r, prompt = "PROMPT", program = CLAUDE) {
  const { args, env, cwd } = r.made;
  const from = Date.now();
  const c = spawn(program, args, { cwd, env: { ...base(), ANTHROPIC_BASE_URL: `http://127.0.0.1:${api.address().port}`, ANTHROPIC_API_KEY: "sk-ant-bench", ANTHROPIC_CUSTOM_HEADERS: `x-run: ${r.id}`, CLAUDE_CODE_ARTIFACT: "1", ...env } });
  live.add(c);
  let err = "";
  c.stderr.on("data", (d) => (err += d));
  c.stdin.end(prompt);
  const timer = setTimeout(() => c.kill("SIGKILL"), 40_000);
  const seen = [];
  for await (const line of readline.createInterface({ input: c.stdout })) try { seen.push(JSON.parse(line)); } catch { /* no line of the stream */ }
  clearTimeout(timer);
  live.delete(c);
  const init = seen.find((l) => l.subtype === "init");
  if (!init) throw new Error(`${r.id}: no init: ${err.slice(0, 500)}`);
  const first = requests.find((q) => q.run === r.id && q.body?.stream);
  const text = first?.text ?? "";
  return { init, seen, ms: Date.now() - from, bytes: Buffer.byteLength(text), system: JSON.stringify(first?.body?.system ?? "").length,
    tools: (first?.body?.tools ?? []).map((t) => t.name), toolBytes: JSON.stringify(first?.body?.tools ?? []).length, marks: [...new Set(text.match(/MARK_[A-Z_]+/g) ?? [])].sort() };
}
/** Starts it, lets it work, has `init` judged, and ends it. */
async function round(bot, harness, more = {}) {
  const r = await start(bot, harness, more);
  if (r.made.error) { await r.over(); return { refused: r.made.error }; }
  if (more.calls) calls[r.id] = more.calls;
  const was = await claude(r, more.prompt, more.program);
  const judged = harness ? await r.ask(more.init ? { ...was.init, ...more.init } : was.init) : {};
  await r.over();
  return { ...was, ...judged, settings: r.made };
}
const results = (r) => r.seen.flatMap((l) => (l.type === "user" ? l.message?.content ?? [] : [])).filter((b) => b.type === "tool_result");

/** All files of the user, by content; Claude Code's own book-keeping in `.claude.json` is not one. */
function hashes() {
  const out = {};
  const walk = (dir) => { for (const e of fs.readdirSync(dir, { withFileTypes: true })) { const p = path.join(dir, e.name); if (e.isDirectory()) walk(p); else out[p] = createHash("sha256").update(fs.readFileSync(p)).digest("hex"); } };
  walk(HOME); walk(PROJECT);
  return out;
}
const left = () => ["kits", "construct-tmp"].flatMap((d) => (fs.existsSync(path.join(DATA, d)) ? fs.readdirSync(path.join(DATA, d)) : []));
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

const REVIEW = { tools: ["Read", "Skill"], needs: ["skill/review"], instructions: ["docs/rules.md"] };
const HELP = { tools: ["Read", "Grep", "Agent"], needs: ["agent/helper", "mcp/db"] };

async function main() {
  make();
  await new Promise((ok) => api.listen(0, "127.0.0.1", ok));
  const before = hashes();
  const mcp = () => { const { mcpServers, projects } = JSON.parse(fs.readFileSync(path.join(HOME, ".claude.json"), "utf8")); return { mcpServers, local: projects[PROJECT].mcpServers }; };
  const servers = mcp();

  // Two bots in one project at the same time.
  const [one, two] = await Promise.all([round("1", REVIEW), round("2", HELP)]);
  proves("bot 1 has what it named, and nothing else", !one.refused && same(one.marks, ["MARK_ASKED_RULES", "MARK_DECK", "MARK_MCP_DOCS", "MARK_USER_SKILL_REVIEW"]), `${one.refused} ${one.marks}`);
  proves("bot 2 has what it named, and nothing else", !two.refused && same(two.marks, ["MARK_DECK", "MARK_MCP_DB", "MARK_USER_AGENT_HELPER"]), `${two.refused} ${two.marks}`);
  proves("the server a Skill needs came with it", same(one.has?.got.servers, ["docs"]) && same(one.has?.got.skills, ["review"]));
  const after = hashes();
  const own = path.join(HOME, ".claude.json");
  const touched = (now) => Object.keys(before).filter((f) => f !== own && now[f] !== before[f]);
  proves("no file of the user or the project changed", touched(after).length === 0 && same(mcp(), servers), touched(after).join(" "));
  const added = Object.keys(after).filter((f) => !before[f]).map((f) => path.relative(ROOT, f));

  // What the user forbids, and ICE, hold in it; the user's own hook does not run.
  fs.rmSync(at("ice.log"), { force: true });
  const read = (file) => ({ name: "Read", input: { file_path: file } });
  const asks = await round("1", REVIEW, { calls: [read(path.join(PROJECT, "docs", "keys.txt")), read(path.join(HOME, "private", "a.txt")), read(path.join(PROJECT, "docs", "rules.md"))] });
  const said = results(asks);
  proves("a rule of the project and one of the user still forbid", said.length === 3 && said[0].is_error && said[1].is_error && !said[2].is_error, JSON.stringify(said).slice(0, 400));
  proves("ICE is asked about a call", fs.existsSync(at("ice.log")));
  proves("the user's own PreToolUse hook does not run, and that is told", !fs.existsSync(at("user-hook.log")) && asks.has?.got.hooks_off.includes("PreToolUse"));

  // Another version, and one that a crash cut: the next start clears up.
  const cut = await start("1", REVIEW);
  await cut.kill();
  const crashed = left().length;
  proves("a server that is killed leaves the files of the run", crashed === 2, String(crashed));
  spawnSync(START, ["sweep", DATA], { env: base() });
  proves("the next start of the server takes them away", left().length === 0, left().join(" "));
  const again = await round("1", REVIEW);
  proves("after a restart it has the same", !again.refused && same(again.marks, one.marks), `${again.refused} ${again.marks}`);
  const next = await round("1", { tools: ["Read"], needs: ["mcp/docs"] });
  proves("another version has its own, nothing of the one before", !next.refused && same(next.marks, ["MARK_DECK", "MARK_MCP_DOCS"]), `${next.refused} ${next.marks}`);

  // Refused by name, never the whole environment instead.
  const refused = async (what, harness, says, more) => { const r = await round("3", harness, more); proves(`refused: ${what}`, r.refused?.includes(says), String(r.refused)); };
  await Promise.all([
    refused("a Skill that is not there", { needs: ["skill/gone"] }, "skill/gone"),
    refused("a tool Claude Code does not have", { tools: ["Read", "Nonsense"] }, "no tool Nonsense"),
    refused("a Claude Code that is too old", { tools: ["Read"] }, "2.1.49 is too old", { init: { claude_code_version: "2.1.49" } }),
  ]);
  write(path.join(PROJECT, ".claude", "settings.local.json"), "{ broken");
  await refused("settings that cannot be read", { tools: ["Read"] }, "settings.local.json");
  fs.rmSync(path.join(PROJECT, ".claude", "settings.local.json"));

  const aside = fs.readdirSync(at("tmp"));
  proves("what the runs put aside was in folders of their own", aside.length === 0, aside.join(" "));

  // The same input with everything the user has, last: this one may write into the home.
  const whole = await round("4", undefined);
  proves("without a profile it is the user's whole environment", ["USER_CLAUDE_MD", "USER_RULE", ...(whole.init.memory_paths ? ["MEMORY"] : []), "PARENT_CLAUDE_MD", "PROJECT_CLAUDE_MD", "PROJECT_RULE", "PROJECT_LOCAL_MD", "USER_SKILL_MINE", "PROJECT_SKILL", "USER_AGENT_UA", "PROJECT_AGENT", "USER_COMMAND", "USER_HOOK", "PROJECT_HOOK"].every((m) => whole.marks.includes(`MARK_${m}`)), String(whole.marks));
  proves("the files of the user are still the same", touched(hashes()).length === 0 && same(mcp(), servers));
  proves("nothing is left of any run", left().length === 0, left().join(" "));

  console.log(`\nClaude Code ${one.init.claude_code_version}, the first request of one prompt:\n`);
  console.log("| start | bytes | system | tools in it | bytes of tools | marks of the user and the project |\n|---|---|---|---|---|---|");
  for (const [name, r] of [["whole", whole], ["bot 1: Read, Skill; skill/review", one], ["bot 2: Read, Grep, Agent; agent/helper, mcp/db", two], ["Read; mcp/docs", next]])
    console.log(`| ${name} | ${r.bytes} | ${r.system} | ${r.tools.length} | ${r.toolBytes} | ${r.marks.filter((m) => m !== "MARK_DECK").length} |`);
  console.log(`\nClaude Code's own new files in the home: ${added.length ? added.join(", ") : "none"}`);
  if (process.argv.includes("--keep")) write(at("requests.json"), requests.map((r) => ({ run: r.run, body: r.body })));
}

try {
  await main();
} catch (e) {
  fails.push(String(e));
  console.error(e);
} finally {
  for (const c of live) c.kill("SIGKILL");
  api.close();
  api.closeAllConnections();
  if (process.argv.includes("--keep")) console.log(`kept: ${ROOT}`);
  else fs.rmSync(ROOT, { recursive: true, force: true, maxRetries: 5 });
}
console.log(`\n${fails.length ? `FAILED: ${fails.length}` : "PASSED"}, ${((Date.now() - began) / 1000).toFixed(1)} s`);
process.exitCode = fails.length ? 1 : 0;
