import { For, Show, createMemo, createResource, createSignal, createEffect, on, type JSX } from "solid-js";
import Reveal from "./Reveal";
import { api } from "../api";
import {
  CLIENTS, KIND_TITLE, kindTitle, STATUS, STATUS_ORDER, actionOf, actionsOf, baseAfter, bulkPick, comparedBefore, expectedOf, elsewhereOf, nextAction, clientUse, countByStatus, diffLines, filterRows, foldDiff, groupRows, pairRepos, planOf, planSize, relined, tellApart, briefName, scopeRows, skipChange, textsOf,
  type NodeName, type Elsewhere, type Expected, type Manifest, type RepoRef, type SharedRepo, type SyncAction, type SyncContent, type SyncObj, type SyncRow, type SyncStatus,
} from "../harness-sync";
import { hideInFile, hideInLine } from "../harness-mask";
import { lexicon, plural } from "../lexicon";
import { wording } from "../lexicon/copy";
import { Badge, Button, Dialog, FoldIcon, Icon, IconButton, Notice, Outcome, RegionTitle, Tag } from "../ui";

/**
 * HARNESS › SYNC: the personal harness (`~/.claude`, user MCP servers) and
 * the harness of every repository both machines have, side by side. Each machine's deck-server lists its objects
 * with hashes and keeps the hashes both had at the last sync, so a row
 * says which side changed; Deck only carries contents between them.
 */
export interface SyncMachine { id: string; name: string; remote: boolean }

interface Compared { pair: string; left: Manifest; right: Manifest; rows: SyncRow[]; elsewhere: Record<string, Elsewhere>; skipped: string[]; lastSync: number; repos: SharedRepo[]; onlyLeft: RepoRef[]; onlyRight: RepoRef[] }

/** Repositories as each side's deck-server takes them. */
const sideRepos = (repos: SharedRepo[], side: "left" | "right") => repos.map((r) => ({ key: r.key, root: r[side] }));

const when = (ms: number) => (ms ? new Date(ms).toLocaleString([], { day: "2-digit", month: "2-digit", hour: "2-digit", minute: "2-digit" }) : "");
const short = (h: string | null) => h ?? "—";
const PICK_KEY = "deck.harness.sync.pair";

function storedPair(): [string, string] | null {
  try { const v = JSON.parse(localStorage.getItem(PICK_KEY) ?? "null"); return Array.isArray(v) && v.length === 2 ? [String(v[0]), String(v[1])] : null; } catch { return null; }
}

export default function HarnessSync(p: { machines: SyncMachine[]; reposOf: (server: string) => RepoRef[]; modeToggle: JSX.Element; onApplied?: (servers: string[]) => void }) {
  // The pair: remembered, else this computer on the left and the first other machine on the right.
  const valid = (id: string | undefined) => !!id && p.machines.some((m) => m.id === id);
  const [pick, setPickRaw] = createSignal<[string, string] | null>(storedPair());
  const pair = createMemo<[string, string] | null>(() => {
    const s = pick();
    if (s && valid(s[0]) && valid(s[1]) && s[0] !== s[1]) return s;
    const local = p.machines.find((m) => !m.remote) ?? p.machines[0];
    const other = p.machines.find((m) => m.id !== local?.id);
    return local && other ? [local.id, other.id] : null;
  });
  const setPair = (v: [string, string]) => { setPickRaw(v); try { localStorage.setItem(PICK_KEY, JSON.stringify(v)); } catch { /* per-viewer convenience */ } };
  const names = createMemo(() => { const at = (i: 0 | 1) => p.machines.find((m) => m.id === pair()?.[i]) ?? { id: "", name: "?" }; return tellApart(at(0), at(1)); });
  const leftName = () => names()[0].full;
  const rightName = () => names()[1].full;
  const briefLeft = () => briefName(names()[0]);
  const briefRight = () => briefName(names()[1]);
  /** The machines a list offers: equal names by their ids. */
  const offered = (m: SyncMachine) => (p.machines.some((x) => x.id !== m.id && x.name.trim().toUpperCase() === m.name.trim().toUpperCase()) ? `${m.name} · ${m.id}` : m.name).toUpperCase();

  /** Remembered skips on their way to the machines, one after another; a comparison waits for them. */
  let saving: Promise<unknown> = Promise.resolve();
  const [tick, setTick] = createSignal(0);
  const repoKey = createMemo(() => { const pr = pair(); return pr ? JSON.stringify([p.reposOf(pr[0]), p.reposOf(pr[1])]) : ""; });
  const [data, { refetch }] = createResource(() => { const pr = pair(); return pr ? { l: pr[0], r: pr[1], t: tick(), k: repoKey() } : false; }, async ({ l, r, k }): Promise<Compared> => {
    const [lr, rr] = JSON.parse(k) as [RepoRef[], RepoRef[]];
    const { shared, onlyLeft, onlyRight } = pairRepos(lr, rr);
    await saving;
    const [left, right] = await Promise.all([
      api.machine<Manifest>(l, "deck.harness.sync.manifest", { repos: sideRepos(shared, "left") }),
      api.machine<Manifest>(r, "deck.harness.sync.manifest", { repos: sideRepos(shared, "right") }),
    ]);
    if (left.machine === right.machine) throw new Error(wording.loadoutSync.sameMachine);
    const c = await api.machine<{ rows: SyncRow[]; last_sync_ms: number; skipped?: string[] }>(l, "deck.harness.sync.compare", { peer: right.machine, objects: right.objects, repos: sideRepos(shared, "left") });
    // Repositories only one machine has are not compared, but a thing copied there by hand
    // (another name, or into a repository) must not show up as new: look it up in them too.
    // Each by itself: a file that cannot be read in one of them does not hide the others.
    const extra = async (srv: string, only: RepoRef[]) => (await Promise.all(only.map((x) =>
      api.machine<Manifest>(srv, "deck.harness.sync.manifest", { repos: [{ key: x.key, root: x.root }] }).then((m) => m.objects.filter((o) => o.scope)).catch(() => [] as SyncObj[])))).flat();
    const [xl, xr] = await Promise.all([extra(l, onlyLeft), extra(r, onlyRight)]);
    const elsewhere = elsewhereOf(c.rows, [...left.objects, ...xl], [...right.objects, ...xr]);
    return { pair: `${l} ${r}`, left, right, rows: c.rows, elsewhere, skipped: c.skipped ?? [], lastSync: c.last_sync_ms, repos: shared, onlyLeft, onlyRight };
  });
  /** The comparison of this very pair (after a change of sides the old one is the other way round), or none after a failure: reading a failed resource throws, and that would take the whole window down. */
  const got = () => { const d = data.error ? undefined : data(); return d?.pair === pair()?.join(" ") ? d : undefined; };
  const reposL = () => sideRepos(got()?.repos ?? [], "left");
  const reposR = () => sideRepos(got()?.repos ?? [], "right");
  const rows = () => got()?.rows ?? [];
  // Asked once: a condition of its own inside the markup could still be read after the comparison is gone.
  const lastSync = () => { const d = got(); return d ? (d.lastSync ? `last sync ${when(d.lastSync)}` : "never synced") : ""; };
  const errorText = () => {
    const e = String(data.error ?? "");
    return /unknown (machine )?method/i.test(e) ? wording.loadoutSync.older : e;
  };

  // Per-row choices, reset when the comparison is redone.
  const [picked, setPicked] = createSignal<Record<string, SyncAction>>({});
  // → and ← mean other machines once the pair changes: a pick never outlives it.
  createEffect(on(() => pair()?.join(" "), () => setPicked({}), { defer: true }));
  /** The person's picks; SKIP is remembered on both machines, so it holds next time and from either side. */
  const choose = (picks: Record<string, SyncAction>) => {
    setPicked((s) => ({ ...s, ...picks }));
    const d = got(); const pr = pair();
    if (!d || !pr) return;
    const { skip, unskip } = skipChange(picks);
    for (const [ids, on] of [[skip, true], [unskip, false]] as const) {
      if (!ids.length) continue;
      // A deck-server older than this Deck does not know the method: the pick then lasts until RESCAN.
      saving = saving.then(() => Promise.allSettled([
        api.machine(pr[0], "deck.harness.sync.skip", { peer: d.right.machine, ids, skip: on }),
        api.machine(pr[1], "deck.harness.sync.skip", { peer: d.left.machine, ids, skip: on }),
      ]));
    }
  };
  const [filter, setFilter] = createSignal<SyncStatus | null>(null);
  const [query, setQuery] = createSignal("");
  const [sel, setSel] = createSignal<string | null>(null);
  const [showSame, setShowSame] = createSignal(false);
  const counts = createMemo(() => countByStatus(rows()));
  // What each row runs: the person's pick, else SKIP for a remembered skip or a thing the other machine already has elsewhere, else the server's default.
  const choice = createMemo<Record<string, SyncAction>>(() => {
    const auto: Record<string, SyncAction> = {};
    for (const id of Object.keys(got()?.elsewhere ?? {})) auto[id] = "none";
    for (const id of got()?.skipped ?? []) auto[id] = "none";
    return { ...auto, ...picked() };
  });
  const plan = createMemo(() => planOf(rows(), choice()));
  const unresolved = () => rows().filter((r) => r.status === "conflict" && actionOf(r, choice()) === "none").length;
  const shown = createMemo(() => {
    const f = filterRows(rows(), filter(), query());
    return showSame() || filter() || query() ? f : f.filter((r) => r.status !== "same");
  });
  const scopes = createMemo(() => scopeRows(shown(), got()?.repos ?? []).map((sc) => {
    const all = rows().filter((r) => (r.scope ?? "") === sc.scope);
    return { ...sc, groups: groupRows(sc.rows), total: all.length, differ: all.filter((r) => r.status !== "same").length, repo: got()?.repos.find((x) => x.key === sc.scope) };
  }));
  const row = () => rows().find((r) => r.id === sel()) ?? null;

  // The viewer: both sides' contents of the picked row.
  const [both] = createResource(() => { const r = row(); const pr = pair(); return r && pr ? { id: r.id, l: pr[0], r: pr[1], h: r.here, t: r.there } : false; }, async (q) => {
    const get = (srv: string, to: string, has: string | null, repos: { key: string; root: string }[]) => (has ? api.machine<{ objects: Record<string, SyncContent> }>(srv, "deck.harness.sync.get", { ids: [q.id], repos, to }).then((x) => x.objects[q.id]) : Promise.resolve(null));
    const [l, r] = await Promise.all([get(q.l, q.r, q.h, reposL()), get(q.r, q.l, q.t, reposR())]);
    return { left: textsOf(l), right: textsOf(r) };
  });
  const diffs = createMemo(() => {
    const b = both.error ? undefined : both();
    if (!b) return [];
    const names = [...new Set([...Object.keys(b.left), ...Object.keys(b.right)])].sort();
    // Old → new: from the side that kept the base to the side that changed.
    const r = row();
    const flip = r?.status === "there" || r?.status === "newthere" || r?.status === "delhere";
    // What an MCP server or a hook is made of comes as JSON without a file.
    const path = (n: string) => (n === "json" ? "x.json" : n);
    return names.map((n) => {
      const a = flip ? b.left[n] ?? "" : b.right[n] ?? "";
      const z = flip ? b.right[n] ?? "" : b.left[n] ?? "";
      return { name: n, lines: foldDiff(relined(diffLines(a, z), hideInFile(path(n), a, true), hideInFile(path(n), z, true))) };
    });
  });

  // APPLY: contents from the side that has them to the other, then the new base on both.
  const [applying, setApplying] = createSignal(false);
  const [confirm, setConfirm] = createSignal(false);
  const [notice, setNotice] = createSignal<{ text: string; bad?: boolean } | null>(null);
  const apply = async () => {
    const d = got(); const pr = pair();
    if (!d || !pr) return;
    const pl = plan(), had = expectedOf(d.rows, pl);
    setApplying(true); setNotice(null);
    try {
      const written: Record<string, string> = {};
      const rl = reposL(), rr = reposR();
      const carry = async (from: string, to: string, ids: string[], rf: typeof rl, rt: typeof rl, expected: Expected) => {
        if (!ids.length) return;
        const contents = await api.machine<{ objects: Record<string, SyncContent> }>(from, "deck.harness.sync.get", { ids, repos: rf, to });
        // Gone since the comparison: writing that would delete the other side's.
        const gone = ids.filter((id) => !contents.objects[id]);
        if (gone.length) throw new Error(`changed since the comparison: ${gone.join(", ")}`);
        const res = await api.machine<{ objects: SyncObj[] }>(to, "deck.harness.sync.put", { objects: contents.objects, repos: rt, expected });
        for (const o of res.objects) written[o.id] = o.hash;
      };
      await carry(pr[0], pr[1], pl.push, rl, rr, had.push);
      await carry(pr[1], pr[0], pl.pull, rr, rl, had.pull);
      const drop = (ids: string[]) => Object.fromEntries(ids.map((id) => [id, null]));
      if (pl.deleteHere.length) await api.machine(pr[0], "deck.harness.sync.put", { objects: drop(pl.deleteHere), repos: rl, expected: had.deleteHere });
      if (pl.deleteThere.length) await api.machine(pr[1], "deck.harness.sync.put", { objects: drop(pl.deleteThere), repos: rr, expected: had.deleteThere });
      const hashes = baseAfter(d.rows, pl, written);
      await api.machine(pr[0], "deck.harness.sync.record", { peer: d.right.machine, hashes });
      await api.machine(pr[1], "deck.harness.sync.record", { peer: d.left.machine, hashes });
      const made = await renderClients();
      setNotice({ text: wording.loadoutSync.applied(planSize(pl), made) });
      setPicked({}); setConfirm(false); setTick((t) => t + 1);
      const changed = [...(pl.pull.length || pl.deleteHere.length ? [pr[0]] : []), ...(pl.push.length || pl.deleteThere.length ? [pr[1]] : [])];
      if (changed.length) p.onApplied?.(changed);
    } catch (e) {
      setNotice({ bad: true, text: wording.loadoutSync.failed(e) });
      // Picked for what is no longer there: the person looks at the new rows first.
      if (comparedBefore(e)) { setPicked({}); setConfirm(false); setTick((t) => t + 1); }
    } finally {
      setApplying(false);
    }
  };

  // Codex, Copilot and Gemini files made again from Claude's on both machines.
  const [rendering, setRendering] = createSignal(false);
  const renderClients = async (): Promise<string> => {
    const pr = pair();
    if (!pr) return "";
    const res = await Promise.all(pr.map((id) => api.machine<{ written: string[]; removed: string[]; skipped: { path: string; why: string }[] }>(id, "deck.harness.sync.render").catch(() => null)));
    const n = res.reduce((a, r) => a + (r ? r.written.length + r.removed.length : 0), 0);
    const skipped = res.reduce((a, r) => a + (r?.skipped.length ?? 0), 0);
    return n || skipped ? ` · client files: ${n} updated${skipped ? `, ${skipped} left as they were (own)` : ""}` : "";
  };
  const regenerate = async () => {
    setRendering(true); setNotice(null);
    try { const m = await renderClients(); setNotice({ text: `client files${m ? m.replace(" · client files", "") : ": nothing to change"}` }); }
    catch (e) { setNotice({ bad: true, text: String(e) }); }
    finally { setRendering(false); }
  };
  const installed = (client: string) => client === "claude" || !!got()?.left.clients?.includes(client) || !!got()?.right.clients?.includes(client);
  const where = (client: string, left = leftName(), right = rightName()) => [got()?.left.clients?.includes(client) ? left : "", got()?.right.clients?.includes(client) ? right : ""].filter(Boolean).join(", ");

  const Clients = (q: { r: SyncRow }) => {
    const use = () => clientUse(q.r.scope ?? "", q.r.kind, q.r.name);
    return (
      <span class="hs-cl">
        <For each={CLIENTS}>{(c) => (
          <i classList={{ on: !!use()[c.id] && installed(c.id), off: !use()[c.id] }} title={`${c.name}: ${use()[c.id] ? (installed(c.id) ? use()[c.id] : `${use()[c.id]} · not installed`) : "cannot use this"}`}>
            {use()[c.id] ? c.letter : "–"}
          </i>
        )}</For>
      </span>
    );
  };

  const Pill = (q: { s: SyncStatus }) => (
    <Badge color={STATUS[q.s].color} solid={STATUS[q.s].fill}>{STATUS[q.s].label}</Badge>
  );

  const Row = (q: { r: SyncRow }) => {
    const opts = () => actionsOf(q.r.status, leftName(), rightName()), briefly = () => actionsOf(q.r.status, briefLeft(), briefRight());
    const label = (of: ReturnType<typeof opts>) => of.find((o) => o.value === act())?.label ?? "SKIP";
    const act = () => actionOf(q.r, choice());
    const also = () => got()?.elsewhere[q.r.id];
    const alsoText = (e: Elsewhere, left = leftName(), right = rightName()) => `${e.same ? "same content" : "same name, other content"} on ${q.r.status === "newhere" ? right : left}${e.scope ? ` in ${e.scope.toUpperCase()}` : ""}${e.name !== q.r.name ? ` as ${e.name}` : ""}`;
    const flip = () => choose({ [q.r.id]: nextAction(q.r.status, act()) });
    const remembered = () => act() === "none" && !picked()[q.r.id] && !!got()?.skipped.includes(q.r.id);
    return (
        <div class="hs-row ui-row" classList={{ sel: sel() === q.r.id, "is-skip": q.r.status !== "same" && act() === "none" }} onClick={() => setSel(q.r.id)} onDblClick={() => flip()} onMouseDown={(e) => { if (e.detail > 1) e.preventDefault(); }}
          title={`${q.r.name}${q.r.description ? ` — ${hideInLine(q.r.description)}` : ""}${also() ? `\n${alsoText(also()!)}` : ""}${remembered() ? "\nSKIP remembered for these two machines" : ""}`}>
          <Pill s={q.r.status} />
          <span class="hs-who"><button type="button" class="hs-open" aria-current={sel() === q.r.id ? "true" : undefined}>{q.r.name}</button><Show when={also()}>{(e) => <span class="hs-also" classList={{ same: e().same }}>{alsoText(e(), briefLeft(), briefRight())}</span>}</Show></span>
          <Clients r={q.r} />
          <span class={`hs-h ${["here", "conflict", "newhere", "delthere"].includes(q.r.status) ? "on" : ""}`}>{short(q.r.here)}</span>
          <span class={`hs-h ${["there", "conflict", "newthere", "delhere"].includes(q.r.status) ? "on" : ""}`}>{short(q.r.there)}</span>
          <Show when={opts().length} fallback={<span class="hs-h">—</span>}>
            <button type="button" class="hs-act" classList={{ on: act() !== "none" }} style={{ "--c": STATUS[q.r.status].color }}
              title={`${label(opts())}\ndouble-click to switch`} onDblClick={(e) => { e.stopPropagation(); flip(); }} onMouseDown={(e) => { if (e.detail > 1) e.preventDefault(); }}
              onClick={(e) => { if (e.detail === 0) { e.stopPropagation(); flip(); } }} aria-label={label(opts())}>
              {label(briefly())}
            </button>
          </Show>
        </div>
    );
  };

  const [shut, setShut] = createSignal<Record<string, boolean>>({});
  /** A node's name where there is not enough room: first goes what both have in common. */
  const Name = (q: { of: NodeName }) => <span class="hs-nm"><Show when={q.of.head}><span class="a">{q.of.head}</span></Show><span class="b">{q.of.tail}</span></span>;
  /** One side: what it is in this comparison, and its machine. The list has the whole names; taking the other side's machine swaps them. */
  const Side = (q: { role: string; i: 0 | 1 }) => (
    <label class="hs-side" title={names()[q.i].full}>
      <span class="micro">{q.role}</span>
      <span class="hs-sel">
        <select class="ui-field asel" value={pair()?.[q.i] ?? ""} onChange={(e) => { const now = pair(), v = e.currentTarget.value; if (!now) return; const o = now[1 - q.i] === v ? now[q.i] : now[1 - q.i]; setPair(q.i ? [o, v] : [v, o]); }}>
          <For each={p.machines}>{(m) => <option value={m.id} selected={m.id === pair()?.[q.i]}>{offered(m)}</option>}</For>
        </select>
        <span class="hs-over" aria-hidden="true"><Name of={names()[q.i]} /></span>
      </span>
    </label>
  );

  return (
    <section class="archive harness hsync">
      <div class="arc-head ui-bar">
        <RegionTitle>{lexicon.sections.loadout}</RegionTitle>
        {p.modeToggle}
        <Show when={p.machines.length > 1} fallback={<span class="micro">{wording.loadoutSync.needTwo}</span>}>
          <div class="hs-pair">
            <Side role="HERE" i={0} />
            <IconButton label="swap sides" title="swap sides" onClick={() => { const pr = pair(); if (pr) setPair([pr[1], pr[0]]); }}><Icon name="action.swap" /></IconButton>
            <Side role="THERE" i={1} />
          </div>
        </Show>
        <input class="ui-field arc-q hs-q" placeholder="search: name, kind…" value={query()} onInput={(e) => setQuery(e.currentTarget.value)} />
        <Show when={notice()}>{(m) => <Outcome of={m()} />}</Show>
        <span class="hs-do">
        <Button disabled={data.loading} onClick={() => { setPicked({}); refetch(); }} icon={<Icon name="action.refresh" />}>{wording.loadout.scan}</Button>
        <Button disabled={!got() || rendering() || applying()} onClick={regenerate}
          title={wording.loadoutSync.clientsHint} icon={rendering() ? undefined : <Icon name="nav.file" />}>{rendering() ? "MAKING…" : "CLIENT FILES"}</Button>
        <Button variant="primary" disabled={!planSize(plan()) || applying() || data.loading} onClick={() => setConfirm(true)}
          title={unresolved() ? `${unresolved()} conflict(s) skipped until you pick a side` : "run every row's action"}>{wording.loadoutSync.apply(planSize(plan()))}</Button>
        </span>
      </div>

      <Show when={rows().length}>
        <div class="hs-sum">
          <span class="micro">{plural(rows().length, "object")} · {leftName()} ⇄ {rightName()} · {lastSync()}</span>
          <Tag selected={!filter()} count={rows().length} onClick={() => setFilter(null)}>ALL</Tag>
          <For each={STATUS_ORDER.filter((s) => counts()[s])}>{(s) => (
            <Tag color={STATUS[s].color} selected={filter() === s} count={counts()[s]} onClick={() => setFilter(filter() === s ? null : s)}>{STATUS[s].label}</Tag>
          )}</For>
        </div>
      </Show>

      <div class="hs-box">
      <div class="hsplit hs-split">
        <div class="hlist">
          <Show when={pair()} fallback={<div class="arc-empty">NEEDS TWO MACHINES</div>}>
            <Show when={!data.error} fallback={<div class="src-err" role="alert"><Notice tone="danger">{errorText()}</Notice></div>}>
              <Show when={got()} fallback={<div class="arc-empty">COMPARING…</div>}>
                <div class="hs-cols"><span>STATUS</span><span>OBJECT</span><span title="Claude · Codex · Copilot · Gemini">C X P G</span><span title={leftName()}>HERE</span><span title={rightName()}>THERE</span><span>ACTION</span></div>
                <For each={scopes()}>{(sc) => (
                  <div class="hs-scope">
                    <div class="hs-hd ui-row" classList={{ personal: !sc.scope }} onClick={() => setShut((s) => ({ ...s, [`@${sc.scope}`]: !s[`@${sc.scope}`] }))}>
                      <button type="button" class="nm" aria-expanded={!shut()[`@${sc.scope}`]}>{sc.title}</button>
                      <span class="eq-path">{sc.repo ? `${sc.repo.left}  ⇄  ${sc.repo.right}` : "~/.claude · applies everywhere on that machine"}</span>
                      <Show when={sc.differ} fallback={<Badge tone="success">{wording.loadoutSync.inSync}</Badge>}>
                        {(n) => <Badge color="var(--status-sync-summary)">{n()} DIFFER</Badge>}
                      </Show>
                      <span class="lo-n">{sc.total}</span><FoldIcon open={!shut()[`@${sc.scope}`]} />
                    </div>
                    <Reveal when={!shut()[`@${sc.scope}`]}>
                      <div class="hs-body">
                        <For each={sc.groups}>{(g) => (
                          <div class="hs-kind">
                            <div class="lo-hd is-click" onClick={() => setShut((s) => ({ ...s, [`${sc.scope}/${g.kind}`]: !s[`${sc.scope}/${g.kind}`] }))}>
                              <button type="button" class="nm" aria-expanded={!shut()[`${sc.scope}/${g.kind}`]}>{kindTitle(g.kind)}</button>
                              <Show when={g.rows.some((r) => r.status !== "same")}>
                                <Button size="compact" title={`every ${kindTitle(g.kind)} row here: sync`} onClick={(e) => { e.stopPropagation(); choose(bulkPick(g.rows, true)); }}>SYNC ALL</Button>
                                <Button size="compact" title={`every ${kindTitle(g.kind)} row here: skip`} onClick={(e) => { e.stopPropagation(); choose(bulkPick(g.rows, false)); }}>SKIP ALL</Button>
                              </Show>
                              <span class="lo-n">{g.rows.length}</span><FoldIcon open={!shut()[`${sc.scope}/${g.kind}`]} />
                            </div>
                            <Reveal when={!shut()[`${sc.scope}/${g.kind}`]}>
                              <For each={g.rows}>{(r) => <Row r={r} />}</For>
                            </Reveal>
                          </div>
                        )}</For>
                        <Show when={!sc.total}><p class="hs-none">{wording.loadoutSync.none}</p></Show>
                      </div>
                    </Reveal>
                  </div>
                )}</For>
                <Show when={!filter() && !query() && counts().same}>
                  <button type="button" class="hs-same" aria-expanded={showSame()} onClick={() => setShowSame(!showSame())}><FoldIcon open={showSame()} /> {showSame() ? "hide" : "show"} {counts().same} that match on both machines</button>
                </Show>
                <Show when={(got()?.onlyLeft.length ?? 0) + (got()?.onlyRight.length ?? 0)}>
                  <div class="hs-never">
                    <div class="hd">REPOSITORIES ON ONE MACHINE ONLY · NOT COMPARED</div>
                    <For each={got()?.onlyLeft ?? []}>{(r) => <span class="k" title={r.root}>{r.name} · {leftName()}</span>}</For>
                    <For each={got()?.onlyRight ?? []}>{(r) => <span class="k" title={r.root}>{r.name} · {rightName()}</span>}</For>
                    <div class="m">{wording.loadoutSync.cloneHint}</div>
                  </div>
                </Show>
                <div class="hs-never">
                  <div class="hd">NEVER SYNCED · STAYS ON EACH MACHINE</div>
                  <span class="k">settings.local.json</span><span class="k">env &amp; API key helpers</span><span class="k">MCP env &amp; headers</span><span class="k">{wording.loadoutSync.neverIdentities}</span><span class="k">transcripts &amp; history</span><span class="k">CLAUDE.local.md</span>
                  <div class="m">The home and repository folders inside settings, hooks and MCP servers are kept as {"{{HOME}}"} and {"{{REPO}}"} and filled in by each machine. Codex, Copilot and Gemini files that Deck makes from the Claude ones are never compared; files you made in those clients yourself are.</div>
                </div>
              </Show>
            </Show>
          </Show>
        </div>
        <div class="hgrip" />
        <div class="hview">
          <Show when={row()} fallback={<div class="arc-empty">PICK AN OBJECT</div>}>
            {(r) => (
              <>
                <div class="hvh">
                  <div class="hvh-l">
                    <div class="hvh-t"><span class="nm">{r().name}</span><span class="hvh-k">{kindTitle(r().kind)}</span><Pill s={r().status} /></div>
                    <div class="hvh-p">{r().scope ? `${got()?.repos.find((x) => x.key === r().scope)?.name ?? r().scope} · ` : ""}{hideInLine(r().description ?? r().id)}</div>
                  </div>
                </div>
                <div class="hs-tri" style={{ "--c": STATUS[r().status].color }}>
                  <div class={`m ${["here", "conflict", "newhere", "delthere"].includes(r().status) ? "ch" : ""}`}><div class="l">HERE</div><div class="n" title={leftName()}><Name of={names()[0]} /></div><div class="h">{short(r().here)}</div><div class="w">{r().here ? when(r().here_mtime_ms) : "none"}</div></div>
                  <div class="ar">{r().status === "same" ? "=" : "≠"}</div>
                  <div class="m base"><div class="l">BASE</div><div class="n">LAST SYNC</div><div class="h">{short(r().base)}</div><div class="w">{r().base ? when(got()?.lastSync ?? 0) : "never synced"}</div></div>
                  <div class="ar">{r().status === "same" ? "=" : "≠"}</div>
                  <div class={`m ${["there", "conflict", "newthere", "delhere"].includes(r().status) ? "ch" : ""}`}><div class="l">THERE</div><div class="n" title={rightName()}><Name of={names()[1]} /></div><div class="h">{short(r().there)}</div><div class="w">{r().there ? when(r().there_mtime_ms) : "none"}</div></div>
                </div>
                <Show when={r().status === "conflict"}>
                  <div class="hs-sub" style="color:var(--status-sync-conflict)">RESOLVE</div>
                  <div class="hs-resolve">
                    <Button title={leftName()} aria-label={`TAKE ${leftName()} →`} onClick={() => choose({ [r().id]: "push" })}>TAKE {briefLeft()} →</Button>
                    <Button title={rightName()} aria-label={`← TAKE ${rightName()}`} onClick={() => choose({ [r().id]: "pull" })}>← TAKE {briefRight()}</Button>
                    <span class="micro">{r().base ? "changed on both machines since the last sync" : "differs and was never synced: pick the one to keep"}</span>
                  </div>
                </Show>
                <div class="hs-sub">CLIENTS</div>
                <div class="hs-clients">
                  <For each={CLIENTS}>{(c) => { const u = () => clientUse(r().scope ?? "", r().kind, r().name)[c.id]; return (
                    <div classList={{ off: !u() }}><b>{c.letter}</b><span class="n">{c.name}</span>
                      <span class="w">{!u() ? "cannot use this" : u() === "source" ? "the source" : u()}</span>
                      <span class="w is-at" title={where(c.id)}>{c.id === "claude" || !u() ? "" : where(c.id, briefLeft(), briefRight()) || "not installed"}</span>
                    </div>
                  ); }}</For>
                </div>
                <div class="hs-sub">DIFF · {["there", "newthere", "delhere"].includes(r().status) ? `${leftName()} → ${rightName()}` : `${rightName()} → ${leftName()}`}</div>
                <Show when={!both.loading} fallback={<div class="chat-note">loading…</div>}>
                  <Show when={!both.error} fallback={<Notice tone="danger"><span role="alert">{String(both.error)}</span></Notice>}>
                    <For each={diffs()}>{(d) => (
                      <>
                        <div class="hs-file">{d.name}</div>
                        <div class="hs-diff">
                          <For each={d.lines}>{(l) => l.t === "fold"
                            ? <div class="f">… {l.n} unchanged lines</div>
                            : <div class={l.t}>{l.t === "add" ? "+ " : l.t === "del" ? "- " : "  "}{l.s}</div>}</For>
                        </div>
                      </>
                    )}</For>
                  </Show>
                </Show>
              </>
            )}
          </Show>
        </div>
      </div>
      </div>

      {/* The heading as a list of parts, not plain text: its text and the space before the crumb stay two text nodes, as they always were here (Dialog's `title`). */}
      <Reveal as="window" when={confirm()}>
        <Dialog onClose={() => setConfirm(false)} busy={applying()} size="wide" class="xfer" tone={plan().deleteThere.length || plan().deleteHere.length ? "danger" : "neutral"} icon="action.refresh"
          title={[wording.loadoutSync.title(planSize(plan()))]} crumb={<span>› {leftName()} ⇄ {rightName()}</span>} 
          actions={<>
            <Button keyName="Esc" disabled={applying()} onClick={() => setConfirm(false)}>CANCEL</Button>
            <Button variant="primary" disabled={applying()} onClick={apply}>{applying() ? wording.loadoutSync.applying : lexicon.actions.loadout.sync}</Button>
          </>}>
          <div class="xfer-list hs-plan">
            <For each={[
              { title: `→ TO ${rightName()}`, c: "var(--status-sync-here)", ids: plan().push },
              { title: `← TO ${leftName()}`, c: "var(--status-sync-there)", ids: plan().pull },
              { title: `DELETE ON ${rightName()}`, c: "var(--status-sync-deleted)", ids: plan().deleteThere },
              { title: `DELETE ON ${leftName()}`, c: "var(--status-sync-deleted)", ids: plan().deleteHere },
            ].filter((g) => g.ids.length)}>{(g) => (
              <div class="hs-pg" style={{ "--c": g.c }}>
                <div class="hd">{g.title} <span class="micro">{g.ids.length}</span></div>
                <For each={g.ids}>{(id) => { const r = rows().find((x) => x.id === id)!; return (
                  <div class="xfer-row"><Pill s={r.status} /><span class="nm">{r.name}</span><span class="micro path">{r.scope ? `${got()?.repos.find((x) => x.key === r.scope)?.name ?? r.scope} · ` : ""}{KIND_TITLE[r.kind] ?? r.kind}</span></div>
                ); }}</For>
              </div>
            )}</For>
          </div>
          <div class="micro xfer-sum">{wording.loadoutSync.neverTravel}</div>
          <Show when={unresolved()}><Notice tone="warning">{unresolved()} conflict{unresolved() === 1 ? "" : "s"} not resolved: skipped, stays CONFLICT.</Notice></Show>
          <Show when={notice()?.bad}><Notice tone="danger">{notice()!.text}</Notice></Show>
        </Dialog>
      </Reveal>
    </section>
  );
}
