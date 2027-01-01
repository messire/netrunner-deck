/**
 * System Health on Deck's side (#169): what the answer of `health_view` says in
 * words, its figures and the geometry of its charts. Pure; asking is
 * healthLoad.ts, the screen components/HealthView.tsx. What is slow is decided
 * in Rust (deck-health); here nothing is judged but one thing: data that are
 * missing or old are never shown as good.
 */
import { wording } from "./lexicon/copy";
import { PLACES, type CallsShown, type Cover, type EventShown, type Finding, type Group, type Kind, type Part, type Place, type Proc, type Shown, type Side, type StationState, type Top, type View } from "./health-rpc";

const S = 1000, MIN = 60 * S, H = 60 * MIN, DAY = 24 * H;
export const RANGES = { "15m": 15 * MIN, "1h": H, "24h": DAY, "7d": 7 * DAY } as const;
export type Range = keyof typeof RANGES;
export const RANGE_IDS = Object.keys(RANGES) as Range[];
/** A view is asked for every 5 s; one that is this old is not of now any more. */
export const LATE_MS = 16 * S;
export const DASH = "—";

// ---- figures ----------------------------------------------------------------------------------------

const short = (n: number) => (n >= 100 || Number.isInteger(n) ? String(Math.round(n)) : n >= 10 ? n.toFixed(1).replace(/\.0$/, "") : n.toFixed(n < 0.1 ? 2 : 1).replace(/\.?0+$/, ""));
const bytes = (n: number) => {
  let i = 0, x = n;
  while (x >= 1000 && i < 4) { x /= 1024; i++; }
  return `${short(i ? x : Math.round(x))} ${["B", "KB", "MB", "GB", "TB"][i]}`;
};
/** A short time as measured: `0.6 ms`, `480 ms`, `1.9 s`. */
const lag = (ms: number) => (ms < 1000 ? `${ms >= 10 ? Math.round(ms) : short(ms)} ms` : ms < 2 * MIN ? `${short(ms / S)} s` : span(ms));
/** A time of the clock: `40 s`, `4 min`, `1 h 5 min`, `2 d 3 h`. */
export function span(ms: number): string {
  const s = Math.max(0, Math.round(ms / S));
  if (s < 90) return `${s} s`;
  const m = Math.round(s / 60);
  if (m < 90) return `${m} min`;
  const h = Math.floor(m / 60);
  if (h < 48) return m % 60 ? `${h} h ${m % 60} min` : `${h} h`;
  return h % 24 ? `${Math.floor(h / 24)} d ${h % 24} h` : `${h / 24} d`;
}

/** What this Deck has no word for, by its own name. */
const plain = (name: string) => name.replaceAll("_", " ");
/** `run_us.open`: the figure of one group of requests, its column and the group. */
const splitCol = (col: string): [string, string | undefined] => { const i = col.indexOf("."); return i < 0 ? [col, undefined] : [col.slice(0, i), col.slice(i + 1)]; };

/** A figure with its unit, which is the end of its column's name. `null` is a dash, never 0. */
export function figure(col: string, v: number | null | undefined): string {
  if (v == null) return DASH;
  const unit = /_(pm|us|ms|bs|kib|mib|bytes|flying|c)$/.exec(splitCol(col)[0])?.[1];
  switch (unit) {
    case "pm": return v > 0 && v < 10 ? "<1%" : `${Math.round(v / 10)}%`;
    case "us": return lag(v / 1000);
    case "ms": return lag(v);
    case "bs": return `${bytes(v)}/s`;
    case "kib": return bytes(v * 1024);
    case "mib": return bytes(v * 1024 * 1024);
    case "bytes": case "flying": return bytes(v);
    case "c": return short(v / 100);
    default: return v.toLocaleString("en-US");
  }
}
/** What a column is called; one this Deck does not know by its own name. */
export function colName(col: string): string {
  const [of, group] = splitCol(col), name = wording.health.cols[of] ?? plain(of.replace(/_(pm|us|ms|bs|kib|mib|c)$/, ""));
  return group ? wording.health.colOf(groupName(group), name) : name;
}
export const colAbout = (col: string): string | undefined => wording.health.about[splitCol(col)[0]];
export const groupName = (group: string): string => wording.health.group[group] ?? plain(group);
export const placeName = (place: string): string => wording.health.place[place] ?? plain(place);

/** `CPU 97% (limit 90%)`. */
export const factText = (f: { col: string; value: number; limit?: number }): string =>
  `${colName(f.col)} ${figure(f.col, f.value)}${f.limit == null ? "" : ` (${wording.health.limit(figure(f.col, f.limit))})`}`;

/** Why a figure is not known. */
export function whyNone(cover: Cover | undefined, col: string): string {
  const no = wording.health.no, cap = cover?.caps[col];
  return cap ? no[cap] : cover?.side === "desk" && /^ui_/.test(col) ? no.hidden : no.none;
}

// ---- what is known ------------------------------------------------------------------------------------

export const coverOf = (v: View, side: Side): Cover | undefined => v.cover.find((c) => c.side === side);
/** Whose figures a station goes by. */
const SIDE_OF: Record<Place, Side> = { desk: "desk", transport: "link", queues: "link", server: "node", window: "desk" };

export const sideAt = (place: Place): Side => SIDE_OF[place];

const freshSide = (v: View, side: Side) => { const c = coverOf(v, side); return !!c && c.age_ms !== null && !c.stale; };

/** A station's state. One whose data are old, missing or late says so, whatever it was. */
export function stateOf(v: View, place: Place, late: boolean): StationState {
  const station = v.chain.find((x) => x.place === place), s = station?.state ?? "unknown", side = SIDE_OF[place];
  if (late) return "unknown";
  // The brief comes with the link: it can show trouble of the node, never that all is well there.
  if (v.early && side === "node") return s !== "ok" && station!.facts.some((f) => f.side === "link") && freshSide(v, "link") ? s : "unknown";
  if (!freshSide(v, side) || (!v.connected && side === "node")) return "unknown";
  // A lost link is known to be lost; it is only never known to be good.
  return !v.connected && s === "ok" && side === "link" ? "unknown" : s;
}
/** What a finding stands on is of now. */
export const freshFinding = (v: View, f: Finding, late: boolean): boolean => !late && freshSide(v, f.facts[0]?.side ?? f.side);
/** One line of a station: a figure, and for a part of a whole how much of it. */
export interface Reading extends Omit<Shown, "value"> {
  value: number | null;
  /** 0..100; `null`: not known now. Without it the figure has no whole: a time, a queue, a count. */
  pct?: number | null;
  /** Of now; an old one is shown as such. */
  fresh: boolean;
  /** Over its limit now. */
  hot: boolean;
}
/** How many figures of a station are shown as they come, the most telling first. */
const TOLD = 2;
/**
 * The figures of a station. The two machines begin with the same two, CPU and memory in use, so that they stand on the same
 * lines; after them, and elsewhere alone, what the station goes by. The queues end with their depth: it has no whole.
 */
export function readingsOf(v: View, place: Place, late: boolean): Reading[] {
  const facts = v.chain.find((x) => x.place === place)?.facts ?? [], side = SIDE_OF[place];
  const isFresh = (of: Side) => !late && freshSide(v, of) && (v.connected || of !== "node");
  const over = (f: Shown) => f.limit != null || v.findings.some((x) => x.ended === null && x.facts.some((y) => y.side === f.side && y.col === f.col && y.limit != null && (y.value < y.limit ? f.value <= y.limit : f.value >= y.limit)));
  const read = (f: Omit<Shown, "value"> & { value: number | null }): Reading => { const fresh = f.value !== null && isFresh(f.side); return { ...f, fresh, hot: fresh && over(f as Shown) }; };
  const part = (r: Reading): Reading => ({ ...r, pct: r.fresh ? r.value! / 10 : null });
  const told = facts.slice(0, TOLD).map(read);
  if (place === "queues") return v.connected && coverOf(v, "link")?.age_ms != null && !facts.some((f) => f.col === "out_bytes") ? [...told, read({ side: "link", col: "out_bytes", value: v.queues.reduce((a, q) => a + q.bytes, 0) })] : told;
  if (place !== "desk" && place !== "server") return told;
  const fact = (...cols: string[]) => facts.find((f) => cols.includes(f.col));
  const latest = (col: string) => { const l = v.lines.find((x) => x.side === side && x.col === col); return l ? newest({ side, col, v: l.mean, peak: null }) : null; };
  const free = fact("mem_avail_mib"), brief = fact("b_mem_avail_pm"), cpu = fact("cpu_pm", "b_cpu_pm");
  const used = brief ? 1000 - brief.value : usedPm(free?.value ?? latest("mem_avail_mib"), coverOf(v, side)?.fixed.mem_total_mib);
  const memory = read({ side: brief?.side ?? side, col: "mem_used_pm", value: used });
  return [
    part(read(cpu ?? { side, col: "cpu_pm", value: latest("cpu_pm") })), part({ ...memory, hot: memory.fresh && !!(free ?? brief) && over((free ?? brief)!) }),
    ...told.filter((f) => f.col !== cpu?.col),
  ];
}
/** Until when something that has no end is known to go on. */
export const seenUntil = (v: View, side: Side): number => Math.min(v.to, v.now - (coverOf(v, side)?.stale ? coverOf(v, side)!.age_ms ?? 0 : 0));

export interface Verdict {
  /**
   * `found`: findings that go on; `seen`: they did when last heard of; `clear`: all was measured, nothing found;
   * `partly`: nothing found, but not all is known; `unclear`: something is
   * slow and no rule says why; `unknown`: nothing can be said.
   */
  kind: "found" | "seen" | "clear" | "partly" | "unclear" | "unknown";
  /** What is not known, and why. */
  why: string[];
  /** Those without an end, the ones known to go on first. */
  now: Finding[];
  earlier: Finding[];
}

export function verdictOf(v: View, late: boolean): Verdict {
  const w = wording.health, why: string[] = [];
  if (late) why.push(w.why.late);
  if (!v.connected) why.push(w.why.lost);
  else if (v.early) why.push(w.why.early);
  for (const side of ["node", "link", "desk"] as const) {
    const c = coverOf(v, side);
    // Said already.
    if (!v.connected && side !== "desk" && v.support === "yes") continue;
    if (!c || c.age_ms === null) { if (!v.early || side !== "node") why.push(c?.loading ? w.why.loading(w.sideOf[side]) : w.why.noData(w.sideOf[side])); }
    else if (c.stale) why.push(w.why.stale(w.sideOf[side]));
  }
  const states = PLACES.map((p) => [p, stateOf(v, p, late)] as const);
  if (!why.length) for (const [p, s] of states) if (s === "unknown") why.push(w.missing(w.place[p]));
  const open = v.findings.filter((f) => f.ended === null), fresh = open.filter((f) => freshFinding(v, f, late)), now = [...fresh, ...open.filter((f) => !fresh.includes(f))];
  const earlier = v.findings.filter((f) => f.ended !== null).sort((a, b) => b.ended! - a.ended!);
  const known = states.filter(([, s]) => s !== "unknown").length;
  const kind = fresh.length ? "found" : now.length ? "seen" : !known ? "unknown" : states.some(([, s]) => s === "slow" || s === "bad") ? "unclear" : why.length ? (known >= 3 && v.connected && !late ? "partly" : "unknown") : "clear";
  return { kind, why, now, earlier };
}

/** `node: 12 s old · every 5 s · 2 gaps, 4 min missing`, its parts. `by`: how long ago the view came. */
export function coverText(c: Cover, by: number): { text: string; age: string; gaps: string; bad: boolean } {
  const w = wording.health;
  if (c.age_ms === null) { const none = c.loading ? w.loading : w.noneYet; return { text: none, age: none, gaps: "", bad: true }; }
  const missing = c.gaps.reduce((a, [from, to]) => a + to - from, 0);
  const list = (...x: (string | false | null)[]) => x.filter(Boolean).join(" · ");
  const age = list(w.age(span(c.age_ms + by)), c.every_ms !== null && w.every(span(c.every_ms))), gaps = list(!!c.gaps.length && w.gaps(c.gaps.length, span(missing)), c.loading && w.loading);
  return { text: list(age, gaps), age, gaps, bad: c.stale };
}

// ---- findings -------------------------------------------------------------------------------------------

/** Whose a process is: an agent by its chat's name when Deck knows it. */
export type NameOf = (p: Proc) => string | null;
export function procName(p: Proc, side: Side, nameOf: NameOf): string {
  const w = wording.health;
  return p.kind === "own" ? w.own[side] : p.kind === "agent" ? nameOf(p) ?? w.unnamed : p.name || DASH;
}

/** The figure a finding stands on: the CPU's own needs no name before it. */
const mainFigure = (f: Shown) => (f.col === "cpu_pm" || f.col === "b_cpu_pm" ? figure(f.col, f.value) : `${colName(f.col)} ${figure(f.col, f.value)}`);

export function whatText(kind: Kind, net?: Finding["net"]): string {
  const w = wording.health, what = w.found[kind] ?? plain(kind);
  return net && (kind === "transport" || kind === "net") ? `${what}, ${w.net[net]}` : what;
}

/** The sentence: `Node alpha: CPU overloaded, build leads, 97% for 4 min`. */
export function sentence(f: Finding, now: number, node: string, nameOf: NameOf): string {
  const w = wording.health, long = span((f.ended ?? now) - f.began);
  const main = f.facts[0] && mainFigure(f.facts[0]);
  return [
    `${w.who[f.side](node)}: ${whatText(f.kind, f.net)}`,
    f.lead && w.leads(procName(f.lead, f.side, nameOf)),
    main ? (f.ended === null ? w.lasts(main, long) : w.lasted(main, long)) : long,
  ].filter(Boolean).join(", ");
}
export const alternatives = (f: Finding): string | null => (f.or.length ? wording.health.couldBe(f.or.map((k) => wording.health.other[k] ?? plain(k)).join(wording.health.or)) : null);

// ---- time ------------------------------------------------------------------------------------------------

const two = (n: number) => String(n).padStart(2, "0");
/** Local time, as exact as the period needs: `14:03:20`, `14:03`, `MON 14:00`. */
export function clock(at: number, whole: number): string {
  const d = new Date(at), hm = `${two(d.getHours())}:${two(d.getMinutes())}`;
  if (whole > DAY) return `${wording.telemetry.weekdays[d.getDay()]} ${hm}`;
  return whole <= H ? `${hm}:${two(d.getSeconds())}` : hm;
}
const TICKS = [MIN, 2 * MIN, 5 * MIN, 10 * MIN, 15 * MIN, 30 * MIN, H, 2 * H, 3 * H, 6 * H, 12 * H, DAY, 2 * DAY, 4 * DAY];
/** Round local times in `[from, to]`, at least `apart` px from each other on `width`. */
export function timeTicks(from: number, to: number, width: number, apart = 90): { at: number; label: string }[] {
  if (to <= from || width <= 0) return [];
  const step = TICKS.find((t) => (t / (to - from)) * width >= apart) ?? 4 * DAY;
  const zone = -new Date(from).getTimezoneOffset() * MIN;
  const out: { at: number; label: string }[] = [];
  for (let t = Math.ceil((from + zone) / step) * step - zone; t <= to; t += step) {
    const d = new Date(t);
    out.push({ at: t, label: step >= DAY ? `${wording.telemetry.weekdays[d.getDay()]} ${d.getDate()}` : clock(t, to - from > DAY ? to - from : DAY) });
  }
  return out;
}

// ---- charts -----------------------------------------------------------------------------------------------

export const CHARTS = ["cpu", "memory", "swap", "disk", "trip", "queue", "window"] as const;
export type ChartId = (typeof CHARTS)[number];
/** Points of one side: `v` is drawn full, `peak` pale behind it. */
export interface Series { side: Side; col: string; v: (number | null)[]; peak: (number | null)[] | null }
/** `there` is drawn as columns, `here` as a line over them. */
export interface Chart { id: ChartId; col: string; there: Series | null; here: Series | null; top: number; limit: number | null; }

/** The least top of a scale, so that noise near nothing does not look like trouble. */
const LEAST: Record<ChartId, number> = { cpu: 1000, memory: 1000, swap: 1024 * 1024, disk: 50_000, trip: 200_000, queue: 1000, window: 200 };
/** 1, 2 or 5 of a power of ten (of bytes: of 1024). */
export function niceTop(most: number, least: number, binary = false): number {
  if (most <= least) return least;
  const unit = binary ? 1024 ** Math.floor(Math.log(most) / Math.log(1024)) : 1, x = most / unit, ten = 10 ** Math.floor(Math.log10(x));
  return [1, 2, 5, 10].find((n) => n * ten >= x)! * ten * unit;
}
/** What is in use, per mille: of what is free and the whole. */
const usedPm = (free: number | null, all: number | undefined): number | null => (free === null || !all ? null : Math.max(0, Math.round(1000 - (free / all) * 1000)));
const plus = (a: (number | null)[], b: (number | null)[]) => a.map((x, i) => (x === null || b[i] == null ? null : x + b[i]!));

export function chartsOf(v: View): Chart[] {
  const line = (side: Side, col: string) => v.lines.find((l) => l.side === side && l.col === col);
  const one = (side: Side, col: string, by: "mean" | "max" = "mean"): Series | null => {
    const l = line(side, col);
    return l ? { side, col, v: l[by], peak: by === "mean" ? l.max : null } : null;
  };
  const memory = (side: Side): Series | null => {
    const l = line(side, "mem_avail_mib"), all = coverOf(v, side)?.fixed.mem_total_mib;
    // The most free is the least in use: only the mean can be turned round.
    return l && all ? { side, col: "mem_used_pm", v: l.mean.map((x) => usedPm(x, all)), peak: null } : null;
  };
  const swap = (side: Side): Series | null => {
    const a = line(side, "swap_in_bs"), b = line(side, "swap_out_bs");
    return a && b ? { side, col: "swap_bs", v: plus(a.mean, b.mean), peak: plus(a.max, b.max) } : null;
  };
  const parts: Record<ChartId, [string, Series | null, Series | null]> = {
    cpu: ["cpu_pm", one("node", "cpu_pm"), one("desk", "cpu_pm")],
    memory: ["mem_used_pm", memory("node"), memory("desk")],
    swap: ["swap_bs", swap("node"), swap("desk")],
    disk: ["disk_lat_us", one("node", "disk_lat_us"), one("desk", "disk_lat_us")],
    trip: ["rtt_us", one("link", "rtt_us"), null],
    queue: ["q_oldest_ms", one("node", "q_oldest_ms", "max"), one("link", "out_oldest_ms", "max")],
    window: ["ui_lag_ms", null, one("desk", "ui_lag_ms", "max")],
  };
  return CHARTS.map((id) => {
    const [col, there, here] = parts[id];
    const cols = new Set([there?.col, here?.col]);
    const limit = v.findings.flatMap((f) => f.facts).find((f) => cols.has(f.col) && f.limit != null)?.limit ?? null;
    const most = Math.max(0, ...[there?.peak ?? there?.v, here?.v].flatMap((x) => x ?? []).map((x) => x ?? 0), limit ?? 0);
    return { id, col, there, here, limit, top: id === "cpu" || id === "memory" ? 1000 : niceTop(most, LEAST[id], id === "swap") };
  });
}

/** Runs of points without a figure, `[first, last]`. */
export function gapRuns(v: readonly (number | null)[]): [number, number][] {
  const out: [number, number][] = [];
  v.forEach((x, i) => { if (x !== null) return; const last = out[out.length - 1]; if (last && last[1] === i - 1) last[1] = i; else out.push([i, i]); });
  return out;
}
const r1 = (n: number) => Math.round(n * 10) / 10;
const at = (v: number, top: number, h: number) => h - Math.min(1, Math.max(0, v / top)) * h;
/** Columns as one outline. A known 0 is a line of 1 px at the bottom: it is not a gap. */
export function columnsPath(v: readonly (number | null)[], top: number, w: number, h: number, slant = 0): string {
  const step = w / Math.max(1, v.length), gap = step > 4 ? 1.5 : step > 2 ? 0.7 : 0;
  return v.map((x, i) => {
    if (x === null) return "";
    const y = r1(Math.min(h - 1, at(x, top, h))), a = r1(i * step), b = r1((i + 1) * step - gap), s = r1(Math.min(slant, (b - a) / 2, h - y));
    return `M${a} ${h}V${y}${s ? `H${r1(b - s)}L${b} ${r1(y + s)}` : `H${b}`}V${h}Z`;
  }).join("");
}
/** A line that stops at a gap; a figure alone between two gaps is a short dash. */
export function linePath(v: readonly (number | null)[], top: number, w: number, h: number): string {
  const step = w / Math.max(1, v.length), x = (i: number) => r1((i + 0.5) * step), y = (n: number) => r1(Math.min(h - 0.75, at(n, top, h)));
  return v.map((n, i) => {
    if (n === null) return "";
    if (i && v[i - 1] !== null) return `L${x(i)} ${y(n)}`;
    return v[i + 1] == null ? `M${r1(i * step)} ${y(n)}H${r1((i + 1) * step)}` : `M${x(i)} ${y(n)}`;
  }).join("");
}

/** The point under a place, or none outside. */
export const pointAt = (x: number, w: number, n: number): number | null => (n && w > 0 && x >= 0 && x < w ? Math.min(n - 1, Math.floor((x / w) * n)) : null);
export const pointsOf = (v: View): number => Math.max(0, ...v.lines.map((l) => l.mean.length));
/** The newest point somebody measured. */
export const newest = (s: Series | null): number | null => { for (let i = (s?.v.length ?? 0) - 1; i >= 0; i--) if (s!.v[i] !== null) return s!.v[i]; return null; };

// ---- events --------------------------------------------------------------------------------------------------

export type MarkKind = "trouble" | "agents" | "back" | "start";
export const markOf = (k: Kind): MarkKind => (k === "agents" ? "agents" : k === "reconnected" ? "back" : k === "started" ? "start" : "trouble");
/** The node is the one picked: its name is not said again in every line. */
export const eventText = (e: EventShown): string => {
  const w = wording.health;
  return `${w.eventOf(w.side[e.side], w.event[e.kind] ?? whatText(e.kind))}${e.again ? `, ${w.times(e.again + 1)}` : ""}`;
};
export interface Mark { x: number; kind: MarkKind; list: EventShown[] }
/** Events nearer than `apart` px share one mark; trouble among them gives it its shape. */
export function marksOf(v: View, w: number, apart = 20): Mark[] {
  const out: Mark[] = [], px = (t: number) => ((t - v.from) / Math.max(1, v.to - v.from)) * w;
  for (const e of [...v.events].sort((a, b) => a.began - b.began)) {
    if (e.began > v.to || (e.ended ?? v.to) < v.from) continue;
    const x = Math.min(w, Math.max(0, px(e.began))), last = out[out.length - 1], kind = markOf(e.kind);
    if (last && x - last.x < apart) { last.list.push(e); if (kind === "trouble") last.kind = kind; } else out.push({ x, kind, list: [e] });
  }
  return out;
}
/** The times of trouble as `[x, width]`, those that touch as one. */
export function bandsOf(v: View, w: number): [number, number][] {
  const px = (t: number) => Math.min(w, Math.max(0, ((t - v.from) / Math.max(1, v.to - v.from)) * w));
  const out: [number, number][] = [];
  for (const [a, b] of v.events.filter((e) => markOf(e.kind) === "trouble").map((e) => [px(e.began), px(e.ended ?? seenUntil(v, e.side))]).filter(([a, b]) => b > a).sort((a, b) => a[0] - b[0])) {
    const last = out[out.length - 1];
    if (last && a <= last[0] + last[1] + 1) last[1] = Math.max(last[1], b - last[0]); else out.push([a, b - a]);
  }
  return out;
}

// ---- programs --------------------------------------------------------------------------------------------------

export type By = "cpu" | "rss" | "io";
export const topRows = (t: Top | null, by: By): Proc[] => (t ? t[by].map((i) => t.list[i]).filter((p): p is Proc => !!p) : []);
/** Read and written together; one that is not known is said, not taken for 0. */
export const ioOf = (p: Proc): number | null => (p.rd_bs === null && p.wr_bs === null ? null : (p.rd_bs ?? 0) + (p.wr_bs ?? 0));

// ---- requests ---------------------------------------------------------------------------------------------------

export const CALL_PARTS = ["slot", "dial", "send", "serve", "out", "transport", "parse"] as const;
export type CallPart = (typeof CALL_PARTS)[number];
export interface CallRow {
  group: Group;
  n: number;
  p95: number | null;
  /** Percent of the time that is known; `null`: no call of it was taken apart. */
  parts: Record<CallPart, number> | null;
  /** The part that takes the most, if it is worth a look. */
  most: CallPart | null;
  timeouts: number; cancelled: number; errors: number; unsplit: number;
  /** The node's own durations inside `serve`. */
  node: { wait: number | null; run: number | null; write: number | null } | null;
}
const DECK_PARTS: Record<Exclude<CallPart, "transport">, Part> = { slot: "slot", dial: "dial", send: "send", serve: "serve", out: "out", parse: "parse" };

export function callRows(calls: readonly CallsShown[]): CallRow[] {
  const rows: CallRow[] = [];
  for (const whole of calls.filter((c) => c.part === "whole")) {
    const of = (part: Part) => calls.find((c) => c.group === whole.group && c.side === whole.side && c.part === part);
    const time = (part: Part) => { const c = of(part); return c && c.mean_us !== null ? c.n * c.mean_us : null; };
    const t = Object.fromEntries(CALL_PARTS.map((p) => [p, p === "transport" ? (time("rest") === null && time("credit") === null ? null : (time("rest") ?? 0) + (time("credit") ?? 0)) : time(DECK_PARTS[p])])) as Record<CallPart, number | null>;
    const all = CALL_PARTS.reduce((a, p) => a + (t[p] ?? 0), 0);
    const parts = all ? (Object.fromEntries(CALL_PARTS.map((p) => [p, ((t[p] ?? 0) / all) * 100])) as Record<CallPart, number>) : null;
    const own = (part: Part) => calls.find((c) => c.side === "node" && c.group === whole.group && c.part === part)?.p95_us ?? null;
    const most = parts && CALL_PARTS.reduce((a, p) => (parts[p] > parts[a] ? p : a));
    rows.push({
      group: whole.group, n: whole.n, p95: whole.p95_us, parts, most: most && parts![most] >= 40 ? most : null,
      timeouts: whole.timeouts, cancelled: whole.cancelled, errors: whole.errors, unsplit: whole.unsplit,
      node: calls.some((c) => c.side === "node" && c.group === whole.group) ? { wait: own("wait"), run: own("run"), write: own("write") } : null,
    });
  }
  return rows.sort((a, b) => (b.p95 ?? -1) - (a.p95 ?? -1) || b.n - a.n);
}
export const failedText = (r: CallRow): string => {
  const w = wording.health.failed;
  return [r.timeouts && `${r.timeouts} ${w.timeouts}`, r.errors && `${r.errors} ${w.errors}`, r.cancelled && `${r.cancelled} ${w.cancelled}`].filter(Boolean).join(", ");
};
