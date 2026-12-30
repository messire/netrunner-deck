/**
 * Where the time of a task or a batch went. Pure: the journal's files in (journal.mjs), numbers out.
 *
 * Calendar time is the union of intervals, the sum is all of them added up. A stage counts only for what no stage inside it covers, so nested ones
 * are counted once. Time nobody recorded is called unknown, never idle: idle is only where all that is known was waiting.
 */
/** So long without a sign of life, and a run is no longer taken for a running one. */
const QUIET = 60_000;
/** A check that was not run here: a kept result, or that of another run it waited for. */
const USED = ["hit", "shared"];

/** Intervals [from, to] joined where they touch. */
export function union(list) {
  const out = [];
  for (const [a, b] of list.filter(([a, b]) => b > a).sort((x, y) => x[0] - y[0])) {
    if (out.length && a <= out.at(-1)[1]) out.at(-1)[1] = Math.max(out.at(-1)[1], b);
    else out.push([a, b]);
  }
  return out;
}
export const sum = (list) => list.reduce((n, [a, b]) => n + Math.max(0, b - a), 0);
/** What of the first no second covers. */
export function minus(list, others) {
  let rest = union(list);
  for (const [c, d] of union(others)) rest = rest.flatMap(([a, b]) => (d <= a || c >= b ? [[a, b]] : [[a, c], [d, b]].filter(([x, y]) => y > x)));
  return rest;
}
const calendar = (list) => sum(union(list));
/** Time with two or more at once. */
function overlap(list) {
  const marks = list.filter(([a, b]) => b > a).flatMap(([a, b]) => [[a, 1], [b, -1]]).sort((x, y) => x[0] - y[0] || x[1] - y[1]);
  let depth = 0, last = 0, ms = 0;
  for (const [t, d] of marks) { if (depth > 1) ms += t - last; depth += d; last = t; }
  return ms;
}

/** One file of the journal: a run with its stages, or what was noted by hand. */
export function parse({ id, events }, now) {
  const first = events[0];
  if (first.e === "start") { const stop = events.find((e) => e.e === "stop"); return { notes: [{ ...first, from: first.t, to: stop ? Math.max(first.t, stop.t) : null, result: stop?.result }] }; }
  if (first.e === "noted") return { notes: events.filter((e) => e.e === "noted") };
  if (first.e !== "begin" || first.kind !== "run") return { notes: [] };
  const stages = new Map();
  for (const e of events) {
    const s = stages.get(e.s);
    if (e.e === "begin") stages.set(e.s, { ...e, from: e.t, inside: [] });
    else if (e.e === "end" && s) s.last = { ...e, t: Math.max(s.from, e.t) };
  }
  // Without an end it lasted at least until its last sign of life; what came after nobody knows.
  const run = stages.get(first.s), seen = events.reduce((t, e) => Math.max(t, e.t), 0), running = !run.last && now - seen < QUIET, until = run.last?.t ?? (running ? Math.max(seen, now) : seen);
  for (const s of stages.values()) { s.to = s.last?.t ?? Math.max(s.from, until); stages.get(s.in)?.inside.push(s); }
  const pieces = [...stages.values()].flatMap((s) => minus([[s.from, s.to]], s.inside.map((x) => [x.from, x.to])).map((at) => ({ kind: s.kind === "run" || s.kind === "check" ? "other" : s.kind, at })));
  const checks = run.inside.filter((s) => s.kind === "check").map((c) => {
    const of = (kind) => c.inside.filter((s) => s.kind === kind), took = (kind) => sum(of(kind).map((s) => [s.from, s.to]));
    return { id: c.id, key: c.key, why: c.why, cache: c.last?.cache ?? c.cache, from: c.from, to: c.to, result: c.last?.result ?? null, timeout: of("compile").concat(of("execute")).some((s) => s.last?.state === "timeout"),
      ran: of("compile").length + of("execute").length > 0, compile: took("compile"), execute: took("execute"), wait: took("wait") };
  });
  const { task, batch, role, mode, reason, machine } = run, { tree, rev, base, cold } = run.inside.find((s) => s.kind === "prepare")?.last ?? {};
  const open = [...stages.values()].filter((s) => !s.last).at(-1);
  return { notes: [], run: { id, task, batch, role, mode, reason, machine, tree, rev, base, cold, from: run.from, to: run.to, result: run.last?.result ?? null, changed: !!run.last?.changed, pieces, checks,
    state: run.last ? "ended" : running ? "running" : "unfinished", at: run.last || !open ? undefined : [...new Set([open.kind === "check" ? open.id : stages.get(open.in)?.id, open.kind])].filter(Boolean).join(", ") } };
}

/** Every check that was run though it, or its like, had been run before: with what it cost and why. `same`: nothing it rests on had changed. */
export function repeatsOf(runs) {
  const done = runs.flatMap((run) => run.checks.filter((c) => c.ran).map((c) => ({ ...c, run }))).sort((a, b) => a.from - b.from), out = [];
  done.forEach((c, i) => {
    const before = done.slice(0, i).reverse().filter((x) => x.id === c.id), twin = before.find((x) => x.key === c.key), last = twin ?? before.find((x) => c.run.task && x.run.task === c.run.task);
    if (!last) return;
    const why = twin
      ? twin.to > c.from ? "the same was running at that time"
        : c.cache === "again" ? `asked for with --again${c.run.reason ? `: ${c.run.reason}` : ""}`
        : ["CANCELLED", "BROKE OFF", null].includes(twin.result) ? "the one before did not end"
        : twin.result !== "PASSED" ? `the one before was ${twin.result}`
        : c.cache === "off" ? "its result is never kept"
        : twin.run.changed ? "the files changed during the run before"
        : ["CANCELLED", "BROKE OFF", null].includes(twin.run.result) ? "the run before did not end, its results were lost"
        : "no reason found"
      : c.run.tree === last.run.tree ? "the same files, another command, base or packages"
      : last.result === "PASSED" ? "the files changed after a pass" : "the files changed after a failure";
    out.push({ run: c.run, check: c.id, task: c.run.task ?? null, role: c.run.role ?? null, at: c.from, ms: c.compile + c.execute, same: !!twin, why });
  });
  return out;
}

/** The build folder a check compiles in, as `cold` names it (check.mjs). */
export const buildOf = (id) => ({ tauri: "src-tauri", bench: "tools/sync-bench/client" })[id.split(" ")[0]] ?? "server";

/** entries: journal.read(). want: { task: [names], batch: [names], since }: what still ran then counts whole. */
export function report(entries, want = {}, now = Date.now()) {
  const all = entries.map((e) => parse(e, now)), mine = (x) => (!want.task || want.task.includes(x.task)) && (!want.batch || want.batch.includes(x.batch)) && (!want.since || (x.to ?? Infinity) > want.since);
  const every = all.flatMap((x) => (x.run ? [x.run] : [])), runs = every.filter(mine);
  // The same file imported twice counts once.
  const seen = new Set(), notes = all.flatMap((x) => x.notes).filter(mine).filter((n) => { const k = n.e === "noted" && JSON.stringify([n.kind, n.task, n.role, n.from, n.to]); return !k || (!seen.has(k) && seen.add(k)); });
  const part = totals(runs, notes);
  const names = [...new Set([...runs, ...notes].map((x) => x.task ?? null))].sort((a, b) => String(a).localeCompare(String(b), "en", { numeric: true }));
  // The first of two may have been for another task or batch: it is looked for among all, and what is told are the repeats of the wanted runs.
  const repeats = repeatsOf(every).filter((r) => mine(r.run)).map(({ run, ...r }) => r), reasons = {};
  for (const r of repeats) { const x = (reasons[r.why] ??= { count: 0, ms: 0 }); x.count++; x.ms += r.ms; }
  const checks = {}, ran = runs.flatMap((r) => r.checks.map((c) => ({ ...c, run: r })));
  for (const c of ran) { const x = (checks[c.id] ??= { ran: 0, reused: 0, compile: 0, execute: 0, wait: 0 }); if (c.ran) x.ran++; if (USED.includes(c.cache)) x.reused++; for (const k of ["compile", "execute", "wait"]) x[k] += c[k]; }
  // What a kept result saved is what the check took when it was run, if the journal still knows.
  const cost = new Map(every.flatMap((r) => r.checks).filter((c) => c.ran && c.result === "PASSED").map((c) => [c.key, c.compile + c.execute]));
  const reused = ran.filter((c) => USED.includes(c.cache));
  const [from, to] = [part.from, part.to], named = want.task || want.batch;
  const beside = named && from !== null ? every.filter((r) => !r.task && !r.batch && r.from < to && r.to > from) : [];
  const where = (c) => ({ task: c.run.task ?? null, check: c.id, ms: c.compile + c.execute });
  return {
    want, ...part,
    machines: [...new Set(runs.filter((r) => r.machine).map((r) => JSON.stringify(r.machine)))].map((x) => JSON.parse(x)), coldRuns: runs.filter((r) => r.checks.some((c) => c.compile && r.cold?.includes(buildOf(c.id)))).length,
    tasks: names.map((task) => { const has = (x) => (x.task ?? null) === task; return { task, ...totals(runs.filter(has), notes.filter(has)), repeats: repeats.filter((r) => r.task === task).length }; }),
    checks, reused: { count: reused.length, saved: reused.reduce((n, c) => n + (cost.get(c.key) ?? 0), 0), unknown: reused.filter((c) => !cost.has(c.key)).length },
    repeats: { count: repeats.length, ms: repeats.reduce((n, r) => n + r.ms, 0), same: repeats.filter((r) => r.same).length, sameMs: repeats.reduce((n, r) => n + (r.same ? r.ms : 0), 0), reasons, worst: [...repeats].sort((a, b) => b.ms - a.ms).slice(0, 10) },
    failed: ran.filter((c) => c.result === "FAILED").map((c) => ({ ...where(c), timeout: c.timeout })), notRun: ran.filter((c) => c.result === "INCOMPLETE").map(where),
    unfinished: runs.filter((r) => r.state !== "ended" || ["CANCELLED", "BROKE OFF"].includes(r.result)).map((r) => ({ run: r.id, task: r.task ?? null, state: r.result ?? r.state, at: r.at, ms: r.to - r.from })),
    openNotes: notes.filter((n) => n.to === null).map((n) => ({ task: n.task ?? null, role: n.role ?? null, kind: n.kind, since: n.from })),
    beside: { count: beside.length, ms: calendar(beside.map((r) => [r.from, r.to])) },
  };
}

function totals(runs, notes) {
  const pieces = runs.flatMap((r) => r.pieces), at = (list) => list.map((p) => p.at), known = notes.filter((n) => n.to !== null), noted = known.map((n) => [n.from, n.to]);
  const ofKind = (list) => ({ calendar: calendar(list), sum: sum(list) }), kinds = {};
  for (const k of ["prepare", "compile", "execute", "wait", "other"]) kinds[k] = ofKind(at(pieces.filter((p) => p.kind === k)));
  const by = (k) => known.filter((n) => n.kind === k).map((n) => [n.from, n.to]), everything = [...at(pieces), ...noted];
  const from = everything.reduce((t, [a]) => Math.min(t, a), Infinity), to = everything.reduce((t, [, b]) => Math.max(t, b), -Infinity), span = everything.length ? to - from : 0;
  const recorded = calendar(everything), active = [...at(pieces.filter((p) => p.kind !== "wait")), ...by("work"), ...by("review")];
  return {
    from: everything.length ? from : null, to: everything.length ? to : null, span, recorded, idle: sum(minus(everything, active)), unknown: span - recorded, unknownShare: span ? (span - recorded) / span : 0,
    runs: runs.length, processes: { ...ofKind(at(pieces)), overlap: overlap(at(pieces)) }, kinds,
    noted: { work: { ...ofKind(by("work")), withoutChecks: sum(minus(by("work"), at(pieces))) }, review: ofKind(by("review")), wait: ofKind(by("wait")) },
    // Reviews that lie apart; two critics at once are one round. Null: no review was noted.
    cycles: notes.some((n) => n.kind === "review") ? cyclesOf(notes) : null,
  };
}
/** Rounds of review, task by task. */
function cyclesOf(notes) {
  const reviews = notes.filter((n) => n.kind === "review");
  return [...new Set(reviews.map((n) => n.task))].reduce((n, task) => n + union(reviews.filter((x) => x.task === task).map((x) => [x.from, Math.max(x.from + 1, x.to ?? 0)])).length, 0);
}

export function spell(ms) {
  if (ms < 60_000) return `${(ms / 1000).toFixed(1)} s`;
  const s = Math.round(ms / 1000), two = (n) => String(n).padStart(2, "0");
  return s < 3600 ? `${Math.floor(s / 60)} min ${two(s % 60)} s` : `${Math.floor(s / 3600)} h ${two(Math.floor((s % 3600) / 60))} min`;
}

export function text(r) {
  const out = [], say = (s) => out.push(s), of = (t) => (t === null ? "no task" : t), both = (name, x) => say(`  ${name.padEnd(22)}${spell(x.calendar).padStart(13)}${spell(x.sum).padStart(13)}`);
  const list = (title, rows, line, most = 10) => { if (rows.length) { say(`\n${title}`); for (const x of rows.slice(0, most)) say(`  ${line(x)}`); if (rows.length > most) say(`  and ${rows.length - most} more`); } };
  const asked = [r.want.batch && `batch ${r.want.batch.join(", ")}`, r.want.task && `task ${r.want.task.join(", ")}`, r.want.since && `since ${new Date(r.want.since).toISOString()}`].filter(Boolean).join(", ") || "everything in the journal";
  say(`${asked}: ${r.runs} runs`);
  if (r.from === null) { say("nothing recorded"); return out.join("\n"); }
  say(`${new Date(r.from).toISOString()} … ${new Date(r.to).toISOString()}`);
  for (const m of r.machines) say(`on ${m.platform} ${m.arch}, ${m.cores} cores, ${m.memoryGb} GB, node ${m.node}`);
  if (r.coldRuns) say(`${r.coldRuns} of the runs began without a build folder (cold)`);
  say(`\nfrom first to last     ${spell(r.span)}\n  recorded             ${spell(r.recorded)}, of it only waiting ${spell(r.idle)}\n  unknown              ${spell(r.unknown)} (${(r.unknownShare * 100).toFixed(0)} %): nobody recorded what happened`);
  say(`\n${"".padEnd(24)}${"calendar".padStart(13)}${"added up".padStart(13)}`);
  both("checks", r.processes);
  for (const [k, name] of [["prepare", "preparing"], ["compile", "compiling"], ["execute", "running"], ["wait", "waiting"], ["other", "between them"]]) both(`  ${name}`, r.kinds[k]);
  say(`  two or more at once   ${spell(r.processes.overlap)}`);
  for (const k of ["work", "review", "wait"]) if (r.noted[k].sum) both(`noted ${k}`, r.noted[k]);
  if (r.noted.work.sum) say(`  work without a check  ${spell(r.noted.work.withoutChecks)}`);
  say(`rounds of review: ${r.cycles ?? "unknown, none was noted"}`);
  if (r.tasks.length > 1) list("TASKS (calendar of checks, added up, waiting, unknown, repeats, reviews)", r.tasks, (t) => `${of(t.task).padEnd(12)} ${spell(t.processes.calendar)}, ${spell(t.processes.sum)}, ${spell(t.kinds.wait.sum + t.noted.wait.sum)}, ${(t.unknownShare * 100).toFixed(0)} %, ${t.repeats}, ${t.cycles ?? "?"}`, 40);
  list("LONGEST CHECKS", Object.entries(r.checks).filter(([, c]) => c.ran).sort(([, a], [, b]) => b.compile + b.execute - a.compile - a.execute), ([id, c]) => `${id}: run ${c.ran} times, compile ${spell(c.compile)}, run ${spell(c.execute)}`, 5);
  say(`\nREPEATS ${r.repeats.count}, ${spell(r.repeats.ms)}; of them with nothing changed ${r.repeats.same}, ${spell(r.repeats.sameMs)}`);
  for (const [why, x] of Object.entries(r.repeats.reasons).sort(([, a], [, b]) => b.ms - a.ms)) say(`  ${why}: ${x.count}, ${spell(x.ms)}`);
  list("the most expensive", r.repeats.worst, (x) => `${spell(x.ms)}  ${x.check}, ${of(x.task)}: ${x.why}`, 5);
  say(`kept results used ${r.reused.count} times, saved about ${spell(r.reused.saved)}${r.reused.unknown ? ` (for ${r.reused.unknown} the journal does not know)` : ""}`);
  list("FAILED", r.failed, (x) => `${x.check}, ${of(x.task)}, after ${spell(x.ms)}${x.timeout ? ", hung until its time limit" : ""}`);
  list("COULD NOT RUN", r.notRun, (x) => `${x.check}, ${of(x.task)}`);
  list("UNFINISHED", r.unfinished, (x) => `${x.state}, ${of(x.task)}: ${x.at ? `last in ${x.at}, ` : ""}seen for ${spell(x.ms)}`);
  list("NOTED AS BEGUN, NOT ENDED (not counted)", r.openNotes, (x) => `${x.kind}, ${of(x.task)}${x.role ? `, ${x.role}` : ""}, since ${new Date(x.since).toISOString()}`);
  if (r.beside.count) say(`\nbeside it ${r.beside.count} runs without a task or batch, ${spell(r.beside.ms)}: not counted`);
  return out.join("\n");
}
