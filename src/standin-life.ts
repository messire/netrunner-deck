/**
 * The life of the stand-in's bots (ADR 0016, #121), beside src/standin-constructs.ts. Parts of `?constructs=`, joined with commas:
 * `life`: decisions of every kind, a queue, an archive, what they noted; `night`: twenty questions more; `equal`: the same bot and
 * hold ids on both nodes; `migration`: a report on one node and one that goes on; `long`: texts far too long; `down`: `vps` is without
 * contact after it answered once; `mixed`: `local` is a server from before all this. Test hook:
 * `__deckHolds(node, bot, hold, change)` does what another Deck or the bot itself would do.
 */
type Obj = Record<string, any>;
const MIN = 60_000, HOUR = 60 * MIN, DAY = 24 * HOUR;
const ago = (ms: number) => Date.now() - ms;
const LONG = "a path with a name that does not end where one would like it to, ".repeat(4);

export const FEATURES = ["life", "ledger", "holds", "queue", "migration", "postmortem", "diff"];

export function lifeScene(kinds: string[], nodes: Record<string, Obj[]>, bot: (id: string, name: string, trigger: object, o?: Obj) => Obj) {
  const on = (k: string) => kinds.includes(k);
  const min = (n: number) => ({ kind: "interval", every_s: n * 60 });
  const holds: Record<string, Obj[]> = { local: [], vps: [] };
  const tasks: Record<string, Obj[]> = {};
  const archive: Record<string, Obj[]> = { local: [], vps: [] };
  const hold = (node: string, id: string, b: string, o: Obj) => holds[node].push({
    id, bot: b, bot_version: 1, revision: 4, task: null, run: "19a.3", who: null, kind: "call", tool: "Bash", call: {}, cwd: "/home/me/app", digest: `d-${id}`, rule: "push",
    risk: "changes a branch that others use", advice: null, consequence: null, thread: null, due: null, at_ms: ago(40 * MIN), state: "open", seq: 3, before: null, text: null, until_ms: null, ...o,
  });
  const task = (b: string, key: string, state: string, o: Obj = {}) => (tasks[b] ??= []).push({
    key, title: key, state, priority: 5, deadline_ms: null, after: [], resource: null, claim: null, holds: [], wait: null, attempts: [], started_ms: null, progress_ms: null, sessions: 0, result: null, error: null, ...o,
  });
  const until = (condition: string, o: Obj = {}, state = "open") => ({ spec: { kind: "until", source: "github", id: "acme/app#12", condition, end: "archive", ...o }, last_look: { at_ms: ago(6 * MIN), run: "19a.2", evidence: { id: "acme/app#12", state, version: "9f3c2e1", ...(state === "open" ? { proof: { review: "approved", deploy: "not yet" }, undelivered: 1 } : { undelivered: 0 }), children_open: 0 } }, proof: null, ending: null, ended: null });

  if (on("life")) {
    nodes.vps.push(
      bot("bot-atlas", "Atlas Release Pilot", min(1), {
        about: "Takes the open changes of acme/app through review and deploy", life: until("every change of the milestone is deployed", { deadline: new Date(ago(-9 * DAY)).toISOString() }),
        next: "Merge #12 when it is allowed, then watch the deploy", waiting: "held: needs a newer Deck", queue: { active: 2, max: 3, queued: 2, held: 1, waiting: 1 }, holds: 3, attention: 3, running: ago(4 * MIN),
        spec: { goal: "The milestone 2.4 is out and nothing of it is broken", accept: ["every change is merged", "the deploy is green", "the notes are published"], effects: ["reviews and merges in acme/app", "writes to #releases"], authors: ["ann", "bob"], queue: { active: 3, stall_s: 900, task_max_s: 86400 } },
        runs: [{ run: "19a.7", task: "acme/app#14", since_ms: ago(4 * MIN) }, { run: "19a.8", task: "acme/app#15", since_ms: ago(52 * MIN) }], parent: null,
      }),
      bot("bot-ledger", "Invoice Collector", { kind: "cron", cron: "0 9 * * *", tz: "Europe/Berlin" }, { life: { spec: { kind: "persistent", end: "stop" }, last_look: null, proof: null, ending: null, ended: null }, waiting: "the March statement of the bank", next: "Match the statement when it is there" }),
    );
    nodes.local.push(
      bot("bot-once", "Backup Check", { kind: "event" }, { state: "stopped", desired: "stopped", next_ms: null, life: { spec: { kind: "once", end: "stop" }, last_look: null, proof: { restored: "12 of 12 files", took: "41 s" }, ending: "ended", ended: { outcome: "succeeded", at_ms: ago(3 * HOUR), reason: "The backup restores.", proof: { restored: "12 of 12 files", took: "41 s" }, end: "stop" } } }),
      bot("bot-desk", "Help Desk Scout", min(5), { version: 2, last_version: 3, asks: [{ version: 3, wants: ["network", "write to #support"] }], holds: 1, attention: 2, pending: 1, events: [{ key: "ticket-81:reply", target: "#support", at_ms: ago(50 * MIN), stage: "unknown", attempts: 3, error: "the write took longer than 120 s", due_ms: null, yours: true }] }),
    );
    hold("vps", "H-7", "bot-atlas", { task: "acme/app#12", call: { command: "gh pr merge 12 --squash --delete-branch" }, rule: "merge", risk: "merges a pull request into a branch that others use", advice: "Merge it: two approvals, the checks are green.", consequence: "Release 2.4 waits for this one change.", thread: "https://example.invalid/archives/C1/p1700000000", due: ago(-50 * MIN), at_ms: ago(25 * MIN) });
    hold("vps", "H-8", "bot-atlas", { task: "acme/app#13", kind: "question", tool: "", call: { question: "Ann and Bob want different names for the new option: `--quiet` or `--silent`. Which one do we take?" }, rule: "", risk: "", cwd: null, advice: "`--quiet`: the other commands have it.", consequence: "The change stays open.", at_ms: ago(3 * HOUR) });
    hold("vps", "H-9", "bot-atlas", { task: "acme/app#15", kind: "limit", tool: "", call: { question: "This has been going on for longer than a day. Its last sign of work was 2 min ago." }, rule: "", risk: "", advice: "Let it finish: 9 of 11 parts are built.", at_ms: ago(10 * MIN), state: "later", until_ms: ago(-50 * MIN) });
    hold("local", "H-2", "bot-desk", { tool: "mcp__mail__send", call: { to: "team@example.invalid", subject: "Weekly summary", body: "Seven tickets closed, two open." }, cwd: "/home/me/desk", rule: "send", risk: "sends a message to other people", at_ms: ago(8 * HOUR), seq: 1 });
    task("bot-atlas", "acme/app#12", "held", { title: "Drop the old login", holds: ["H-7"], priority: 8, deadline_ms: ago(-50 * MIN), started_ms: ago(6 * HOUR), attempts: [{ way: "run the checks again", conditions: "nothing changed", run: "19a.4", at_ms: ago(5 * HOUR), seen: "red in the same place" }] });
    task("bot-atlas", "acme/app#13", "held", { title: "Name the new option", holds: ["H-8"], started_ms: ago(4 * HOUR) });
    task("bot-atlas", "acme/app#14", "running", { title: "Speed up the start", started_ms: ago(4 * MIN), progress_ms: ago(20_000), step: { at_ms: ago(20_000), text: "worker Tests is done: all green on both systems." }, sessions: 1 });
    task("bot-atlas", "acme/app#15", "running", { title: "Build for every system", started_ms: ago(52 * MIN), progress_ms: ago(2 * MIN), resource: "build machine", sessions: 1 });
    task("bot-atlas", "acme/app#16", "queued", { title: "Write the notes", after: ["acme/app#12", "acme/app#14"] });
    task("bot-atlas", "acme/app#17", "queued", { title: "Tidy the tests", priority: 2, resource: "build machine" });
    task("bot-atlas", "acme/app#18", "waiting", { title: "Translate the help", wait: { what: "the translation by Cleo", until_ms: ago(-20 * HOUR) } });
    task("bot-atlas", "acme/app#11", "done", { title: "Fix the crash on wake", result: "Merged and deployed; no report since.", started_ms: ago(DAY), progress_ms: ago(20 * HOUR) });
    task("bot-atlas", "acme/app#9", "failed", { title: "Port to the old system", error: "The compiler for it is gone from the image.", started_ms: ago(2 * DAY), progress_ms: ago(1.9 * DAY), attempts: [{ way: "build with the old compiler", conditions: "the image of March", run: "18c.2", at_ms: ago(2 * DAY), seen: "it is not in the image" }] });
    const ended = (node: string, id: string, name: string, at: number, outcome: string, reason: string, proof: Obj | null) => archive[node].push({ id, name, at_ms: ago(at), outcome, reason, proof });
    ended("vps", "bot-z1", "Certificate Watch", 2 * DAY, "succeeded", "The new certificate is served by all three hosts.", { hosts: "3 of 3", valid_until: "2027-03-01" });
    ended("vps", "bot-z2", "Trial Period Reminder", 9 * DAY, "expired", "Its time was over. One reminder was still open.", { open: ["reminder to Bob"] });
    ended("local", "bot-z3", "Old Log Watcher", 5 * DAY, "replaced", "Log Watcher does the same and is older.", null);
    ended("local", "bot-z1", "Venue Finder", 12 * DAY, "cancelled", "The event was called off.", { source: "calendar", state: "cancelled" });
  }
  if (on("night")) for (let i = 0; i < 20; i++) {
    const node = i % 3 ? "vps" : "local", id = `bot-n${i % 5}-${node}`;
    if (!nodes[node].some((b) => b.id === id)) nodes[node].push(bot(id, ["Dependency Keeper", "Docs Gardener", "Test Healer", "Issue Sorter", "Mirror Sync"][i % 5], min(10)));
    const x = nodes[node].find((b) => b.id === id)!;
    x.attention++;
    hold(node, `H-${i}`, id, { task: `job-${i}`, at_ms: ago(9 * HOUR - i * 20 * MIN), due: i % 7 === 3 ? ago((i - 9) * HOUR) : null,
      ...(i % 4 === 1 ? { kind: "question", tool: "", risk: "", call: { question: `Which of the ${i + 2} copies of the page is the right one?` } } : { call: { command: ["git push --force-with-lease origin main", "npm publish", "rm -rf build/cache", "gh release create v2.4"][i % 4] }, risk: ["rewrites a branch that others use", "publishes a package", "deletes files outside its folder", "publishes a release"][i % 4] }) });
  }
  if (on("equal")) for (const node of ["local", "vps"]) {
    nodes[node].push(bot("bot-eq", "Mirror Sync", min(10), { attention: 1, version: node === "vps" ? 2 : 1, last_version: 2 }));
    hold(node, "H-1", "bot-eq", { bot_version: 1, call: { command: `rsync -a --delete /srv/mirror/ ${node}:/srv/copy/` }, risk: "deletes files on another machine", at_ms: ago(node === "vps" ? 5 * MIN : 65 * MIN) });
  }
  if (on("long")) {
    nodes.local.push(bot("bot-long", `The bot that looks after ${LONG}`, { kind: "event" }, { attention: 2, next: `Look at ${LONG}`, waiting: `an answer about ${LONG}`, life: until(LONG), queue: { active: 12, max: 24, queued: 480, held: 17, waiting: 133 } }));
    hold("local", "H-1001", "bot-long", { task: `a-task-key-without-any-space-${"0123456789abcdef".repeat(8)}`, call: { command: `find /srv -name '*.bak' -mtime +30 \\\n  -not -path '*/keep/*' \\\n  -print0 | xargs -0 rm -v -- ${LONG}\n${"echo a line of a long script\n".repeat(24)}`, run_in_background: true }, cwd: `/home/me/${"a-folder-with-a-long-name/".repeat(8)}`, risk: `deletes ${LONG}`, advice: LONG.repeat(3), consequence: LONG, due: ago(HOUR) });
    hold("local", "H-1002", "bot-long", { kind: "question", tool: "", cwd: null, risk: "", call: { question: `What about ${LONG.repeat(3)}?` } });
  }

  // A server from before all this knows no holds and counts none.
  if (on("mixed")) for (const x of nodes.local) { x.attention = x.events.length; delete x.life; delete x.next; delete x.queue; }

  const side = (contract: number, version: number, every: number, life: Obj | null = null) => ({ contract, version, life, trigger: min(every), desired: "active" });
  const migrations: Record<string, Obj | null> = { local: null, vps: null };
  if (on("migration")) {
    migrations.vps = { version: 1, of: 1, state: "", unreadable: [{ what: "bot-a4f1c09e", why: "state.json: invalid type at line 1 column 212" }],
      others: [{ kind: "chat", name: "PR bot", advice: "It repeats /review every 5 minutes, as Wallet PR Reviewer does. Close it if you do not need both." }, { kind: "schedule", name: "nightly-report", advice: "A schedule of the system. It writes the same report as Invoice Collector." }],
      bots: [
        { id: "bot-1", name: "Wallet PR Reviewer", class: "permanent", step: "done", reason: "Its source has no end: new pull requests keep coming.", evidence: ["31 open pull requests", "last event 12 min ago"], before: side(1, 2, 1), after: side(2, 3, 1, { kind: "persistent", end: "stop" }), open: [], undo: true },
        { id: "bot-4", name: "Log Watcher", class: "active", step: "done", reason: "Bound to one incident that is still open.", evidence: { incident: "INC-7", state: "open", assignee: "changed on Dec 12" }, before: side(1, 1, 5), after: side(2, 2, 5, { kind: "until", source: "incidents", id: "INC-7", condition: "INC-7 is closed", end: "archive" }), open: ["one alert without an answer"], undo: true },
        { id: "bot-z3", name: "Old Log Watcher", class: "duplicate", step: "done", reason: "Same source, action, target, rights and period as Log Watcher, and younger.", evidence: ["created 9 days after it"], before: side(1, 1, 5), after: null, open: [], undo: true },
        { id: "bot-u", name: "Room Finder", class: "unclear", step: "kept", reason: "Its calendar could not be read, so nothing was changed.", evidence: null, before: side(1, 4, 60), after: null, open: ["looked at again every day"], undo: false },
      ] };
    migrations.local = { version: 0, of: 1, state: "sort", bots: [{ id: "bot-3", name: "Release Tracker", class: "waiting", step: "sort", reason: null, evidence: null, before: side(1, 1, 60), after: null, open: [], undo: false }], others: [], unreadable: [] };
  }

  const notes = (b: string): Obj[] => {
    const r = (seq: number, at: number, kind: string, text: string, o: Obj = {}) => ({ seq, at_ms: ago(at), kind, bot: b, bot_version: 1, task: "acme/app#12", run: "19a.3", text, ...o });
    return [
      r(58, 25 * MIN, "hold", "Asked whether to merge #12."), r(57, 26 * MIN, "decision", "Squash: the branch has 14 small commits and the log of main has one a change."),
      r(56, 40 * MIN, "attempt", "Red again in the same place.", { data: { way: "run the checks again", conditions: "nothing changed" } }), r(55, 2 * HOUR, "fact", "The red check needs a package that the image lost on Monday.", { artifact: "https://example.invalid/acme/app/checks/991" }),
      r(54, 3 * HOUR, "hypothesis", "The image changed, not the code."), r(53, 20 * HOUR, "result", "#11 is deployed; no report since.", { task: "acme/app#11" }), r(52, DAY, "next", "Look at #12."),
      ...Array.from({ length: 60 }, (_, i) => r(51 - i, DAY + i * HOUR, i % 3 ? "fact" : "result", `Round ${60 - i}: ${i % 3 ? "nothing new in the review" : "one remark left"}.`)),
    ];
  };

  const w = window as any, asked = new Set<string>();
  w.__deckHolds = (node: string, b: string, id: string, change: Obj) => { const h = holds[node].find((x) => x.bot === b && x.id === id); if (!h) return; Object.assign(h, change); h.seq++; if (change.state && change.state !== "open" && change.state !== "later") nodes[node].find((x) => x.id === b)!.attention--; };
  const openOnes = (node: string) => holds[node].filter((h) => h.state === "open" || h.state === "later");
  const err = (code: string, text: string) => { throw new Error(`${code}: ${text}`); };

  return {
    /** What `list` says besides the bots; nothing on a server from before. */
    list: (node: string) => (on("mixed") && node === "local" ? {} : { features: FEATURES, holds: structuredClone(openOnes(node)), archived: archive[node].length, migration: migrations[node] && { version: migrations[node]!.version, of: 1, state: migrations[node]!.state, done: node === "vps" ? 4 : 1, total: node === "vps" ? 4 : 5 } }),
    old: (node: string) => on("mixed") && node === "local",
    /** `undefined`: no method of this part. */
    call: (node: string, m: string, p: Obj): unknown => {
      const mine = nodes[node];
      switch (m) {
        case "hold.list": return { holds: structuredClone(p.state === "all" ? holds[node] : openOnes(node)) };
        case "hold.answer": {
          const h = holds[node].find((x) => x.bot === p.id && x.id === p.hold), b = mine.find((x) => x.id === p.id);
          if (!h || !b) return err("not_found", `there is no question ${p.hold}`);
          if (h.state !== "open" && h.state !== "later") return err("already_answered", `${p.hold} is ${h.state}`);
          if (h.seq !== p.seq || b.version !== p.version) return err("stale", `${p.hold} changed meanwhile`);
          (w.__deckAnswers ??= []).push({ node, ...p });
          h.state = { allow_once: "allowed", decline: "declined", reply: "replied", later: "later" }[p.answer as string]; h.seq++;
          if (h.state !== "later") { b.attention = Math.max(0, b.attention - 1); for (const t of tasks[p.id] ?? []) if (t.holds.includes(h.id)) { t.state = "queued"; t.holds = []; if (b.queue) { b.queue.held = Math.max(0, b.queue.held - 1); b.queue.queued++; } } }
          return { hold: structuredClone(h) };
        }
        case "task.list": return { tasks: structuredClone(tasks[p.id] ?? []) };
        case "task.set": {
          const t = tasks[p.id]?.find((x) => x.key === p.key);
          if (!t) return err("not_found", `there is no task ${p.key}`);
          if (p.action === "priority") t.priority = p.value; else t.state = { pause: "paused", resume: "queued", cancel: "cancelled" }[p.action as string];
          return {};
        }
        case "ledger.search": {
          const words = String(p.query ?? "").toLowerCase().split(/\s+/).filter(Boolean);
          const all = notes(p.bot).filter((r) => (!p.kind || r.kind === p.kind) && (!p.before || r.seq < p.before) && words.every((x) => JSON.stringify(r).toLowerCase().includes(x)));
          return { records: all.slice(0, p.limit ?? 40), more: all.length > (p.limit ?? 40) };
        }
        case "archive.list": {
          const words = String(p.query ?? "").toLowerCase();
          const all = archive[node].filter((x) => (!p.before || x.at_ms < p.before) && `${x.name} ${x.reason}`.toLowerCase().includes(words));
          return { bots: structuredClone(all), more: false };
        }
        case "archive.restore": {
          const at = archive[node].findIndex((x) => x.id === p.id), here = mine.find((x) => x.id === p.id);
          if (here) { here.life.ended = here.life.ending = null; return {}; }
          if (at < 0) return err("not_found", `there is no bot ${p.id}`);
          const [x] = archive[node].splice(at, 1);
          mine.push(bot(x.id, x.name, min(30), { state: "stopped", desired: "stopped", next_ms: null }));
          return {};
        }
        case "postmortem": if (!p.look) asked.add(p.id); return { id: p.id, state: asked.has(p.id) ? "queued" : "none", new_records: 12, error: null, postmortem: null };
        case "migration.get": return structuredClone(migrations[node]);
        case "migration.undo": { const b = migrations[node]!.bots.find((x: Obj) => x.id === p.id); b.undo = false; b.step = "undone"; return {}; }
        // An ended bot is read like one in the list.
        case "get": case "history": { const x = archive[node].find((b) => b.id === p.id); return x && !mine.some((b) => b.id === p.id) ? { archived: x } : undefined; }
      }
      return undefined;
    },
    ended: (x: Obj) => bot(x.id, x.name, min(30), { state: "stopped", desired: "stopped", next_ms: null, about: "", life: { ...until("it is settled", {}, { succeeded: "done", cancelled: "cancelled" }[x.outcome as string]), ending: "ended", ended: { outcome: x.outcome, at_ms: x.at_ms, reason: x.reason, proof: x.proof, end: "archive" } }, spec: { goal: `Look after it until it is settled: ${x.name}`, accept: ["the source says so twice"], effects: ["writes to #team"] } }),
  };
}
