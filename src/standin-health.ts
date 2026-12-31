/**
 * The browser stand-in's System Health (src/tauri.ts): `health_view` on made-up
 * figures, by the contract of src/health-rpc.ts.
 *
 * `?health=` with one of: `ok`, `cpu`, `swap`, `disk`, `queue`, `handler`, `ui`,
 * `transport` (slow way, side not known), `net_here`, `mixed` (two at once and one
 * that is over), `stale` (the link is gone, the data are old), `early` (only the
 * brief), `old` (a server without it), `away`, `empty`, `never` (no answer),
 * `many` (long names, many events). Test hook: `window.__deckHealth` (what was asked).
 */
import { PLACES, type CallsShown, type Cover, type EventShown, type Fact, type Finding, type Group, type Kind, type Line, type Part, type Place, type Proc, type Shown, type Side, type StationState, type Top, type View } from "./health-rpc";

const S = 1000, MIN = 60 * S, MB = 1024 * 1024;
type Pair = [mean: number | null, max: number | null];
/** The same figure at the same time, whenever it is asked for: between 0 and 1. */
const wave = (i: number, k: number) => { const x = Math.sin(i * 12.9898 + k * 78.233) * 43758.5453; return x - Math.floor(x); };
const long = "a-program-with-a-name-that-is-a-good-deal-longer-than-any-column-was-ever-meant-to-hold";

export function healthScene(kind: string) {
  const is = (...k: string[]) => k.includes(kind);
  const asked: { cmd: string; args: unknown }[] = [];
  if (typeof window !== "undefined") (window as unknown as { __deckHealth?: unknown[] }).__deckHealth = asked;
  let until: number | null = null;

  const view = (range: number, now: number): View => {
    const step = range <= 15 * MIN ? 10 * S : range <= 60 * MIN ? 30 * S : range <= 1440 * MIN ? 15 * MIN : 2 * 60 * MIN;
    const to = Math.floor(now / step) * step, from = to - range, n = Math.round(range / step);
    const known = !is("away", "old", "empty");
    /** The trouble: 4 minutes, or a few points where these are longer than that. */
    const began = to - Math.max(4 * MIN, 4 * step), early = to - Math.max(9 * MIN, 9 * step), over = to - Math.max(6.5 * MIN, 6 * step);
    const inTrouble = (at: number) => at >= began, before = (at: number) => at >= early && at < over;
    const gone = (side: Side, at: number) => side !== "desk" && (is("stale", "early") ? at >= to - Math.max(3 * MIN, 3 * step) : Math.abs(at - (from + range * 0.3)) < range * 0.03);

    const line = (side: Side, col: string, k: number, base: number, sway: number, bad?: (at: number, r: number) => number | null, peak = 1.35): Line => {
      const pts = Array.from({ length: n }, (_, i): Pair => {
        const at = from + i * step, r = wave(i, k);
        if (!known || gone(side, at)) return [null, null];
        const m = bad?.(at, r) ?? base + sway * r;
        return [Math.round(m), Math.round(m * (1 + (peak - 1) * wave(i, k + 50)))];
      });
      return { side, col, mean: pts.map((p) => p[0]), max: pts.map((p) => p[1]) };
    };
    const when = (on: boolean, v: (r: number) => number) => (at: number, r: number) => (on && inTrouble(at) ? v(r) : null);
    const cap = (l: Line, top: number): Line => ({ ...l, max: l.max.map((x) => (x === null ? null : Math.min(top, x))) });
    const total = 32_768;
    const lines: Line[] = [
      cap(line("node", "cpu_pm", 1, 180, 130, (at, r) => (is("cpu", "mixed", "early", "many", "stale") && inTrouble(at) ? 950 + 40 * r : is("swap") && inTrouble(at) ? 610 + 150 * r : null)), 1000),
      cap(line("desk", "cpu_pm", 2, 90, 60, when(is("ui"), (r) => 330 + 90 * r)), 1000),
      line("node", "mem_avail_mib", 3, 19_800, 500, (at, r) => (is("swap", "mixed") && (is("mixed") ? before(at) : inTrouble(at)) ? 420 + 300 * r : null), 1.02),
      line("desk", "mem_avail_mib", 4, 7_400, 200, undefined, 1.02),
      line("node", "swap_in_bs", 5, 0, 0, (at, r) => (is("swap", "mixed") && (is("mixed") ? before(at) : inTrouble(at)) ? (38 + 22 * r) * MB : null)),
      line("node", "swap_out_bs", 6, 0, 0, (at, r) => (is("swap", "mixed") && (is("mixed") ? before(at) : inTrouble(at)) ? (17 + 14 * r) * MB : null)),
      line("desk", "swap_in_bs", 7, 0, 0), line("desk", "swap_out_bs", 8, 0, 0),
      line("node", "disk_lat_us", 9, 700, 900, when(is("disk", "swap"), (r) => (is("disk") ? 310_000 + 190_000 * r : 42_000 + 30_000 * r))),
      line("desk", "disk_lat_us", 10, 300, 400),
      line("link", "rtt_us", 11, 41_000, 9_000, when(is("transport", "net_here", "mixed"), (r) => 620_000 + 540_000 * r)),
      line("link", "out_oldest_ms", 12, 2, 12, when(is("transport", "net_here"), (r) => 1400 + 2400 * r)),
      line("node", "q_oldest_ms", 13, 0, 20, when(is("queue"), (r) => 9_000 + 8_000 * r)),
      line("desk", "ui_lag_ms", 14, 3, 14, when(is("ui"), (r) => 900 + 1200 * r)),
    ];

    const proc = (o: Partial<Proc>): Proc => ({ kind: "other", procs: 1, cpu_pm: 0, rss_kib: 0, rd_bs: 0, wr_bs: 0, ...o });
    const hot = is("cpu", "mixed", "early", "many", "stale");
    const builder = proc({ kind: "agent", pane: "w1:p1", session: "s-1", procs: 14, cpu_pm: hot ? 6120 : 240, rss_kib: 3_900_000, rd_bs: 5 * MB, wr_bs: 11 * MB });
    const nodeProcs = [
      builder,
      proc({ kind: "agent", pane: "w1:p2", session: "s-2", procs: 3, cpu_pm: 310, rss_kib: is("swap", "mixed") ? 21_400_000 : 1_240_000, rd_bs: 120_000, wr_bs: 40_000 }),
      proc({ kind: "own", procs: 2, cpu_pm: is("handler") ? 890 : 38, rss_kib: 164_000, rd_bs: 0, wr_bs: 21_000 }),
      proc({ name: is("many") ? long : "indexer", procs: 4, cpu_pm: 760, rss_kib: 820_000, rd_bs: is("disk") ? 164 * MB : 2 * MB, wr_bs: is("disk") ? 88 * MB : 300_000 }),
      proc({ name: "database", procs: 9, cpu_pm: 120, rss_kib: 2_100_000, rd_bs: null, wr_bs: null }),
      proc({ kind: "agent", pane: "w9:p9", session: "s-9", cpu_pm: 45, rss_kib: 610_000 }),
      ...(is("many") ? Array.from({ length: 6 }, (_, i) => proc({ name: `${long}-${i + 1}`, cpu_pm: 30 - i, rss_kib: 90_000 - i * 9000, rd_bs: 4000 - i * 100 })) : []),
    ];
    const lead = (list: Proc[], by: (p: Proc) => number | null) => list.map((p, i) => [by(p) ?? -1, i]).sort((a, b) => b[0] - a[0]).slice(0, 10).map(([, i]) => i);
    const top = (list: Proc[], seen: number, hidden: number): Top => ({ at: to, span: 15 * S, list, cpu: lead(list, (p) => p.cpu_pm), rss: lead(list, (p) => p.rss_kib), io: lead(list, (p) => (p.rd_bs === null ? null : p.rd_bs + (p.wr_bs ?? 0))), seen, hidden });
    const deskProcs = [
      proc({ kind: "own", procs: 6, cpu_pm: is("ui") ? 1040 : 62, rss_kib: 412_000, rd_bs: 0, wr_bs: 9000 }),
      proc({ name: "browser.exe", procs: 31, cpu_pm: 420, rss_kib: 3_300_000, rd_bs: 60_000, wr_bs: 410_000 }),
      proc({ name: "editor.exe", procs: 8, cpu_pm: 95, rss_kib: 1_500_000, rd_bs: 12_000, wr_bs: 2000 }),
    ];

    const shown = (side: Side, col: string, value: number, limit?: number): Shown => ({ side, col, value, ...(limit === undefined ? {} : { limit }) });
    const found = (k: Kind, place: Place, side: Side, facts: Shown[], or: Kind[], o: Partial<Finding> = {}): Finding => ({ kind: k, place, side, sure: "likely", began, ended: null, facts, or, ...o });
    const findings: Finding[] = [];
    if (hot) findings.push(is("early")
      ? found("cpu", "server", "node", [shown("link", "b_cpu_pm", 970, 900)], ["handler"], { sure: "early" })
      : found("cpu", "server", "node", [shown("node", "cpu_pm", 970, 900), shown("node", "load_c", 2140, 800), shown("node", "psi_cpu_pm", 610)], ["handler"], { lead: builder, sure: is("stale") ? "possible" : "likely" }));
    if (is("swap")) findings.push(found("memory", "server", "node", [shown("node", "swap_in_bs", 51 * MB, 4 * MB), shown("node", "psi_mem_pm", 380, 100), shown("node", "mem_avail_mib", 510, 1638), shown("node", "swap_used_mib", 11_200)], ["disk_slow"], { lead: nodeProcs[1] }));
    if (is("disk")) findings.push(found("disk_slow", "server", "node", [shown("node", "disk_lat_us", 480_000, 100_000), shown("node", "disk_queue_c", 3100, 400), shown("node", "psi_io_pm", 720, 200), shown("node", "disk_busy_pm", 1000)], ["memory"], { lead: nodeProcs[3] }));
    if (is("queue")) findings.push(found("queue", "queues", "node", [shown("node", "q_oldest_ms", 14_800, 5000), shown("node", "q_bytes", 7_300_000), shown("node", "q_merged", 2140), shown("node", "write_blocked_ms", 4200)], ["transport", "ui"]));
    if (is("handler")) findings.push(found("handler", "server", "node", [shown("node", "calls_oldest_ms", 9400, 3000), shown("node", "calls_open", 23)], ["disk_slow"], { sure: "possible" }));
    if (is("ui")) findings.push(found("ui", "window", "desk", [shown("desk", "ui_lag_ms", 1940, 250), shown("desk", "ui_paint_ms", 610, 200)], ["cpu"]));
    if (is("transport", "mixed")) findings.push(found("transport", "transport", "link", [shown("link", "rtt_us", 1_100_000, 400_000), shown("link", "beats_missed", 2), shown("link", "out_oldest_ms", 3600, 2000)], ["net", "queue"], { sure: "possible", net: "unknown" }));
    if (is("net_here")) findings.push(found("net", "transport", "link", [shown("desk", "net_err", 214, 20), shown("desk", "net_drop", 96, 20), shown("node", "net_err", 0), shown("link", "rtt_us", 1_100_000, 400_000)], ["transport"], { net: "here" }));
    if (is("mixed", "many")) findings.push(found("memory", "server", "node", [shown("node", "swap_in_bs", 44 * MB, 4 * MB), shown("node", "psi_mem_pm", 290, 100)], ["disk_slow"], { began: early, ended: over, lead: nodeProcs[1] }));
    if (is("many")) for (let i = 1; i < 8; i++) findings.push(found("disk_slow", "server", "node", [shown("node", "disk_lat_us", 210_000 + i * 9000, 100_000)], ["memory"], { began: from + (range * i) / 12, ended: from + (range * i) / 12 + range / 40, lead: nodeProcs[3], sure: "possible" }));

    const event = (side: Side, k: Kind, at: number, ended: number | null, facts: Fact[] = [], again = 0): EventShown => ({ side, id: `r1/${k}-${Math.round((at - from) / S)}`, kind: k, began: at, peak: at + 30 * S, ended, again, facts });
    const events: EventShown[] = known ? [
      event("node", "started", from + range * 0.08, from + range * 0.08),
      event("link", "reconnected", from + range * 0.33, from + range * 0.33),
      event("node", "agents", began - step, began - step),
      ...findings.map((f) => event(f.side, f.kind, f.began, f.ended, f.facts.map(({ side: _, ...x }) => x), f.kind === "cpu" ? 2 : 0)),
      ...(is("many") ? Array.from({ length: 24 }, (_, i) => event("node", "agents", from + range * (0.4 + i * 0.02), from + range * (0.4 + i * 0.02))) : []),
    ] : [];

    const cover = (side: Side): Cover => {
      const old = is("stale") && side !== "desk", none = !known || (is("early") && side === "node");
      const gaps: [number, number][] = [];
      if (known && side !== "desk") for (let i = 0, a = -1; i <= n; i++) { const g = i < n && gone(side, from + i * step); if (g && a < 0) a = i; if (!g && a >= 0) { gaps.push([from + a * step, from + i * step]); a = -1; } }
      return {
        side, age_ms: none ? null : old ? 185_000 : side === "desk" ? 1200 : side === "link" ? 6000 : 3400, stale: old, every_ms: none ? null : side === "link" ? 15 * S : until !== null && until > now && side === "node" ? S : 5 * S,
        gaps, loading: is("early") && side === "node",
        caps: side === "desk" ? { load_c: "unsupported", psi_mem_pm: "unsupported" } : side === "node" ? { net_drop: "denied" } : {},
        fixed: side === "link" ? {} : { cores: side === "node" ? 8 : 16, mem_total_mib: side === "node" ? total : 16_384 },
      };
    };

    const worst = (p: Place): StationState => {
      if (!known) return "unknown";
      if ((is("stale") && p !== "desk" && p !== "window")) return "unknown";
      if (is("early") && p === "queues") return "unknown";
      return findings.some((f) => f.ended === null && f.place === p) ? (is("transport", "handler", "mixed") && p !== "server" ? "slow" : "bad") : "ok";
    };
    const last = (side: Side, col: string) => { const l = lines.find((x) => x.side === side && x.col === col)!; for (let i = n - 1; i >= 0; i--) if (l.max[i] !== null) return l.max[i]!; return 0; };
    const facts: Record<Place, () => Shown[]> = {
      desk: () => [shown("desk", "cpu_pm", last("desk", "cpu_pm")), shown("desk", "mem_avail_mib", last("desk", "mem_avail_mib"))],
      transport: () => [shown("link", "rtt_us", last("link", "rtt_us")), is("net_here") ? shown("desk", "net_err", 214) : shown("link", "beats_missed", is("transport", "mixed") ? 2 : 0)],
      queues: () => [shown("link", "out_oldest_ms", last("link", "out_oldest_ms")), shown("node", "q_oldest_ms", last("node", "q_oldest_ms"))],
      server: () => (is("early") ? [shown("link", "b_cpu_pm", 970), shown("link", "b_mem_avail_pm", 610)] : is("disk") ? [shown("node", "disk_lat_us", 480_000), shown("node", "cpu_pm", last("node", "cpu_pm"))] : is("handler") ? [shown("node", "calls_oldest_ms", 9400), shown("node", "cpu_pm", last("node", "cpu_pm"))] : [shown("node", "cpu_pm", last("node", "cpu_pm")), shown("node", "mem_avail_mib", last("node", "mem_avail_mib"))]),
      window: () => [shown("desk", "ui_lag_ms", last("desk", "ui_lag_ms")), shown("desk", "ui_paint_ms", is("ui") ? 610 : 11)],
    };

    const calls: CallsShown[] = [];
    const call = (group: Group, count: number, parts: Partial<Record<Part, number>>, bad: Partial<CallsShown> = {}) => {
      const put = (side: Side, part: Part, us: number, o: Partial<CallsShown> = {}) => calls.push({ side, group, part, n: count, mean_us: us, p95_us: count < 5 ? null : Math.round(us * 2.4), p99_us: count < 5 ? null : Math.round(us * 3.1), max_us: Math.round(us * 4), timeouts: 0, cancelled: 0, errors: 0, unsplit: 0, ...o });
      const whole = Object.values(parts).reduce((a, b) => a + b, 0);
      for (const [part, us] of Object.entries(parts)) put("link", part as Part, us);
      put("link", "whole", whole, bad);
      const serve = parts.serve ?? 0;
      if (serve) { put("node", "wait", Math.round(serve * 0.2)); put("node", "run", Math.round(serve * 0.7)); put("node", "write", Math.round(serve * 0.1)); }
    };
    if (known) {
      const slow = is("handler") ? 14 : hot ? 5 : 1, way = is("transport", "net_here", "mixed") ? 16 : 1;
      call("open", 38, { slot: 1200, dial: 0, send: 2100, serve: 61_000 * slow, out: 9000, credit: 6000 * way, rest: 44_000 * way, parse: 5200 });
      call("act", 21, { slot: 200, dial: 0, send: 900, serve: 12_000 * slow, out: 400, credit: 0, rest: 41_000 * way, parse: 300 });
      call("state", 412, { slot: 5200, dial: 300, send: 800, serve: 7400 * slow, out: 2600, credit: 900, rest: 42_000 * way, parse: 2100 }, { timeouts: is("transport") ? 3 : 0 });
      call("git", 3, { slot: 400, dial: 0, send: 700, serve: 1_900_000, out: 300, credit: 0, rest: 43_000, parse: 200 });
      call("files", 9, { slot: 900, dial: 212_000, send: 890_000, serve: 21_000, out: 300, credit: 340_000 * way, rest: 40_000, parse: 200 }, { cancelled: 1 });
      if (!is("early")) calls.push({ side: "link", group: "accounts", part: "whole", n: 12, mean_us: 84_000, p95_us: 190_000, p99_us: 210_000, max_us: 230_000, timeouts: 0, cancelled: 0, errors: 0, unsplit: 12 });
    }

    return {
      v: 1, now, from, to, step, support: is("old") ? "old" : is("away") ? "away" : "yes", connected: !is("stale", "away"), early: is("early"),
      detail_until: until !== null && until > now ? until : null,
      cover: (["node", "link", "desk"] as const).map(cover),
      chain: PLACES.map((place) => ({ place, state: worst(place), facts: known ? facts[place]() : [] })),
      findings, lines, calls,
      queues: known && is("transport", "net_here", "queue") ? [{ prio: 1, n: 2, bytes: 48_000, oldest_ms: 900, in_bs: 9000, out_bs: 4000 }, { prio: 3, n: 1, bytes: 3_400_000, oldest_ms: 3600, in_bs: null, out_bs: 61_000 }] : [],
      events, top_node: known && !is("early") ? top(nodeProcs, 214, is("many") ? 31 : 0) : null, top_desk: known ? top(deskProcs, 187, 12) : null,
    };
  };

  return {
    view,
    call: async (cmd: string, args: Record<string, unknown>): Promise<unknown> => {
      asked.push({ cmd, args });
      if (cmd === "health_cancel" || cmd === "health_window") return null;
      if (cmd === "health_detail") { until = args.on ? Date.now() + 5 * MIN : null; return { until }; }
      if (is("never")) return new Promise(() => {});
      await new Promise((r) => setTimeout(r, 30));
      if (is("fail")) throw new Error("the store of this computer could not be read");
      return view(Number(args.range), Date.now());
    },
  };
}
