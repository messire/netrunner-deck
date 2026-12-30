/**
 * The browser stand-in's tasks, roles, learned items and providers (src/tauri.ts): the samples of
 * `server/fixtures/orch`, one per method, with what a change does to them.
 *
 * `?orch=` with one or more of, joined by commas: `on` (the samples), `long` (many, with long names), `empty`,
 * `fail` (every method but the lists refuses), `lost` (nothing answers after the first round), `hidden` (a policy hid
 * all but one task), `off:<part>` (that part is unknown: `off:policy`), `mute:<part>` (it never answers), `slow:<part>` (it answers after 2 s), `moves` (a learned item is another one at every look), `nopolicy`, `broken` (the policy cannot be read).
 * Test hook: `window.__deckOrch` (what was asked).
 */
const samples = (import.meta.env.DEV ? import.meta.glob("../server/fixtures/orch/*.json", { import: "default" }) : {}) as Record<string, () => Promise<{ request: { params: unknown }; result: unknown }>>;
const nameOf = (path: string) => path.replace(/^.*\/|\.json$/g, "");
const METHODS = new Set(Object.keys(samples).map(nameOf));
export const isOrch = (method: string) => METHODS.has(method);

type Any = any;
const LONG = "a name that is a good deal longer than any column of this screen was ever meant to hold, in one line";

export function orchScene(kinds: string) {
  const has = (k: string) => kinds.split(",").includes(k);
  const off = kinds.split(",").filter((k) => k.startsWith("off:")).map((k) => `deck.${k.slice(4)}.`);
  const mute = kinds.split(",").filter((k) => k.startsWith("mute:")).map((k) => `deck.${k.slice(5)}`);
  const slow = kinds.split(",").filter((k) => k.startsWith("slow:")).map((k) => `deck.${k.slice(5)}`);
  const asked: { method: string; params: Any }[] = ((window as Any).__deckOrch = []);
  /** What a method answers now; a change writes here. */
  const now = new Map<string, Any>();
  const sample = async (m: string) => {
    if (!now.has(m)) { const s = structuredClone((await samples[`../server/fixtures/orch/${m}.json`]()).result); now.set(m, dress(m, s)); }
    return now.get(m);
  };
  const dress = (m: string, r: Any): Any => {
    if (m === "deck.task.list") {
      if (has("empty")) return { ...r, tasks: [] };
      if (has("hidden")) return { ...r, tasks: r.tasks.slice(1, 2).map((t: Any) => ({ ...t, parent: null })) };
      if (has("long")) return { ...r, tasks: [...r.tasks, ...Array.from({ length: 60 }, (_, i) => ({ ...r.tasks[1], id: `7c3d0000-0000-4000-8000-${String(i).padStart(12, "0")}`, parent: null, title: `${i + 1} ${LONG}`, at: ["running", "waiting", "queued", "done", "failed", "interrupted"][i % 6], wait: i % 6 === 1 ? { on: "account", what: `${LONG}: ${LONG}`, until_ms: r.now_ms + 5_400_000, looks: 3 } : null, moved_ms: r.now_ms - i * 60_000 }))] };
    }
    if (m === "deck.task.show" && has("long")) { const t = r.task; t.title = LONG; t.goal = `${LONG}. `.repeat(8); t.wait.what = `${LONG} ${LONG}`; t.plan.steps.push(...Array.from({ length: 20 }, (_, i) => ({ id: `s${i}`, title: LONG, task: LONG, after: ["check"], writes: false }))); }
    if (m === "deck.task.holds" && (has("empty") || has("hidden"))) return { holds: [] };
    if (m === "deck.role.list") {
      if (has("empty")) return { roles: [] };
      if (has("long")) return { roles: [...r.roles, ...Array.from({ length: 80 }, (_, i) => ({ ...r.roles[0], id: `role-${i}`, title: `${i + 1} ${LONG}`, purpose: LONG }))] };
    }
    if (m === "deck.learn.list") {
      if (has("empty")) return { items: [] };
      if (has("long")) return { items: [...r.items, ...Array.from({ length: 80 }, (_, i) => ({ ...r.items[0], signs: [LONG, LONG], item: { ...r.items[0].item, id: `item-${i}`, title: `${i + 1} ${LONG}` } }))] };
    }
    if (m === "deck.learn.curator.get" && has("empty")) return { ...r, trials: [], questions: 0, tokens: 0 };
    if (m === "deck.providers.accounts") {
      if (has("empty")) return { accounts: [] };
      if (has("long")) return { accounts: [...r.accounts, ...Array.from({ length: 12 }, (_, i) => ({ ...r.accounts[1], id: `codex:${i}`, title: `${LONG.replace(/[ ,]+/g, ".")}${i}@example.com`, active: false }))] };
    }
    if (m === "deck.providers.list" && has("empty")) return { providers: r.providers.filter((x: Any) => x.id === "gemini") };
    if (m === "deck.policy.get") { if (has("nopolicy")) return { state: "none", why: null, file: null }; if (has("broken")) return { state: "broken", why: "line 3: a comma is missing", file: null }; }
    if (m === "deck.harness.find" && has("empty")) return { items: [] };
    if (m === "deck.harness.find" && has("long")) return { items: Array.from({ length: 70 }, (_, i) => ({ ...r.items[0], id: `${r.items[0].id}-${i}`, name: `${i + 1} ${LONG}` })) };
    return r;
  };
  let polls = 0;
  const READS = /\.(list|show|accounts|holds|route|kit|get|find|diff|status|export)$/;
  const role = async (id: string, f: (r: Any) => void) => { const l = await sample("deck.role.list"), r = l.roles.find((x: Any) => x.id === id); if (r) { f(r); r.revision++; } };

  return async (m: string, p: Any): Promise<unknown> => {
    asked.push({ method: m, params: structuredClone(p) });
    await new Promise((r) => setTimeout(r, 60));
    if (off.some((x) => m.startsWith(x))) throw new Error(`the server refused ${m}: unknown_method: unknown method ${m}`);
    if (slow.some((x) => m.startsWith(x))) await new Promise((r) => setTimeout(r, 2000));
    if (mute.some((x) => m.startsWith(x))) throw new Error("no answer within 20s");
    if (has("lost") && asked.length > 12) throw new Error("no answer within 20s");
    if (has("fail") && !READS.test(m)) throw new Error(`the server refused ${m}: denied: /work/acme does not allow this`);
    const answer = async (): Promise<Any> => {
      switch (m) {
        case "deck.providers.set": { const l = await sample("deck.providers.list"); l.providers.find((x: Any) => x.id === p.provider).enabled = p.enabled; return l; }
        case "deck.providers.signin.start": polls = 0; return sample(m);
        case "deck.providers.signin.status": return ++polls < 3 ? sample("deck.providers.signin.start") : sample(m);
        case "deck.providers.signout": { const l = await sample("deck.providers.accounts"); l.accounts.find((x: Any) => x.id === p.account).signed_in = false; return l; }
        case "deck.task.show": { const r = await sample(m); if (p.id === r.task.id) return r; const l = (await sample("deck.task.list")).tasks.find((t: Any) => t.id === p.id); if (!l) throw new Error(`the server refused ${m}: not_found: no such task`);
          return { task: { v: 1, rev: 1, goal: l.title, limits: { minutes: null, attempts: null, workers: null, tokens: null }, accept: [], children: [], effects_open: [], effects: [], reviews: [], switches: [], ...Object.fromEntries(Object.entries(l).filter(([k, v]) => v !== null && k !== "children" && k !== "effects_open")) }, children: [] }; }
        case "deck.task.holds": { const r = await sample(m); return p.id ? { holds: r.holds.filter((h: Any) => h.subject.task === p.id) } : r; }
        case "deck.task.hold.answer": { const r = await sample("deck.task.holds"), h = r.holds.find((x: Any) => x.id === p.hold); if (!h || h.seq !== p.seq) throw new Error(`the server refused ${m}: conflict: it changed`); if (p.answer === "later") { h.state = "later"; h.until_ms = p.until_ms ?? null; h.seq++; } else r.holds = r.holds.filter((x: Any) => x !== h); return { holds: r.holds }; }
        case "deck.task.cancel": case "deck.task.handover": case "deck.task.effect": {
          const s = await sample("deck.task.show"), l = (await sample("deck.task.list")).tasks.find((t: Any) => t.id === p.id);
          if (p.rev !== undefined && p.rev !== s.task.rev) throw new Error(`the server refused ${m}: conflict: the task changed`);
          s.task.rev++;
          if (m.endsWith("cancel")) { s.task.at = l.at = "cancelled"; delete s.task.wait; l.wait = null; }
          else if (m.endsWith("effect")) { const e = s.task.effects.find((x: Any) => x.id === p.effect); e.state = p.done ? "done" : "not_done"; e.proof = p.proof; s.task.effects_open = []; l.effects_open = 0; s.task.at = l.at = "running"; delete s.task.wait; l.wait = null; }
          else { const at = s.task.moved_ms + 400_000; s.task.switches.push({ at_ms: at, from: { provider: s.task.attempt.provider, account: s.task.attempt.account ?? null, model: s.task.attempt.model ?? null }, to: p.to ?? { provider: "claude", account: null, model: null }, why: p.why }); s.task.at = l.at = "starting"; }
          return s;
        }
        case "deck.role.pin": await role(p.id, (r) => { r.pinned = p.pinned; }); { const s = await sample("deck.role.show"); s.item.pinned = p.pinned; s.item.revision++; return s; }
        case "deck.role.archive": await role(p.id, (r) => { r.state = p.archived ? "archived" : "active"; }); { const s = await sample("deck.role.show"); s.item.state = p.archived ? "archived" : "active"; s.item.revision++; return s; }
        case "deck.role.rollback": await role(p.id, (r) => { r.active = p.version; }); { const s = await sample("deck.role.show"); s.item.active = p.version; s.item.revision++; return s; }
        case "deck.role.show": { const s = await sample(m), l = (await sample("deck.role.list")).roles.find((r: Any) => r.id === p.id); if (!l) throw new Error(`the server refused ${m}: not_found: no such role`);
          if (p.id !== s.item.id) return { ...s, item: { ...s.item, id: l.id, title: l.title, active: l.active, last: l.last, revision: l.revision, state: l.state, pinned: l.pinned, uses: [] }, version: { ...s.version, n: l.active, origin: l.origin, note: "", body: { ...s.version.body, purpose: l.purpose, parent: l.parent } }, resolved: { ...s.resolved, id: l.id, version: l.active, parents: l.parent ? [`${l.parent}@1`] : [] }, versions: [{ n: l.active, at_ms: s.version.at_ms, origin: l.origin, note: "", hash: s.version.hash }] };
          return p.version && p.version !== s.version.n ? { ...s, version: { ...s.version, ...s.versions.find((v: Any) => v.n === p.version), from: null, body: { ...s.version.body, instructions: "Read all of the change first, then judge it." } } } : s; }
        case "deck.role.create": case "deck.role.clone": case "deck.role.import": {
          const id = p.role?.format ? p.as ?? p.role.id : p.as ?? p.id, l = await sample("deck.role.list"), s = structuredClone(await sample(m));
          if (l.roles.some((r: Any) => r.id === id)) throw new Error(`the server refused ${m}: conflict: there is one already`);
          Object.assign(s.item, { id, title: p.title ?? s.item.title }); s.resolved.id = id;
          l.roles.push({ id, title: s.item.title, purpose: s.version.body.purpose, active: s.item.active, last: s.item.last, revision: s.item.revision, state: s.item.state, pinned: false, origin: s.version.origin, parent: s.version.body.parent });
          return s;
        }
        case "deck.role.edit": { const s = await sample("deck.role.show"); if (p.revision !== s.item.revision) throw new Error(`the server refused ${m}: conflict: another change came first`);
          const n = ++s.item.last; s.item.active = n; s.item.revision++; Object.assign(s.version, { n, note: p.note, from: n - 1, origin: { by: "user" }, body: { ...s.version.body, ...p.role } }); Object.assign(s.resolved, { version: n, role: { ...s.resolved.role, ...p.role } }); s.versions.unshift({ n, at_ms: s.version.at_ms, origin: { by: "user" }, note: p.note, hash: s.version.hash });
          await role(p.id, (r) => { r.active = r.last = n; }); return s; }
        case "deck.harness.find": { const r = await sample(m), all = p.words.toLowerCase().split(/\s+/); return { items: r.items.filter((x: Any) => all.every((t: string) => `${x.id} ${x.name} ${x.about}`.toLowerCase().includes(t))).slice(0, p.limit) }; }
        case "deck.role.delete": { if (p.id === "reviewer") throw new Error(`the server refused ${m}: in_use: reviewer-sql takes from it`); const l = await sample("deck.role.list"); l.roles = l.roles.filter((r: Any) => r.id !== p.id); return l; }
        case "deck.learn.delete": { const l = await sample("deck.learn.list"); l.items = l.items.filter((r: Any) => r.item.id !== p.id); return l; }
        case "deck.learn.show": { const s = await sample(m), l = (await sample("deck.learn.list")).items.find((x: Any) => x.item.id === p.id); return !l || l.item.id === s.item.id ? s : { item: l.item, version: { ...s.version, body: { ...s.version.body, signs: l.signs, scope: l.scope, steps: [{ text: "Run only the tests of what changed", command: null, call: null }], check: null, script: l.unseen_script ? "#!/bin/sh\nnpm test -- --changed\n" : null } }, tried: [] }; }
        case "deck.learn.approve": { const s = await sample("deck.learn.show"), l = (await sample("deck.learn.list")).items.find((x: Any) => x.item.id === p.id); l.item.state = "active"; l.item.revision++; if (s.item.id === p.id) s.item = l.item; return { ...s, item: l.item }; }
        case "deck.learn.curator.set": { const s = await sample("deck.learn.curator.get"); Object.assign(s.settings, p); return s; }
        default: return sample(m);
      }
    };
    const r = structuredClone(await answer());
    if (has("moves") && m === "deck.learn.show") { const n = asked.filter((x) => x.method === m).length; r.item.revision += n; r.version.body.script = `#!/bin/sh\necho ${n}`; }
    return r;
  };
}
