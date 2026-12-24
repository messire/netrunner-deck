// Runs while the plugin is on: listens to Slack (Socket Mode: this machine
// calls out, nothing is open to the internet) and hands tasks to MAIN.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { APP, BOT, hasPersona, key, say, server, slack } from "../slack-common/slack.mjs";
import { Tasks } from "./store.mjs";
import { WORDS, due, message, pickMain, taskOf } from "./tasks.mjs";

const TICK_MS = Number(process.env.DECK_SLACK_TICK_MS ?? 5000);
/** A connection that died unnoticed (a machine that slept) lasts no longer than this. */
const RENEW_MS = 10 * 60_000;
const ROOT = dirname(fileURLToPath(import.meta.url)).replaceAll("\\", "/");

const log = (text) => console.error(`${new Date().toISOString()} ${text}`);

/** The reason as the last line: that is what CYBERWARE shows. The server starts this again after a pause. */
function fatal(e) {
  log(e.message);
  process.exit(1);
}
process.on("uncaughtException", fatal);

function config() {
  const path = join(process.env.HERDR_PLUGIN_CONFIG_DIR, "config.json");
  let c;
  try { c = JSON.parse(readFileSync(path, "utf8")); } catch (e) { throw new Error(`${path}: ${e.message}`); }
  if (!Array.isArray(c.allow) || !c.allow.length) throw new Error(`${path}: "allow" needs the Slack ids (U…) of those whose tasks are taken`);
  return { allow: c.allow, main: c.main ?? null, lang: c.lang in WORDS ? c.lang : "en" };
}

if (!globalThis.WebSocket) throw new Error(`Node 22 or newer is needed, this is ${process.version}`);
const settings = config();
const appToken = key(APP);
const me = (await slack("auth.test", {}, key(BOT))).user_id;
const tasks = new Tasks(process.env.HERDR_PLUGIN_STATE_DIR);
const seen = new Map();

/** One of the bridge's own phrases into the task's thread. */
const tell = (task, word) => quietly(say({ channel: task.channel, thread: task.thread, text: WORDS[settings.lang][word], to: task.user, automatic: true, delegated: false, phrase: { dir: process.env.HERDR_PLUGIN_STATE_DIR, lang: settings.lang } })
  .then(({ note }) => { if (note) log(note); }));

/** A word in the thread or a mark is a courtesy: its failure stops nothing. */
const quietly = (promise) => promise.catch((e) => log(e.message));

function arrived(event) {
  const task = taskOf(event, settings.allow, me);
  if (!task) return;
  if (!tasks.add({ ...task, at: Date.now() })) return;
  log(`task ${task.id}`);
  quietly(slack("reactions.add", { channel: task.channel, timestamp: task.ts, name: "eyes" }));
  setImmediate(tick);
}

let socket = null;
async function listen() {
  const { url } = await slack("apps.connections.open", {}, appToken);
  const ws = new WebSocket(url);
  await new Promise((resolve, reject) => {
    const timer = setTimeout(() => { ws.close(); reject(new Error("Slack did not say hello")); }, 20_000);
    ws.onerror = () => { clearTimeout(timer); reject(new Error("the connection to Slack failed")); };
    ws.onclose = () => { clearTimeout(timer); if (socket === ws) { socket = null; lost(); } else reject(new Error("Slack closed the connection")); };
    ws.onmessage = ({ data }) => {
      const m = JSON.parse(data);
      if (m.type === "hello") { clearTimeout(timer); resolve(); return; }
      if (m.type === "disconnect") { if (socket === ws) lost(); return; }
      // On disk first, then the receipt: Slack sends again what got none.
      if (m.type === "events_api") {
        try { arrived(m.payload?.event); } catch (e) { log(`not kept: ${e.message}`); return; }
      }
      if (m.envelope_id) ws.send(JSON.stringify({ envelope_id: m.envelope_id }));
    };
  });
  // The new one listens before the old one goes.
  const old = socket;
  socket = ws;
  old?.close();
  log("listening");
}

let renewAt = 0;
let connecting = false;
let failures = 0;
function lost() { renewAt = 0; }
async function keepListening(now) {
  if (connecting || now < renewAt) return;
  connecting = true;
  try {
    await listen();
    failures = 0;
    renewAt = Date.now() + RENEW_MS;
  } catch (e) {
    // Refused, not unreachable: a wrong key must show, not look like it runs.
    if (e.code && !socket) fatal(e);
    log(e.message);
    renewAt = Date.now() + Math.min(60_000, 2000 * 2 ** failures++);
  } finally { connecting = false; }
}

async function give(task, agents) {
  const main = pickMain(agents, settings.main);
  if (!main) {
    if (tasks.tell(task.id, "noMain")) tell(task, "noMain");
    return;
  }
  const styled = await hasPersona();
  // Noted first: after a crash in between, it is not given a second time.
  if (!tasks.give(task.id, { main: main.pane_id, server: process.env.HERDR_SOCKET_PATH })) return;
  const text = message(task, `node "${ROOT}/reply.mjs" "${tasks.path(task.id).replaceAll("\\", "/")}"`, styled);
  try {
    // No `from`: only the user's own words get here, they count as theirs.
    await server("deck.agent.send", { pane_id: main.pane_id, text });
  } catch (e) {
    // Refused, so it did not arrive. A connection that broke off tells nothing.
    if (!e.gone) tasks.notGiven(task.id);
    throw e;
  }
}

let ticking = false;
let away = 0;
let last = Date.now();
async function tick() {
  if (ticking) return;
  ticking = true;
  const now = Date.now();
  // The clock jumped: the machine slept, and the connection did not live through it.
  if (now - last > TICK_MS + 30_000) lost();
  last = now;
  try {
    keepListening(now);
    const { agents } = await server("deck.agent.list");
    away = 0;
    const open = tasks.open(now);
    for (const id of seen.keys()) if (!open.some((t) => t.id === id)) seen.delete(id);
    for (const task of open) {
      if (!task.given) { await give(task, agents); continue; }
      // Another server's MAIN has it: that one's bridge looks after it.
      if (task.given.server !== process.env.HERDR_SOCKET_PATH) continue;
      if (!seen.has(task.id)) seen.set(task.id, {});
      const word = due(task, agents, now, seen.get(task.id));
      if (word && tasks.tell(task.id, word)) tell(task, word);
    }
  } catch (e) {
    log(e.message);
    if (e.gone && ++away >= 3) fatal(new Error("deck-server is gone"));
  } finally { ticking = false; }
}

await tick();
setInterval(tick, TICK_MS);
