/**
 * Room on the machine: how many cores and how much memory the checks of all worktrees take together, however many runs there are.
 * Each core and each GB of the budget is a name the system holds for one process and takes back when that ends (turn.mjs): nothing outlives a crash,
 * nothing has to be started first, and no two can ever have the same one.
 *
 * Runs wait in one line, each with one check at a time: whoever is first collects what it needs and nobody goes past, so that a big one is not starved
 * by small ones, nor a short run by the many checks of a long one. Where the system gives no such names (macOS) only the checks of one run share the room.
 */
import { connect } from "node:net";
import { cpus, totalmem } from "node:os";
import { buildOf } from "./select.mjs";
import { pause, place, take } from "./turn.mjs";

const CORES = cpus().length, HALF = Math.max(2, Math.ceil(CORES / 2));
/** What a check takes while its tests or its program run, measured on four cores (docs/plan/checks-baseline.md): cores to the nearest, memory rounded up. The first that fits. */
const RUN = [
  // Vitest starts a worker for each core but one.
  [/^ui$/, { cores: Math.max(1, CORES - 1), memory: Math.max(2, Math.ceil(CORES / 4)) }],
  // Chrome, and a server for each of the two trees. What it measures is moved by whoever is beside it.
  [/^visual$/, { cores: HALF, memory: 3 }],
  [/^typecheck$/, { cores: 2, memory: 1 }],
  [/^deck-(accounts|agent) test$/, { cores: 2, memory: 1 }],
  [/./, { cores: 1, memory: 1 }],
];
/** Built again after an edit. From nothing Cargo keeps every core busy. */
const BUILD = [[/^(server|bench) check$/, { cores: 1, memory: 2 }], [/ clippy$/, { cores: HALF, memory: 2 }], [/^server /, { cores: HALF, memory: 4 }], [/./, { cores: HALF, memory: 3 }]];
const first = (table, id) => table.find(([re]) => re.test(id))[1];

/** What the check needs: with `how` while it builds as well, without only for its tests. cold: its build folder is not there yet. */
export function needOf({ id }, how, cold = false) {
  const run = first(RUN, id);
  if (!how?.steps?.some((s) => s.compile)) return run;
  const build = first(BUILD, id);
  return { cores: Math.max(run.cores, cold ? CORES : build.cores), memory: Math.max(run.memory, build.memory) };
}

/** The folder no two may use at once, seen from the root; null when there is none. Cargo locks its own, but whoever waits for that would hold room meanwhile. */
export const folderOf = ({ id }, how) => (id === "visual" ? ".local/visual" : how.steps?.some((s) => s.compile) ? process.env.CARGO_TARGET_DIR ?? `${buildOf(id)}/target` : null);

/** Of the memory something stays for the system and for whoever works here. */
export const machineRoom = () => ({ cores: cpus().length, memory: Math.max(1, Math.floor(totalmem() / 2 ** 30) - 2) });
/** How many runs can stand in the line; more look again later. */
const SEATS = 64;
const LOOK = 50;

/** Whether somebody has the name now. EAGAIN, EBUSY: so many ask that it does not answer. Any other error is no sign of an owner. */
const taken = (path) => new Promise((done) => { const c = connect(path, () => { done(true); c.destroy(); }); c.on("error", (e) => done(["EAGAIN", "EBUSY"].includes(e.code))); });

/** A name held by one process at a time, waited for: → its end. For what no two may do at once, whatever the room: `onWait` when another has it. */
export async function hold(name, onWait = () => {}) {
  const path = place(name);
  for (let waits = false; path;) {
    const end = await take(path);
    if (end) return end;
    if (!waits) onWait();
    waits = true;
    await pause(LOOK);
  }
  return async () => {};
}

/** → lane(folder, onWait) → its end, which may be called twice. In this run whoever asked first is first; `onWait` when another run has the folder. */
export function folders() {
  const last = new Map();
  return async (folder, onWait) => {
    const before = last.get(folder);
    let open;
    last.set(folder, new Promise((r) => { open = r; }));
    await before;
    const end = await hold(`folder ${folder}`, onWait);
    let over;
    return () => (over ??= end().then(open));
  };
}

/**
 * room(want: { cores, memory }, onWait) → { shrink(want), leave() }. One of these for a run. More than there is counts as all there is.
 * onWait: other runs have the room, not this one's own checks. name: the budget; null: only this run's own checks share the room.
 */
export function budget(name, size = machineRoom()) {
  const parts = Object.keys(size), free = { ...size }, here = [], at = (what) => place(`room ${name} ${what}`), alone = name === null || !place("");
  const seats = Array.from({ length: SEATS }, (_, i) => `seat ${i}`), fit = (x) => Object.fromEntries(parts.map((k) => [k, Math.min(x[k] ?? 0, size[k])]));
  let line = Promise.resolve();

  /** In the machine's line: → the names it has, by part. */
  async function machine(want, onWait) {
    let seat, mine, waits = false;
    const wait = async () => { if (!waits) onWait(); waits = true; await pause(LOOK); };
    while (!mine) {
      seat = (await Promise.all(seats.map((s) => taken(at(s))))).lastIndexOf(true) + 1;
      mine = seat < SEATS ? await take(at(seats[seat])) : null;
      if (!mine) await pause(LOOK);
    }
    while (seat) {
      const next = await take(at(seats[seat - 1]));
      if (next) { await mine(); mine = next; seat--; } else await wait();
    }
    const got = Object.fromEntries(parts.map((k) => [k, []]));
    for (const k of parts) while (got[k].length < want[k]) {
      for (let i = 0; i < size[k] && got[k].length < want[k]; i++) { const one = await take(at(`${k} ${i}`)); if (one) got[k].push(one); }
      if (got[k].length < want[k]) await wait();
    }
    await mine();
    return got;
  }

  /** Whoever fits into what this run's others leave goes on, the first that asked first. */
  const next = () => { for (const x of [...here]) if (parts.every((k) => x.want[k] <= free[k])) { here.splice(here.indexOf(x), 1); for (const k of parts) free[k] -= x.want[k]; x.go(); } };
  return async function room(asked, onWait = () => {}) {
    let has = fit(asked);
    await new Promise((go) => { here.push({ want: has, go }); next(); });
    const mine = alone ? null : line.then(() => machine(has, onWait));
    if (mine) line = mine.catch(() => {});
    const got = await mine;
    const shrink = async (to) => {
      const less = fit(to), before = has;
      has = Object.fromEntries(parts.map((k) => [k, Math.min(has[k], less[k])]));
      if (got) await Promise.all(parts.flatMap((k) => got[k].splice(has[k]).map((end) => end())));
      for (const k of parts) free[k] += before[k] - has[k];
      next();
    };
    return { shrink, leave: () => shrink({}) };
  };
}
