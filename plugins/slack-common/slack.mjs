// What both Slack plugins need: the bot's keys, Slack's Web API and the
// deck-server they belong to. Node 22 or newer, no packages.
import { readFileSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { connect } from "node:net";
import { homedir } from "node:os";
import { basename, join } from "node:path";
import { Memory, circumstances, settingsOf } from "./context.mjs";
import { WITHIN_MS, markdown, restyle, restylePhrase, unmarked } from "./persona.mjs";

const API = process.env.DECK_SLACK_API ?? "https://slack.com/api/";
/** Slack takes 12000 characters of Markdown in one message. */
const PART = 11000;

/** The value of a key in the text of KEY VAULT's file, read as deck-server reads it. */
export function valueIn(text, name) {
  for (const line of text.split(/\r?\n/).reverse()) {
    const m = /^\s*(?:export\s+)?([^=\s]+)\s*=\s*(.*?)\s*$/.exec(line);
    if (m?.[1] !== name) continue;
    const quoted = /^(["'])(.*)\1$/.exec(m[2]);
    const value = quoted ? quoted[2] : m[2];
    if (value) return value;
  }
  return null;
}

/** A key of the bot from this machine's KEY VAULT (DECK CONFIG). */
export function key(name) {
  let value = process.env[name];
  if (!value) {
    try { value = valueIn(readFileSync(join(homedir(), ".claude", ".env"), "utf8"), name); } catch { /* no file yet */ }
  }
  if (!value) throw new Error(`${name} is not in this machine's KEY VAULT`);
  return value;
}

export const BOT = "DECK_SLACK_BOT_TOKEN";
export const APP = "DECK_SLACK_APP_TOKEN";

const HINTS = {
  not_in_channel: "the bot is not in that channel: ask the user to invite it",
  channel_not_found: "no such channel for the bot: give its id (C…, D… or a user's U…); a private one needs the bot invited",
  invalid_auth: "Slack does not take the bot's key: ask the user to renew it in KEY VAULT",
  token_revoked: "the bot's key was revoked: ask the user to renew it in KEY VAULT",
};

/** Refusals that pass by themselves, and those after which it may have been done all the same. */
const TEMPORARY = ["ratelimited", "rate_limited", "service_unavailable"];
const UNSURE = ["internal_error", "fatal_error", "request_timeout"];

const outcomeOf = (refusal) => (!refusal || UNSURE.includes(refusal) ? "unknown" : TEMPORARY.includes(refusal) ? "temporary" : "permanent");

/** A connection that never came about carried no request; one that broke off may have. */
function broken(e) {
  const early = (c) => ["connect", "getaddrinfo"].includes(c?.syscall) || c?.code === "UND_ERR_CONNECT_TIMEOUT";
  // Several where the name has several addresses.
  throw Object.assign(e, { outcome: (e.cause?.errors ?? [e.cause]).every(early) ? "temporary" : "unknown" });
}

/**
 * One call of Slack's Web API. A refusal for haste is waited out; it was not
 * carried out. `within`: an answer that is of use only for so long, then the
 * call is dropped, and haste is not waited out either. An error's `outcome`:
 * "temporary" and "permanent" when it was not carried out for certain, else
 * "unknown"; `retryAfter` is in seconds.
 */
export async function slack(method, params = {}, token = key(BOT), within = null) {
  for (let attempt = 1; ; attempt++) {
    const form = new URLSearchParams();
    for (const [k, v] of Object.entries(params)) {
      if (v !== undefined && v !== null) form.set(k, typeof v === "string" ? v : JSON.stringify(v));
    }
    const res = await fetch(API + method, {
      method: "POST",
      headers: { authorization: `Bearer ${token}` },
      body: form,
      signal: AbortSignal.timeout(within ?? 30_000),
    }).catch(broken);
    const retryAfter = Number(res.headers.get("retry-after")) || 5;
    if (res.status === 429 && !within && attempt < 4) {
      await new Promise((r) => setTimeout(r, retryAfter * 1000));
      continue;
    }
    if (!res.ok) throw Object.assign(new Error(`Slack answered ${res.status} to ${method}`), { outcome: res.status === 429 ? "temporary" : "unknown", retryAfter });
    const body = await res.json().catch(broken);
    if (!body?.ok) throw Object.assign(new Error(`Slack refused ${method}: ${HINTS[body?.error] ?? body?.error}`), { code: body?.error, refused: true, outcome: outcomeOf(body?.error), retryAfter });
    return body;
  }
}

/** The text in parts Slack takes, cut at a line's end where there is one. */
export function parts(text, max = PART) {
  const out = [];
  let rest = text.trim();
  while (rest.length > max) {
    const nl = rest.lastIndexOf("\n", max);
    const at = nl > max / 2 ? nl : max;
    out.push(rest.slice(0, at).trimEnd());
    rest = rest.slice(at).trimStart();
  }
  if (rest) out.push(rest);
  return out;
}

/** The bot whose persona this is (`[deck.persona]` in both manifests). */
export const GROUP = "deck.slack-bot";

/**
 * The question to the model, by the deck-server and on the machine's subscription.
 * All that is asked is the bot's voice; the names are for the usage report, an older server ignores them.
 */
export const ask = ({ system, prompt }, within = WITHIN_MS) =>
  server("deck.ask", { system, prompt, model: "sonnet", within_ms: within, component: "slack", origin: "slack", for: "styling" }, within + 5000).then((r) => r.text);

/** Whether the bot has a persona now. */
export const hasPersona = () =>
  server("deck.persona.get", { group: GROUP }).then((p) => p.enabled && Boolean(p.text?.trim()), () => false);

/** The bot's persona and where its plugins keep things; null under a deck-server that knows none. */
async function bot() {
  try {
    return await server("deck.persona.get", { group: GROUP });
  } catch (e) {
    if (/unknown (variant|method)|invalid request/i.test(e.message)) return null;
    throw e;
  }
}

/**
 * The channels agents write in as the bot (config.json of slack-send), or
 * null for all. Not to be had now: null too, a message never waits for that,
 * and Slack lets the bot write only where it was invited.
 */
export const channels = () => bot().then((b) => settingsOf(b?.config_dirs ?? []).channels, () => null);

/** What the bot remembers, if it can: a message never waits for that. */
export function memoryOf(persona) {
  try { return persona?.state_dir ? new Memory(persona.state_dir) : null; } catch { return null; }
}

/** The facts about one message. Slack is asked for names only, the model for nothing. */
export async function contextOf(persona, memory, { channel, to, ...rest }) {
  const { owner, names } = settingsOf(persona.config_dirs ?? []);
  const who = to ?? (/^[UW]/.test(channel) ? channel : memory?.behind(channel)) ?? null;
  const name = (id) => memory?.name(id, names, (user, within) => slack("users.info", { user }, key(BOT), within)).catch(() => null) ?? null;
  const [ownerName, toName] = await Promise.all([name(owner), who === owner ? name(null) : name(who)]);
  const { delegated } = rest;
  // A task counts as the owner's only when it is known who that is.
  return circumstances({ ...rest, channel, owner, to: who, ownerName, toName: who === owner ? ownerName : toName, delegated: delegated === "by-recipient" ? (owner && who ? owner === who : null) : delegated });
}

/**
 * The text as it goes out: in the persona's voice while that is on. Without
 * one, nothing is asked and nothing changes. A failure never holds the
 * message back: it goes out plain, and `note` says why.
 */
async function voiced(text, persona, memory, { verbatim, rules, phrase, ...about }) {
  const plain = unmarked(text);
  if (!text || verbatim || !persona?.enabled || !persona.text?.trim()) return { text: plain };
  // One wait for it all: a name that is looked up takes its time from the model's.
  const until = Date.now() + WITHIN_MS;
  const context = await contextOf(persona, memory, about);
  const inTime = (q) => ask(q, Math.max(1, until - Date.now())).catch((e) => {
    throw e.code === "timeout" ? new Error(`no answer within ${WITHIN_MS / 1000} seconds`) : e;
  });
  const done = phrase
    ? await restylePhrase(text, persona.text, inTime, { ...phrase, context })
    : await restyle(text, persona.text, inTime, { rules, context });
  const why = done.why ?? (done.left.length ? `in ${done.left.length} of its parts, ${[...new Set(done.left.map((l) => l.why))].join(", ")}` : null);
  server("deck.persona.report", { group: GROUP, error: why ?? undefined }).catch(() => {});
  return { text: done.text, note: why ? `sent without the bot's persona: ${why}` : null };
}

/**
 * Writes as the bot; files go under the text. Every message of the bot goes
 * out here, so this is where it gets its persona. `rules`: what the user
 * asked of this message; `verbatim`: the text as it is; `phrase` ({dir,
 * lang}): a fixed one of the plugin. `to` (a person's id), `automatic` and
 * `delegated` are what the sender knows of the circumstances. Gives the first
 * message's `ts`, if there was a text, and a `note` when the persona could
 * not be applied. `still` is asked right before the first message: when it
 * says no, nothing is sent (`dropped`). `within` is Slack's time for each
 * message. An error has an `outcome` as in `slack`, and the `ts` in `sent`
 * when a part of it is out.
 */
export async function say({ channel, thread, text: given = "", files = [], still = () => true, within, ...how }) {
  // `verbatim` is about the words: bold is to look bold with it too.
  const written = markdown(given);
  // Read before anything is sent: a wrong path must not leave half a message.
  const contents = await Promise.all(files.map(async (path) => ({ name: basename(path), data: await readFile(path) })));
  let persona = null;
  let unknown = null;
  try { persona = await bot(); } catch (e) { unknown = `the bot's persona is not known: ${e.message}`; }
  const memory = memoryOf(persona);
  // Marked before it is written, with the persona off too: of several
  // messages at the same moment one is the first in the thread.
  let entered = null;
  try { entered = thread && memory ? memory.enter(memory.room(channel), thread) : null; } catch { /* then it is not known */ }
  let ts;
  let where = channel;
  try {
    const { text, note } = await voiced(written, persona, memory, { ...how, channel, thread, first: entered?.first });
    // Only a message opens the direct chat with a user under the bot's scopes,
    // so files without a text go under their names there.
    const words = parts(text);
    if (!words.length && /^[UW]/.test(channel)) words.push(...parts(contents.map((c) => c.name).join("\n")));
    if (!still()) {
      entered?.undo();
      return { dropped: true };
    }
    for (const part of words) {
      const sent = await slack("chat.postMessage", { channel: where, thread_ts: thread, markdown_text: part }, key(BOT), within);
      ts ??= sent.ts;
      // A user's id opens a direct chat; files need the id of that chat.
      where = sent.channel ?? where;
    }
    if (ts && memory) {
      try {
        if (!thread) memory.enter(where, ts);
        memory.meet(where, how.to ?? (/^[UW]/.test(channel) ? channel : null));
      } catch { /* only costs a fact next time */ }
    }
    if (contents.length) {
      const done = [];
      for (const { name, data } of contents) {
        const up = await slack("files.getUploadURLExternal", { filename: name, length: String(data.length) });
        const res = await fetch(up.upload_url, { method: "POST", body: data, signal: AbortSignal.timeout(120_000) });
        if (!res.ok) throw new Error(`Slack did not take ${name}: ${res.status}${ts ? " (the text was sent)" : ""}`);
        done.push({ id: up.file_id, title: name });
      }
      await slack("files.completeUploadExternal", { files: done, channel_id: where, thread_ts: thread });
    }
    return { ts, note: note ?? unknown };
  } catch (e) {
    if (ts) throw Object.assign(e, { outcome: "unknown", sent: ts });
    entered?.undo();
    // What failed on this machine sent nothing.
    e.outcome ??= "permanent";
    throw e;
  }
}

/** One request to the deck-server this runs under. */
export function server(method, params = {}, within = 15_000) {
  const path = process.env.HERDR_SOCKET_PATH;
  if (!path) return Promise.reject(new Error("HERDR_SOCKET_PATH is not set: this runs under a deck-server only"));
  return new Promise((resolve, reject) => {
    const socket = connect(process.platform === "win32" ? `\\\\.\\pipe\\${path}` : path);
    let text = "";
    socket.setEncoding("utf8");
    socket.setTimeout(within, () => socket.destroy(new Error("deck-server does not answer")));
    socket.on("connect", () => socket.write(`${JSON.stringify({ id: "slack", method, params })}\n`));
    socket.on("data", (chunk) => {
      text += chunk;
      const end = text.indexOf("\n");
      if (end < 0) return;
      socket.destroy();
      try {
        const reply = JSON.parse(text.slice(0, end));
        if (reply.error) reject(Object.assign(new Error(reply.error.message), { code: reply.error.code }));
        else resolve(reply.result);
      } catch (e) { reject(e); }
    });
    socket.on("error", (e) => reject(Object.assign(e, { gone: true })));
    socket.on("close", () => reject(Object.assign(new Error("deck-server closed the connection"), { gone: true })));
  });
}

/** Whether the plugin is switched on in CYBERWARE now. */
export async function switchedOn(id) {
  const { plugins } = await server("plugin.list", { plugin_id: id });
  return plugins.some((p) => p.enabled);
}

/** The text on standard input. */
export async function stdin() {
  if (process.stdin.isTTY) return "";
  let text = "";
  process.stdin.setEncoding("utf8");
  for await (const chunk of process.stdin) text += chunk;
  return text.replace(/^\uFEFF/, "").trim();
}

/** `--name value` pairs (a name in `many` may repeat, one in `flags` has no value) and what stands outside them. */
export function args(argv, names, many = [], flags = []) {
  const out = { _: [] };
  for (let i = 0; i < argv.length; i++) {
    const name = argv[i].startsWith("--") ? argv[i].slice(2) : null;
    if (name === null) { out._.push(argv[i]); continue; }
    if (flags.includes(name)) { out[name] = true; continue; }
    if (!names.includes(name) && !many.includes(name)) throw new Error(`unknown option --${name}`);
    const value = argv[++i];
    if (value === undefined) throw new Error(`--${name} needs a value`);
    if (many.includes(name)) (out[name] ??= []).push(value);
    else out[name] = value;
  }
  return out;
}
