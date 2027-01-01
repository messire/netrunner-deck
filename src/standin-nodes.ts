/**
 * The browser stand-in's nodes (src/tauri.ts): what the Rust side tells of
 * each server's chats (docs/adr/0017-node-sync.md), on synthetic data and by
 * the same rules: one unconfirmed event per node, all changes since then in
 * the next one; one chat stream, with a snapshot first.
 *
 * `?node=stale`: the tree and a question from Deck's copy, live after a while;
 * `?node=offline`: the same without an end; `?node=older`: a deck-server from
 * before the node stream; `?node=mixed`: beside the live one an older one and
 * one that cannot be reached, both with the same local ids, and a machine
 * without its second connection. `?send=unsure`: every other message ends
 * without an answer.
 */
interface Item { pane_id: string; agent?: string | null; agent_status?: string; agent_session?: unknown }
interface TreeLike { panes: Item[]; roles?: { pane_id: string; main: boolean; started_by?: string | null; failed?: boolean }[] }
interface Server { id: string; kind: string; connected: boolean; machine?: string | null; status: { state: string; error?: string } }
type Msg = Record<string, unknown>;
interface Ask { request_id: string; tool: string; title: string | null; description?: unknown; suggestions?: unknown; tool_use_id?: unknown; input: unknown }

export type NodeScene = "live" | "stale" | "offline" | "older" | "mixed";

const DIRS: Record<string, { kind: string; items: unknown[] }> = {
  c0ffee: { kind: "commands", items: [{ name: "compact", description: "Clear history but keep a summary", argumentHint: "" }, { name: "review", description: "Review a pull request", argumentHint: "<pr>" }, { name: "init", description: "Create a CLAUDE.md", argumentHint: "" }] },
  beef: { kind: "models", items: [{ value: "default", displayName: "Default (recommended)", description: "Opus for complex tasks" }, { value: "sonnet", displayName: "Sonnet", description: "Fast for everyday work" }, { value: "haiku", displayName: "Haiku", description: "Fastest" }] },
};
/** What the chat's own stream carries. */
const drawn = (m: Msg) => ["stream_event", "assistant", "user", "result", "deck_host", "rate_limit_event"].includes(String(m.type)) || String(m.subtype ?? "").startsWith("task_");

export function nodesScene(o: {
  scene: NodeScene;
  emit: (event: string, payload: unknown) => void;
  servers: () => Server[];
  /** Throws when the server is not there. */
  tree: (server: string) => TreeLike;
  /** The one chat that talks. */
  talks: { server: string; pane: string; session: string };
  /** Session ids of the other chats, when they have any. */
  session: (pane: string) => string | null;
}) {
  const since = Date.now(), seen = since - 3 * 3600_000;
  const chat = { status: "blocked", model: null as string | null, mode: "default" as string | null, session: null as string | null, asks: [] as Ask[], log: [] as { seq: number; msg: Msg }[], seq: 0, whole: new Set<string>(), news: [] as Msg[] };
  interface Node { n: number; waits: boolean; dirty: boolean; sent: { status: string; tree: string; agents: Map<string, string>; news: string } | null }
  const nodes = new Map<string, Node>();
  /** What the chats that do not talk have new, by server: seen from how their status changed. */
  const others = new Map<string, Msg[]>(), before = new Map<string, string>();
  let told = 0;
  const note = (server: string, pane: string, status: string) => {
    const key = `${server} ${pane}`, was = before.get(key);
    before.set(key, status);
    if (was === undefined || was === status) return;
    const list = (others.get(server) ?? []).filter((x) => x.pane_id !== pane || x.what !== "ask");
    const item = (what: string) => ({ pane_id: pane, session: o.session(pane) ?? pane, what, id: `other-${++told}`, at: Date.now(), main: false, started_by: null, started_by_bot: null });
    others.set(server, status === "blocked" ? [...list, item("ask")] : was === "working" ? [...list, item("reply")] : list);
  };
  const isTalking = (server: string, pane: string) => pane === o.talks.pane && (server === o.talks.server || server.startsWith("mixed/"));

  const stage = (s: Server): string => {
    if (s.kind !== "deck-server") return "none";
    if (s.id === "mixed/elder" || (o.scene === "older" && s.id === o.talks.server)) return "older";
    if (s.id === "mixed/far" || (o.scene === "offline" && s.id === o.talks.server) || s.status.state === "offline") return "offline";
    if (o.scene === "stale" && s.id === o.talks.server) { const t = Date.now() - since; return t < 6000 ? "stale" : t < 9000 ? "syncing" : "live"; }
    return "live";
  };

  const view = (s: Server) => {
    const state = stage(s), live = state === "live" || state === "older";
    let tree: TreeLike | null = null;
    try { tree = o.tree(s.id); } catch { /* down: nothing is known of it */ }
    const agents: Record<string, unknown> = {};
    for (const p of state === "none" ? [] : tree?.panes ?? []) {
      if (!p.agent) continue;
      const role = tree?.roles?.find((r) => r.pane_id === p.pane_id), talking = isTalking(s.id, p.pane_id);
      const status = talking ? chat.status : ["working", "blocked"].includes(p.agent_status ?? "") ? p.agent_status! : "idle";
      if (state === "live" && !talking) note(s.id, p.pane_id, status);
      agents[p.pane_id] = {
        pane_id: p.pane_id, away: false, session: talking ? chat.session ?? o.talks.session : o.session(p.pane_id), connected: live, status,
        model: talking ? chat.model : null, mode: talking ? chat.mode : null, host: state === "older" ? null : { state: "running", detail: null },
        main: role?.main === true, started_by: role?.started_by ?? null, started_by_bot: null, failed: role?.failed === true,
        asks: talking ? chat.asks.map(({ input, ...k }) => (live || chat.whole.has(k.request_id) ? { ...k, input, answerable: live } : { ...k, more: true, answerable: false })) : [],
        notes: [], dirs: state === "older" ? null : { commands: "c0ffee", models: "beef" },
      };
    }
    return {
      status: { state, error: state === "offline" ? s.status.error ?? "ssh: no answer within 20s" : null, as_of_ms: ["stale", "syncing", "offline"].includes(state) ? seen : null, epoch: state === "live" ? "stand-in" : null,
        missing: state === "older" ? ["auth", "notes", "models", "commands", "news"] : [] },
      tree: state === "none" || state === "older" ? null : tree, agents, news: state === "live" ? [...(s.id === o.talks.server ? chat.news : []), ...(others.get(s.id) ?? [])] : [],
    };
  };
  const kept = (v: ReturnType<typeof view>) => ({ status: JSON.stringify(v.status), tree: JSON.stringify(v.tree), agents: new Map(Object.entries(v.agents).map(([k, x]) => [k, JSON.stringify(x)])), news: JSON.stringify(v.news) });
  const copy = <T,>(x: T): T => JSON.parse(JSON.stringify(x)) as T;

  function tell(s: Server) {
    const node = nodes.get(s.id);
    if (!node) return;
    if (node.waits) { node.dirty = true; return; }
    node.dirty = false;
    const v = view(s), now = kept(v), was = node.sent;
    const agents: Record<string, unknown> = {};
    for (const [pane, x] of now.agents) if (was?.agents.get(pane) !== x) agents[pane] = v.agents[pane];
    for (const pane of was?.agents.keys() ?? []) if (!now.agents.has(pane)) agents[pane] = null;
    const e: Record<string, unknown> = { server: s.id, n: node.n + 1, status: v.status };
    if (now.tree !== (was?.tree ?? "null")) e.tree = v.tree;
    if (Object.keys(agents).length) e.agents = agents;
    if (now.news !== (was?.news ?? "[]")) e.news = v.news;
    if (Object.keys(e).length === 3 && now.status === was?.status) return;
    if (was && v.status.state === "live") {
      const opened = [...now.agents.keys()].filter((p) => !was.agents.has(p));
      if (opened.length && JSON.parse(was.status).state === "live") e.opened = opened;
    }
    node.n++; node.sent = now; node.waits = true;
    o.emit("deck://node", copy(e));
  }

  const later = (work: () => void) => setTimeout(work, 5);
  const each = (server?: string) => { for (const s of o.servers()) if (s.connected && (!server || s.id === server || s.id.startsWith("mixed/"))) later(() => tell(s)); };
  /** Servers were linked or left. */
  function sync() {
    const now = new Set(o.servers().filter((s) => s.connected).map((s) => s.id));
    for (const id of [...nodes.keys()]) if (!now.has(id)) nodes.delete(id);
    for (const id of now) if (!nodes.has(id)) nodes.set(id, { n: 0, waits: false, dirty: false, sent: null });
    each();
  }
  if (o.scene === "stale") for (const ms of [6100, 9100]) setTimeout(() => each(), ms);

  // ---- the chat on screen -------------------------------------------------------
  let open: { gen: number; server: string; pane: string; n: number } | null = null;
  let gen = 0;
  const older = (server: string) => { const s = o.servers().find((x) => x.id === server); return !!s && stage(s) === "older"; };
  const lines = (list: unknown[]) => { if (open) o.emit("deck://chat", copy({ gen: open.gen, n: ++open.n, server: open.server, pane_id: open.pane, older: older(open.server), lines: list })); };
  const subscribed = (e: { seq: number; msg: Msg }) => ({ event: "deck.agent.event", data: { pane_id: o.talks.pane, epoch: "fake", ...e } });

  return {
    sync, changed: each,
    /** One message of the talking chat's `claude`. */
    say(msg: Msg) {
      const e = { seq: ++chat.seq, msg };
      chat.log.push(e);
      const r = (msg.request ?? {}) as Msg, id = String(msg.request_id ?? "");
      if (msg.type === "control_request") {
        chat.asks.push({ request_id: id, tool: String(r.tool_name), title: null, description: r.description, suggestions: r.permission_suggestions, tool_use_id: r.tool_use_id, input: r.input });
        chat.news.push({ pane_id: o.talks.pane, session: o.talks.session, what: "ask", id, main: false, started_by: null, started_by_bot: null });
        chat.status = "blocked";
      } else if (msg.type === "deck_resolved") {
        chat.asks = chat.asks.filter((k) => k.request_id !== id); chat.news = chat.news.filter((x) => x.id !== id); chat.status = "working";
      } else if (msg.type === "result") {
        chat.asks = []; chat.status = "idle";
        chat.news.push({ pane_id: o.talks.pane, session: o.talks.session, what: "reply", id: `reply-${e.seq}`, at: Date.now(), main: false, started_by: null, started_by_bot: null });
      } else if (msg.type === "deck_settings") {
        if ("model" in msg) chat.model = (msg.model as string | null) ?? null;
        if (msg.permission_mode) chat.mode = String(msg.permission_mode);
      } else if (msg.subtype === "init") { chat.session = String(msg.session_id); chat.model = String(msg.model); chat.mode = String(msg.permissionMode); }
      else if (msg.type === "user" || msg.type === "stream_event") chat.status = "working";
      if (open && isTalking(open.server, open.pane) && o.scene !== "offline" && open.server !== "mixed/far") {
        if (older(open.server)) lines([subscribed(e)]);
        else if (drawn(msg)) lines([{ event: "deck.chat.event", data: e }]);
      }
      each(o.talks.server);
    },
    /** Answers the commands of the node side; `undefined`: not one of them. */
    call(cmd: string, a: Record<string, unknown>): unknown {
      const server = String(a.server ?? "");
      switch (cmd) {
        case "node_state": return o.servers().filter((s) => s.connected).map((s) => {
          const node = nodes.get(s.id) ?? { n: 0, waits: false, dirty: false, sent: null };
          nodes.set(s.id, node);
          const v = view(s);
          node.n++; node.sent = kept(v); node.waits = false;
          return copy({ server: s.id, n: node.n, ...v });
        });
        case "node_ack": {
          const node = nodes.get(server), s = o.servers().find((x) => x.id === server);
          if (node && node.n === a.n) { node.waits = false; if (node.dirty && s) later(() => tell(s)); }
          return null;
        }
        case "node_told": {
          const ids = new Set((a.items as { id: string }[]).map((x) => x.id));
          chat.news = chat.news.filter((x) => !ids.has(String(x.id)));
          others.set(server, (others.get(server) ?? []).filter((x) => !ids.has(String(x.id))));
          each(server);
          return null;
        }
        case "node_dir": { const d = DIRS[String(a.hash)]; if (!d) throw new Error("no such list"); return { hash: a.hash, ...d }; }
        case "node_ask": { chat.whole.add(String(a.requestId)); each(server); return copy(chat.asks.find((k) => k.request_id === a.requestId) ?? null); }
        case "lanes_get": return o.servers().filter((s) => s.connected && s.machine).flatMap((s) => [
          { machine: s.machine, lane: "talk", state: "up", error: null },
          { machine: s.machine, lane: "feed", state: o.scene === "mixed" ? "through_talk" : "up", error: o.scene === "mixed" ? "MaxSessions is 1" : null }]);
        case "chat_open": {
          open = { gen: ++gen, server, pane: String(a.paneId), n: 0 };
          const mine = open, talking = isTalking(server, open.pane);
          setTimeout(() => {
            if (open !== mine || o.scene === "offline" || server === "mixed/far") return;
            if (older(server)) lines([{ id: "s", result: { pane_id: mine.pane, epoch: "fake", connected: true, status: "idle", session_id: talking ? o.talks.session : o.session(mine.pane) } }, ...(talking ? chat.log.map(subscribed) : [])]);
            else lines([{ id: "c", result: { protocol: 1, pane_id: mine.pane } }, { event: "deck.chat.snapshot", data: { pane_id: mine.pane, epoch: "fake", seq: talking ? chat.seq : 0, resumed: false, meter: {}, events: talking ? chat.log.filter((e) => drawn(e.msg)) : [] } }]);
          }, 60);
          return open.gen;
        }
        case "chat_close": if (open?.gen === a.gen) open = null; return null;
        case "chat_ack": return null;
        default: return undefined;
      }
    },
  };
}

/**
 * `?history=elided`: a transcript whose page leaves out a long text, a
 * picture and a whole line; `?history=gap`: what is read after the first page
 * begins past its end (more was written than one page holds).
 */
export function historyScene(kind: string | null, session: string, grew: (len: number) => void) {
  if (kind !== "elided" && kind !== "gap") return null;
  const at = (min: number) => new Date(Date.now() - min * 60_000).toISOString();
  const user = (n: number, content: unknown) => JSON.stringify({ type: "user", uuid: `u${n}`, timestamp: at(60 - n), message: { role: "user", content } });
  const agent = (n: number, content: unknown[]) => JSON.stringify({ type: "assistant", uuid: `a${n}`, timestamp: at(60 - n), message: { id: `m${n}`, role: "assistant", content } });
  const text = (n: number, words: string) => agent(n, [{ type: "text", text: words }]);
  const png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
  const long = Array.from({ length: 900 }, (_, i) => `line ${i + 1} of a long log`).join("\n");
  const line = text(9, "This whole line was left out of the page.");
  const parts = new Map([[1000, png], [2000, long], [3000, line]]);
  const left = (offset: number, what: string) => ({ deck_elided: { offset, bytes: parts.get(offset)!.length, kind: what, ...(what === "text" ? { head: parts.get(offset)!.slice(0, 512) } : {}) } });
  const page = (start: number, end: number, len: number, lines: string[], more = false) => ({ session_id: session, path: "", start, end, len, lines, more, reset: false });
  const elided = [
    user(1, [{ type: "text", text: "what is on this picture?" }, { type: "image", source: { type: "base64", media_type: "image/png", data: left(1000, "image") } }]),
    text(2, "One pixel."),
    agent(3, [{ type: "tool_use", id: "t1", name: "Bash", input: { command: "make" } }]),
    user(4, [{ type: "tool_result", tool_use_id: "t1", content: left(2000, "text") }]),
    JSON.stringify(left(3000, "line")),
    text(10, "That is all of the log."),
  ];
  if (kind === "gap") setTimeout(() => grew(900_000), 5000);
  return {
    read: (from: number) => (kind === "elided" ? page(0, 5000, 5000, from ? [] : elided)
      : !from ? page(100_000, 200_000, 200_000, [user(1, "before the gap"), text(2, "The last message of the first page.")])
      : page(from >= 900_000 ? from : 700_000, 900_000, 900_000, from >= 900_000 ? [] : [text(8, "Much was written meanwhile; this is the newest page."), text(9, "Scroll back to load what is before it.")])),
    before: (end: number) => { const n = Math.max(0, end - 100_000); return page(n, end, 900_000, [text(100 + n / 1000, `An older page, from ${n}.\n\nWith a second paragraph,\n\nand a third.`)]); },
    part: (offset: number) => { const p = parts.get(offset); if (p === undefined) throw new Error("the file has changed"); return p; },
  };
}
