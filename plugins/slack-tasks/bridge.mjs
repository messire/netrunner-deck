// Runs while the plugin is on: listens to Slack (Socket Mode: this machine
// calls out, nothing is open to the internet) and hands tasks to MAIN.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { APP, BOT, hasPersona, key, say, server, slack } from "../slack-common/slack.mjs";
import { Tasks } from "./store.mjs";
import { WORDS, due, failed, message, pickMain, taskOf } from "./tasks.mjs";

const TICK_MS = Number(process.env.DECK_SLACK_TICK_MS ?? 5000);
/** A connection that died unnoticed (a machine that slept) lasts no longer than this. */
const RENEW_MS = 10 * 60_000;
const CLEAN_MS = 60 * 60_000;
/** How long Slack may take for one of the bridge's phrases. */
const SAY_MS = 30_000;
/** How long Slack may take for each step of connecting. */
const OPEN_MS = Number(process.env.DECK_SLACK_OPEN_MS ?? 30_000);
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
const botToken = key(BOT);
/** The bot's own id, known from the first connection on: before that nothing arrives. */
let me = null;
const tasks = new Tasks(process.env.HERDR_PLUGIN_STATE_DIR);
const seen = new Map();

const logged = new Set();
/** For what each look would find again. */
const logOnce = (text) => { if (!logged.has(text)) { logged.add(text); log(text); } };

/** What became of phrases, where the disk did not take it yet. */
const owed = new Map();

const FAILED = { "-retry": "refused for now", "-failed": "given up", "-unknown": "may have arrived, is not tried again" };

/**
 * One of the bridge's own phrases into the task's thread. Nothing waits for
 * it, and its failure stops nothing. Until it is settled, the file that
 * `reserve` made keeps later looks from it.
 */
async function tell(task, word) {
  const name = `${task.id}.${word}`;
  try {
    const attempt = tasks.attempt(task.id, word, Date.now());
    if (!attempt || !tasks.reserve(name, { at: Date.now(), attempt })) return;
    const state = process.env.HERDR_PLUGIN_STATE_DIR;
    // Another bridge may have tried in between, the answer may have come.
    const still = () => tasks.attempt(task.id, word, Date.now()) === attempt && !(word === "noMain" && tasks.has(`${task.id}.given`));
    const outcome = await say({ channel: task.channel, thread: task.thread, text: WORDS[settings.lang][word], to: task.user, automatic: true, delegated: false, phrase: { dir: state, lang: settings.lang }, still, within: SAY_MS })
      .then(({ ts, note, dropped }) => { if (note) log(note); return dropped ? null : { mark: "", ts }; }, (e) => failed(e, attempt, Date.now()));
    if (outcome?.reason) log(`${name} ${FAILED[outcome.mark]}: ${outcome.reason}`);
    settle(name, outcome);
  } catch (e) { logOnce(`${name}: ${e.message}`); }
}

/** What Slack did is not forgotten when the disk fails: noted at a later look then. */
function settle(name, outcome) {
  try {
    tasks.settle(name, outcome);
    owed.delete(name);
  } catch (e) {
    owed.set(name, outcome);
    logOnce(`${name}: ${e.message}`);
  }
}

/** A mark is a courtesy: its failure stops nothing. */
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
  me ??= (await slack("auth.test", {}, botToken, OPEN_MS)).user_id;
  const { url } = await slack("apps.connections.open", {}, appToken, OPEN_MS);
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
    // Refused for good, not unreachable or busy: a wrong key must show, not look like it runs.
    if (e.outcome === "permanent" && !socket) fatal(e);
    log(e.message);
    const wait = Math.min(60_000, 2000 * 2 ** failures++);
    renewAt = Date.now() + (e.outcome === "temporary" ? Math.max(wait, (e.retryAfter ?? 0) * 1000) : wait);
  } finally { connecting = false; }
}

async function give(task, agents) {
  const main = pickMain(agents, settings.main);
  if (!main) {
    tell(task, "noMain");
    return;
  }
  const styled = await hasPersona();
  // Noted first: after a crash in between, it is not given a second time.
  if (!tasks.give(task.id, { main: main.pane_id, server: process.env.HERDR_SOCKET_PATH })) return;
  const text = message(task, `node "${ROOT}/reply.mjs" "${tasks.path(task.id).replaceAll("\\", "/")}"`, styled);
  try {
    // No `from`: only the user's own words get here, they count as theirs.
    await server("deck.agent.send", { pane_id: main.pane_id, text, origin: "slack" });
  } catch (e) {
    // Refused, so it did not arrive. A connection that broke off tells nothing.
    if (!e.gone) tasks.notGiven(task.id);
    throw e;
  }
}

let cleanAt = 0;
function clean(now) {
  if (now < cleanAt) return;
  cleanAt = now + CLEAN_MS;
  try { tasks.clean(now); } catch (e) { log(e.message); }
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
  for (const [name, outcome] of owed) settle(name, outcome);
  clean(now);
  try {
    keepListening(now);
    const { agents } = await server("deck.agent.list");
    away = 0;
    const open = tasks.open(now);
    for (const id of seen.keys()) if (!open.some((t) => t.id === id)) seen.delete(id);
    for (const task of open) {
      if (!task.given) {
        // One that is refused is tried again at the next look and holds up none of the others.
        try { await give(task, agents); } catch (e) { if (e.gone) throw e; logOnce(`${task.id}: ${e.message}`); }
        continue;
      }
      // Another server's MAIN has it: that one's bridge looks after it.
      if (task.given.server !== process.env.HERDR_SOCKET_PATH) continue;
      if (!seen.has(task.id)) seen.set(task.id, {});
      const word = due(task, agents, now, seen.get(task.id));
      if (word) tell(task, word);
    }
  } catch (e) {
    log(e.message);
    if (e.gone && ++away >= 3) fatal(new Error("deck-server is gone"));
  } finally { ticking = false; }
}

for (const name of tasks.unfinished()) log(`${name}: unfinished attempt, it may have arrived and is not tried again (unless another bridge is at it now)`);
await tick();
setInterval(tick, TICK_MS);
