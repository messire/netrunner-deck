/**
 * Asks the nodes for their usage (`deck.usage.*`), only while the screen is
 * open and only when a person did something. A period has a number: the answer
 * to another one is dropped and its call ended. The figures of the last period
 * stay until the new one has a first answer; two periods are never mixed.
 */
import { SORTS, callLine, mergePages, nextOf, onceEach, rowLine, type Level, type Metric, type NodeReply, type Page } from "./telemetry";
import type { BotReply } from "./telemetryBot";
import type { BotsReply } from "./telemetryWaste";
import type { UsageBot, UsageBots, UsageCalls, UsageDetail, UsageReport, UsageWhere } from "./usage-rpc";

export type Method = "report" | "detail" | "calls" | "bot" | "bots";
export interface Transport {
  call: (server: string, method: Method, params: Record<string, unknown>, ticket: string) => Promise<unknown>;
  /** Ends the call at once; what it answers after that is nobody's. */
  cancel: (ticket: string) => void;
}

/** At once, over all nodes. */
const LANES = 4;
export const PAGE = 50;
/** Lines of the detail drawn at once. */
export const MAX_LINES = 300;
let tickets = 0;

/** Calls in a queue of `LANES`; `drop` forgets those that wait and ends those that run. */
function lanes(t: Transport) {
  let running = 0;
  const waits: { gone: boolean; start: () => void }[] = [];
  const pump = () => {
    while (running < LANES && waits.length) { const w = waits.shift()!; if (!w.gone) { running++; w.start(); } }
  };
  return () => {
    const mine = new Set<{ gone: boolean; ticket: string; started: boolean }>();
    return {
      ask: (server: string, method: Method, params: Record<string, unknown>, done: (r: { ok?: unknown; error?: string }) => void) => {
        const job = { gone: false, ticket: `u${++tickets}`, started: false, start: () => {} };
        job.start = () => {
          job.started = true;
          // The place is given back by a dropped call too, when it ends.
          const end = (r: { ok?: unknown; error?: string }) => { running--; mine.delete(job); if (!job.gone) done(r); pump(); };
          t.call(server, method, params, job.ticket).then((ok) => end({ ok }), (e) => end({ error: e instanceof Error ? e.message : String(e) }));
        };
        mine.add(job);
        waits.push(job);
        pump();
      },
      busy: () => mine.size,
      drop: () => { for (const j of mine) { j.gone = true; if (j.started) t.cancel(j.ticket); } mine.clear(); },
    };
  };
}

export interface Asked { id: string; name: string; /** Not to be asked: why it is not reached. */ down: string | null }
export interface Shown {
  edges: number[];
  replies: NodeReply[];
  /** The nodes whose report was asked for this; that of another may be older. */
  told: Set<string>;
  /** What the bots' runs were for, by node: it goes with the report it was asked after. */
  bots: Map<string, BotsReply & { of: UsageReport }>;
}

export function createUsage(t: Transport, changed: () => void) {
  const group = lanes(t);
  let shown: Shown | null = null;
  let next: Shown | null = null;
  let calls = group(), botCalls = group();
  /** Somebody looks at what the bots' runs were for. */
  let watched = false;
  /** Not reached when last looked. */
  let down = new Set<string>();
  const same = (a: readonly number[], b: readonly number[]) => a.length === b.length && a.every((x, i) => x === b[i]);

  const settle = () => {
    // Nobody answered this period: its errors stand in for the old figures.
    if (next && (next.replies.some((r) => r.report) || next.replies.every((r) => r.error !== undefined))) {
      // What was opened meanwhile is of the old period.
      if (shown && !same(shown.edges, next.edges)) closeAll();
      shown = next;
    }
    changed();
  };
  /** Asks once for each report, and never by itself: when one came, or when somebody begins to look. */
  const askBots = (at: Shown, again = false) => {
    if (!watched) return;
    for (const { id, report } of onceEach(at.replies)) {
      const had = at.bots.get(id);
      if (!report || !at.told.has(id) || (had?.of === report && !(again && had.error !== undefined))) continue;
      // The figures of before stay until the new ones are there.
      const put = (r: Partial<BotsReply>) => { if (at.bots.get(id)?.of === report) at.bots.set(id, { node: id, of: report, ...r }); };
      at.bots.set(id, { node: id, of: report, reply: had?.reply });
      botCalls.ask(id, "bots", { from: at.edges[0], to: at.edges[at.edges.length - 1] }, ({ ok, error }) => {
        put(error === undefined ? { reply: ok as UsageBots } : { error });
        changed();
      });
    }
  };
  const ask = (at: Shown, n: Asked) => {
    const put = (r: NodeReply) => { at.replies = at.replies.map((x) => (x.id === n.id ? r : x)); };
    if (n.down !== null) { put({ id: n.id, name: n.name, error: n.down }); return; }
    calls.ask(n.id, "report", { edges: at.edges }, ({ ok, error }) => {
      put(error === undefined ? { id: n.id, name: n.name, report: ok as UsageReport } : { id: n.id, name: n.name, error });
      if (error === undefined) at.told.add(n.id);
      askBots(at);
      settle();
    });
  };

  // ---- the detail -------------------------------------------------------------------------------
  interface Branch { nodes: string[]; where: UsageWhere; level: Level; /** The bot this row is, and what each node says its runs were for. */ bot: string | null; said: BotReply[]; pages: Page[]; busy: number; error: string | null; calls: ReturnType<typeof group> }
  const branches = new Map<string, Branch>();
  let metric: Metric = "tokens";
  const page = (path: string, b: Branch, i: number) => {
    const { edges } = shown!, node = b.nodes[i], { level } = b;
    b.busy++;
    const cursor = b.pages[i].cursor;
    const which = { from: edges[0], to: edges[edges.length - 1], where: b.where, limit: PAGE, ...(cursor === null ? {} : { cursor }) };
    b.calls.ask(node, level === "call" ? "calls" : "detail", level === "call" ? which : { ...which, by: level, sort: SORTS[metric] }, ({ ok, error }) => {
      b.busy--;
      if (error !== undefined) b.error = error;
      else {
        const lines = level === "call" ? (ok as UsageCalls).rows.map((c) => callLine(path, node, c)) : (ok as UsageDetail).rows.map((r) => rowLine(path, node, level, (ok as UsageDetail).header, r, metric, (ok as UsageDetail).store_id));
        // What grew between two pages may come twice.
        const have = new Set(b.pages[i].lines.map((l) => l.id));
        b.pages[i] = { lines: [...b.pages[i].lines, ...lines.filter((l) => !have.has(l.id))], cursor: (ok as UsageCalls | UsageDetail).next };
      }
      changed();
    });
  };
  const askBot = (b: Branch, node: string) => {
    const { edges } = shown!;
    const put = (r: BotReply) => { b.said = b.said.map((x) => (x.node === node ? r : x)); };
    put({ node });
    b.calls.ask(node, "bot", { from: edges[0], to: edges[edges.length - 1], bot: b.bot }, ({ ok, error }) => {
      put(error === undefined ? { node, reply: ok as UsageBot } : { node, error });
      changed();
    });
  };
  const close = (path: string) => {
    for (const [k, b] of branches) if (k === path || k.startsWith(`${path}/`)) { b.calls.drop(); branches.delete(k); }
  };
  const closeAll = () => { for (const b of branches.values()) b.calls.drop(); branches.clear(); };
  /** Opens a row, or closes it with all under it and ends what it asked. */
  const toggle = (path: string, nodes: string[], where: UsageWhere, level: Level, bot: string | null = null) => {
    if (branches.has(path)) { close(path); changed(); return; }
    const b: Branch = { nodes, where, level, bot, said: bot === null ? [] : nodes.map((node) => ({ node })), pages: nodes.map(() => ({ lines: [], cursor: null })), busy: 0, error: null, calls: group() };
    branches.set(path, b);
    nodes.forEach((_, i) => page(path, b, i));
    if (bot !== null) nodes.forEach((n) => askBot(b, n));
    changed();
  };
  /** Asks the nodes again that did not say what a bot's runs were for. */
  const againBot = (path: string) => {
    const b = branches.get(path);
    if (!b) return;
    b.said.filter((r) => r.error !== undefined).forEach((r) => askBot(b, r.node));
    changed();
  };
  const more = (path: string) => {
    const b = branches.get(path);
    if (!b || b.busy) return;
    // After an error: again who has not answered at all, too.
    const failed = b.error !== null;
    b.error = null;
    const who = new Set(nextOf(b.pages));
    if (failed) b.pages.forEach((p, i) => { if (!p.lines.length) who.add(i); });
    who.forEach((i) => page(path, b, i));
    changed();
  };

  return {
    shown: () => shown,
    /** Asked and not answered yet. */
    waiting: () => calls.busy() > 0,
    /** What is shown is of the period before. */
    stale: () => !!shown && !!next && shown !== next,
    /**
     * `again`: every node (REFRESH, RETRY). Else only a new period asks all; with
     * the same one a node that came (back) is asked, and one that went is let go.
     */
    load: (edges: number[], nodes: Asked[], again = false) => {
      if (!next || again || !same(next.edges, edges)) {
        calls.drop();
        calls = group();
        botCalls.drop();
        botCalls = group();
        closeAll();
        const old = next && same(next.edges, edges) ? next : null;
        // The same period anew: a node's figures stay until its new ones replace them whole.
        const at: Shown = { edges, replies: nodes.map((n) => ({ id: n.id, name: n.name, report: n.down === null ? old?.replies.find((r) => r.id === n.id)?.report : undefined })), told: new Set(), bots: new Map(old?.bots) };
        next = at;
        nodes.forEach((n) => ask(at, n));
        down = new Set(nodes.filter((n) => n.down !== null).map((n) => n.id));
        settle();
        return;
      }
      const at = next, was = new Map(at.replies.map((r) => [r.id, r]));
      // New here, back again, or gone before it said anything.
      const fresh = nodes.filter((n) => !was.has(n.id) || (n.down === null ? down.has(n.id) : !was.get(n.id)!.report));
      at.replies = nodes.map((n) => { const r = was.get(n.id); return fresh.includes(n) ? { id: n.id, name: n.name, report: r?.report } : { ...r!, name: n.name }; });
      fresh.forEach((n) => ask(at, n));
      down = new Set(nodes.filter((n) => n.down !== null).map((n) => n.id));
      settle();
    },
    /** Other groups or another metric: the lines below belong to the old one. */
    closeDetail: (m: Metric) => { metric = m; closeAll(); changed(); },
    toggle, more, againBot,
    /** Whether the bots are looked at; what they did is asked for once for each report. */
    watchBots: (on: boolean) => { watched = on; if (next) { askBots(next); changed(); } },
    /** Asks the nodes again that did not answer that. */
    againBots: () => { if (next) { askBots(next, true); changed(); } },
    /** Of the nodes on screen. */
    bots: (): BotsReply[] => onceEach(shown?.replies ?? []).filter((r) => r.report).map((r) => shown!.bots.get(r.id) ?? { node: r.id }),
    branch: (path: string) => {
      const b = branches.get(path);
      return b && { ...mergePages(b.pages), busy: b.busy > 0, error: b.error, where: b.where, level: b.level, nodes: b.nodes, bot: b.bot, said: b.said };
    },
    stop: () => { calls.drop(); botCalls.drop(); closeAll(); },
  };
}
export type Usage = ReturnType<typeof createUsage>;
