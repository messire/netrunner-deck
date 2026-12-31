import { adviceScene } from "./standin-advice";
import { lifeScene } from "./standin-life";

/**
 * The browser stand-in's bots (`?constructs=1`, src/tauri.ts): two nodes that answer
 * `deck.construct.*` with the reference bots of #76. `?constructs=many`: a hundred of them,
 * with long names. `?constructs=chats`: two chats that wake themselves too. `?constructs=whole`: one that is a whole
 * Claude Code. `?constructs=broken`: records that could not be loaded, one id on both nodes.
 * `life`, `night`, `equal`, `migration`, `long`, `down`, `mixed`: src/standin-life.ts; several are joined with commas.
 * `?constructs=trial`: bots that say what sets them to work and what a quiet day costs (#222).
 * `?constructs=advice`: what could make a bot cheaper, and its comparisons (src/standin-advice.ts, #229).
 * `?constructs=0`: nodes without any. Test hooks: `__deckBots` (the nodes), `__deckBotsBroken`,
 * `__deckBotsDown` (ids of nodes that do not answer), `__deckBotsOld`.
 */
type Bot = Record<string, any>;
const ago = (s: number) => Date.now() - s * 1000;

const bot = (id: string, name: string, trigger: object, o: Bot = {}): Bot => ({
  id, name, about: "", owner: "me", version: 1, last_version: 1, revision: 1, trigger, desired: "active", state: "active", reason: null, waiting: null, running: null, listening: null,
  next_ms: Date.now() + 48_000, last_ok_ms: ago(12), failures: 0, last_run: { at_ms: ago(12), ms: 640, ok: true, reason: null, kind: "check", events: 0 }, pending: 0, attention: 0, asks: [],
  ai_today: 3, ai_day: "", ai_total: 41, ai_per_day: 50, trial: "ok", tested: true, leaving: null, arriving: false, events: [], ...o,
});

export function constructsScene(kind: string) {
  const min = (n: number) => ({ kind: "interval", every_s: n * 60 });
  const nodes: Record<string, Bot[]> = kind === "0" ? { local: [], vps: [] } : {
    local: [
      bot("bot-2", "Chat Monitor", { kind: "live" }, { listening: true, next_ms: null, last_run: null, about: "Answers questions about releases in the test chat" }),
      bot("bot-3", "Release Tracker", { kind: "interval", every_s: 3600 }, { desired: "paused", state: "paused", next_ms: null, last_run: { at_ms: ago(7300), ms: 900, ok: true, reason: null, kind: "check", events: 1 } }),
    ],
    vps: [
      bot("bot-1", "Shop PR Reviewer", min(1), { about: "Reviews every new revision of the pull requests in acme/shop", version: 2, last_version: 3 }),
      bot("bot-4", "Log Watcher", min(5), { state: "failed", reason: "Connection timeout", failures: 5, next_ms: null, last_run: { at_ms: ago(200), ms: 30000, ok: false, reason: "Connection timeout", kind: "check", events: 0 } }),
    ],
  };
  if (kind === "asks") {
    nodes.local.push(bot("bot-5", "Issue Sorter", { kind: "cron", cron: "0 9 * * 1-5", tz: "Europe/Belgrade" }, { state: "stopped", desired: "stopped", tested: false, last_run: null, asks: [{ version: 1, wants: ["network", "github.label in acme/app", "secret github"] }] }));
    Object.assign(nodes.vps[0], { attention: 1, pending: 1, events: [{ key: "acme/shop#12@9f3c2e1:review", target: "acme/shop", at_ms: ago(400), stage: "unknown", attempts: 5, error: "the write took longer than 120 s", due_ms: null, yours: true }] });
  }
  if (kind === "whole") nodes.vps.push(bot("bot-6", "PR Review Bot", min(1), { about: "Answers review requests in #team", workspace: "/home/me/project", state: "stopped", desired: "stopped", tested: false, last_run: null, next_ms: null, ai_per_day: 1440, asks: [{ version: 1, wants: ["Claude Code with every tool and connector in /home/me/project", "1440 AI calls a day"] }] }));
  if (kind === "trial") {
    const checks = "A program looks at the source; only an event with a new key asks the model.";
    const time = "Its time alone sets it to work, so every round asks the model, also when nothing changed: up to 48 calls a day.";
    const looks = (n: number, keys: string[]) => ({ compared: true, n, keys, why: "" });
    Object.assign(nodes.vps[0], { wakes: { by: "check", idle_calls_per_day: 0, why: checks }, saw: { version: 2, state: "ok", idle: looks(0, []) } });
    Object.assign(nodes.local[1], { wakes: { by: "check", idle_calls_per_day: 0, why: checks }, saw: { version: 1, state: "ok", idle: looks(5, ["acme/app@1800000000", "acme/shop@1800000000", "acme/docs@1800000000"]) } });
    nodes.vps.push(bot("bot-7", "Channel Reader", min(30), { ai_per_day: 48, workspace: "/home/me/support", wakes: { by: "time", idle_calls_per_day: 48, why: time }, saw: { version: 1, state: "ok" } }));
  }
  const kinds = kind.split(","), life = lifeScene(kinds, nodes, bot);
  const advises = kinds.includes("advice"), advice = adviceScene(advises, nodes, bot);
  const newer = kinds.some((k) => /^(life|night|equal|migration|long|down|mixed)$/.test(k));
  if (kind === "many") for (let i = 0; i < 100; i++) nodes[i % 2 ? "vps" : "local"].push(bot(`bot-m${i}`, i % 9 ? `Watcher ${i}` : `A watcher with a name that is far too long for any card, number ${i}`, min(5), i % 5 ? {} : { desired: "stopped", state: "stopped" }));
  const w = window as any;
  const day = 86_400_000;
  const chat = (pane_id: string, cron: string, o: Bot = {}) => ({ pane_id, session_id: `s-${pane_id}`, status: "idle", connected: true, failed: false, last_ms: ago(42), jobs: [{ id: "1a2b3c4d", cron, prompt: "/review", created_ms: Date.now() - day / 4, ends_ms: Date.now() + 6.75 * day }], ...o });
  const chats: Record<string, Bot[]> = kind === "chats" ? { local: [chat("w1:p1", "* * * * *"), chat("w1:p2", "*/5 * * * *", { status: "blocked" })], vps: [] } : { local: [], vps: [] };
  w.__deckChatBots = chats;
  w.__deckBotsBroken = kind === "broken" ? {
    local: [{ id: "bot-9", reason: "bot.json: expected `,` or `}` at line 7 column 3" }],
    vps: [{ id: "bot-9", reason: "bot.json: No such file or directory (os error 2)" }, { id: "bot-a4f1c09e", reason: `state.json: invalid type: string "soon", expected u64 at line 1 column 212, in /home/me/.local/share/deck-server/constructs/${"a-folder-with-a-long-name-".repeat(6)}/state.json` }],
  } : {};
  w.__deckBots = nodes; w.__deckBotsDown ??= []; w.__deckBotsOld ??= [];
  let seq = 1;
  const answered = new Set<string>();
  return async (server: string, method: string, p: Record<string, any>): Promise<unknown> => {
    const own = server === "deck-server/try" ? "local" : server === "vps" ? "vps" : null;
    if (!own || w.__deckBotsOld.includes(own)) throw new Error(`invalid request: unknown variant \`${method}\``);
    if (w.__deckBotsDown.includes(own)) throw new Error("the link is closed");
    if (kinds.includes("down") && own === "vps" && answered.has(own)) throw new Error("the link is closed");
    const list = nodes[own];
    const m = method.slice("deck.construct.".length);
    if (m === "list") answered.add(own);
    let gone: Bot | null = null;
    if (newer && !life.old(own)) {
      const r = life.call(own, m, p) as Bot | undefined;
      if (r?.archived) gone = life.ended(r.archived);
      else if (r !== undefined) { await new Promise((ok) => setTimeout(ok, 150)); return r; }
    }
    if (m === "list") return { contract: 1, seq: seq++, now_ms: Date.now(), bots: structuredClone(list), broken: w.__deckBotsBroken[own], chats: structuredClone(chats[own]), relays: (w.__deckRelays ?? []).filter((r: any) => r.source === own), ...(newer ? life.list(own) : advises ? { features: ["diff", "advice"] } : {}) };
    if (m === "relay.take") { const at = w.__deckRelays.findIndex((r: any) => r.id === p.relay_id); return { taken: at >= 0 && !!w.__deckRelays.splice(at, 1) }; }
    if (m === "relay.answer") { w.__deckRelayed = p; return { known: true }; }
    if (m === "node") return { contract: 1, programs_allowed: own === "vps", reason: null };
    if (m === "nodes") return {};
    if (m === "receive") { const x = bot(p.id, p.spec.name, p.spec.trigger, { arriving: true, state: "stopped", desired: "stopped" }); list.push(x); return x; }
    const x = gone ?? list.find((b) => b.id === p.id);
    if (!x) throw new Error(`there is no bot ${p.id} on this node`);
    // Long enough to see that a button waits for its answer.
    await new Promise((r) => setTimeout(r, 250));
    const spec = { name: x.name, trigger: x.trigger, work: { check: ["python3", "check.py"], agent: { prompt: "Review it." }, act: ["python3", "act.py"], verify: ["python3", "verify.py"] }, permissions: { network: true, read: [], actions: [{ kind: "github.review", target: "acme/shop" }] }, secrets: [{ env: "GH_TOKEN", from: "github", for: ["check", "act"] }], limits: { timeout_s: 120, processes: 32, memory_mb: 1024, output_kb: 512, ai_per_day: 50 } };
    Object.assign(spec, x.spec);
    const advised = advice.call(x, m, p);
    if (advised !== undefined && advised !== x) return advised;
    if (x.workspace) Object.assign(spec, { work: { agent: { prompt: "/review", workspace: x.workspace, ...(x.harness ? { harness: x.harness.asked } : {}) } }, permissions: { network: false, read: [], actions: [] }, secrets: [] });
    switch (m) {
      case "history": return { runs: x.last_run ? [
        { n: 9, ...x.last_run, ai: 0, times: x.last_run.ok ? 14 : 1, version: x.version, log: x.last_run.ok ? "" : "socket: timed out after 30 s\nretrying is up to the node" },
        { n: 8, at_ms: ago(900), ms: 21400, kind: "work", ok: true, events: 1, ai: 1, times: 1, version: x.version, notes: ["acme/shop#12@77ab01c:review: written to acme/shop"] },
      ] : [] };
      case "files": return { version: 1, files: {}, spec };
      case "diff": return { from: p.from, version: p.version, files: [{ path: "check.py", change: "changed", lines: ["@@ -1,2 +1,2 @@", " import json", "-LIMIT = 10", "+LIMIT = 50"] }], spec: [{ field: "limits.timeout_s", from: 30, to: 60 }] };
      case "pause": x.desired = x.state = "paused"; x.listening = x.next_ms = null; break;
      case "stop": x.desired = x.state = "stopped"; x.listening = x.next_ms = null; break;
      case "start": case "retry": x.desired = x.state = "active"; x.reason = null; x.next_ms = Date.now() + 1000; if (x.trigger.kind === "live") x.listening = true; break;
      case "approve": x.asks = []; x.tested = true; break;
      case "resolve": case "drop": x.events = []; x.attention = x.pending = 0; break;
      case "use": if (advised) break; x.version = p.version; break;
      case "update": if (advised) break; if (p.revision !== x.revision) throw new Error("the bot changed meanwhile: read it again"); Object.assign(x, p.set); x.revision++; break;
      case "delete": if (p.confirm) list.splice(list.indexOf(x), 1); return { deleted: !!p.confirm, would_delete: { runs: 214, events: x.pending, data_bytes: 18_400, unknown: x.attention } };
      case "leave": x.leaving = p.to; return { stopped: true };
      case "handover": return { state: { desired: x.desired, state: x.state } };
      case "accept": Object.assign(x, p.state); break;
      case "gone": case "refuse": list.splice(list.indexOf(x), 1); return { deleted: true };
      case "settle": x.arriving = false; break;
      case "stay": x.leaving = null; break;
    }
    return { ...structuredClone(x), spec, trial: x.saw ?? { state: "ok" }, versions: [1, 2, 3].filter((v) => v <= x.last_version).map((v) => ({ version: v, tested: v < 3, asks: null, runs: v === x.version })) };
  };
}
