import { For, Show, createMemo, createResource, createSignal, createEffect, on, type JSX } from "solid-js";
import Reveal from "./Reveal";
import { api } from "../api";
import {
  CLIENTS, STATUS, STATUS_ORDER, actionOf, actionsOf, baseAfter, bulkPick, elsewhereOf, nextAction, clientUse, countByStatus, diffLines, filterRows, foldDiff, groupRows, pairRepos, planOf, planSize, scopeRows, skipChange, textsOf,
  type Elsewhere, type Manifest, type RepoRef, type SharedRepo, type SyncAction, type SyncContent, type SyncObj, type SyncRow, type SyncStatus,
} from "../harness-sync";

/**
 * HARNESS › SYNC: the personal harness (`~/.claude`, user MCP servers) and
 * the harness of every repository both machines have, side by side. Each machine's deck-server lists its objects
 * with hashes and keeps the hashes both had at the last sync, so a row
 * says which side changed; Deck only carries contents between them.
 */
export interface SyncMachine { id: string; name: string; remote: boolean }

interface Compared { left: Manifest; right: Manifest; rows: SyncRow[]; elsewhere: Record<string, Elsewhere>; skipped: string[]; lastSync: number; repos: SharedRepo[]; onlyLeft: RepoRef[]; onlyRight: RepoRef[] }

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
  const nameOf = (id: string | undefined) => (p.machines.find((m) => m.id === id)?.name ?? "?").toUpperCase();
  const leftName = () => nameOf(pair()?.[0]);
  const rightName = () => nameOf(pair()?.[1]);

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
    if (left.machine === right.machine) throw new Error("both servers are on the same machine: pick another one");
    const c = await api.machine<{ rows: SyncRow[]; last_sync_ms: number; skipped?: string[] }>(l, "deck.harness.sync.compare", { peer: right.machine, objects: right.objects, repos: sideRepos(shared, "left") });
    // Repositories only one machine has are not compared, but a thing copied there by hand
    // (another name, or into a repository) must not show up as new: look it up in them too.
    const extra = (srv: string, only: RepoRef[]) => (only.length
      ? api.machine<Manifest>(srv, "deck.harness.sync.manifest", { repos: only.map((x) => ({ key: x.key, root: x.root })) }).then((m) => m.objects.filter((o) => o.scope)).catch(() => [])
      : Promise.resolve([] as SyncObj[]));
    const [xl, xr] = await Promise.all([extra(l, onlyLeft), extra(r, onlyRight)]);
    const elsewhere = elsewhereOf(c.rows, [...left.objects, ...xl], [...right.objects, ...xr]);
    return { left, right, rows: c.rows, elsewhere, skipped: c.skipped ?? [], lastSync: c.last_sync_ms, repos: shared, onlyLeft, onlyRight };
  });
  const reposL = () => sideRepos(data()?.repos ?? [], "left");
  const reposR = () => sideRepos(data()?.repos ?? [], "right");
  const rows = () => (data.error ? [] : data()?.rows ?? []);
  const errorText = () => {
    const e = String(data.error ?? "");
    return /unknown (machine )?method/i.test(e) ? "deck-server on one of these machines is older than this Deck: update it to sync here" : e;
  };

  // Per-row choices, reset when the comparison is redone.
  const [picked, setPicked] = createSignal<Record<string, SyncAction>>({});
  // → and ← mean other machines once the pair changes: a pick never outlives it.
  createEffect(on(() => pair()?.join(" "), () => setPicked({}), { defer: true }));
  /** The person's picks; SKIP is remembered on both machines, so it holds next time and from either side. */
  const choose = (picks: Record<string, SyncAction>) => {
    setPicked((s) => ({ ...s, ...picks }));
    const d = data(); const pr = pair();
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
    for (const id of Object.keys(data()?.elsewhere ?? {})) auto[id] = "none";
    for (const id of data()?.skipped ?? []) auto[id] = "none";
    return { ...auto, ...picked() };
  });
  const plan = createMemo(() => planOf(rows(), choice()));
  const unresolved = () => rows().filter((r) => r.status === "conflict" && actionOf(r, choice()) === "none").length;
  const shown = createMemo(() => {
    const f = filterRows(rows(), filter(), query());
    return showSame() || filter() || query() ? f : f.filter((r) => r.status !== "same");
  });
  const scopes = createMemo(() => scopeRows(shown(), data()?.repos ?? []).map((sc) => {
    const all = rows().filter((r) => (r.scope ?? "") === sc.scope);
    return { ...sc, groups: groupRows(sc.rows), total: all.length, differ: all.filter((r) => r.status !== "same").length, repo: data()?.repos.find((x) => x.key === sc.scope) };
  }));
  const row = () => rows().find((r) => r.id === sel()) ?? null;

  // The viewer: both sides' contents of the picked row.
  const [both] = createResource(() => { const r = row(); const pr = pair(); return r && pr ? { id: r.id, l: pr[0], r: pr[1], h: r.here, t: r.there } : false; }, async (q) => {
    const get = (srv: string, has: string | null, repos: { key: string; root: string }[]) => (has ? api.machine<{ objects: Record<string, SyncContent> }>(srv, "deck.harness.sync.get", { ids: [q.id], repos }).then((x) => x.objects[q.id]) : Promise.resolve(null));
    const [l, r] = await Promise.all([get(q.l, q.h, reposL()), get(q.r, q.t, reposR())]);
    return { left: textsOf(l), right: textsOf(r) };
  });
  const diffs = createMemo(() => {
    const b = both();
    if (!b) return [];
    const names = [...new Set([...Object.keys(b.left), ...Object.keys(b.right)])].sort();
    // Old → new: from the side that kept the base to the side that changed.
    const r = row();
    const flip = r?.status === "there" || r?.status === "newthere" || r?.status === "delhere";
    return names.map((n) => {
      const a = flip ? b.left[n] ?? "" : b.right[n] ?? "";
      const z = flip ? b.right[n] ?? "" : b.left[n] ?? "";
      return { name: n, lines: foldDiff(diffLines(a, z)) };
    });
  });

  // APPLY: contents from the side that has them to the other, then the new base on both.
  const [applying, setApplying] = createSignal(false);
  const [confirm, setConfirm] = createSignal(false);
  const [notice, setNotice] = createSignal<string | null>(null);
  const apply = async () => {
    const d = data(); const pr = pair();
    if (!d || !pr) return;
    const pl = plan();
    setApplying(true); setNotice(null);
    try {
      const written: Record<string, string> = {};
      const rl = reposL(), rr = reposR();
      const carry = async (from: string, to: string, ids: string[], rf: typeof rl, rt: typeof rl) => {
        if (!ids.length) return;
        const got = await api.machine<{ objects: Record<string, SyncContent> }>(from, "deck.harness.sync.get", { ids, repos: rf });
        const res = await api.machine<{ objects: SyncObj[] }>(to, "deck.harness.sync.put", { objects: got.objects, repos: rt });
        for (const o of res.objects) written[o.id] = o.hash;
      };
      await carry(pr[0], pr[1], pl.push, rl, rr);
      await carry(pr[1], pr[0], pl.pull, rr, rl);
      const drop = (ids: string[]) => Object.fromEntries(ids.map((id) => [id, null]));
      if (pl.deleteHere.length) await api.machine(pr[0], "deck.harness.sync.put", { objects: drop(pl.deleteHere), repos: rl });
      if (pl.deleteThere.length) await api.machine(pr[1], "deck.harness.sync.put", { objects: drop(pl.deleteThere), repos: rr });
      const hashes = baseAfter(d.rows, pl, written);
      await api.machine(pr[0], "deck.harness.sync.record", { peer: d.right.machine, hashes });
      await api.machine(pr[1], "deck.harness.sync.record", { peer: d.left.machine, hashes });
      const made = await renderClients();
      setNotice(`✓ ${planSize(pl)} applied${made}`);
      setPicked({}); setConfirm(false); setTick((t) => t + 1);
      const changed = [...(pl.pull.length || pl.deleteHere.length ? [pr[0]] : []), ...(pl.push.length || pl.deleteThere.length ? [pr[1]] : [])];
      if (changed.length) p.onApplied?.(changed);
    } catch (e) {
      setNotice(`✕ ${String(e)}`);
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
    try { const m = await renderClients(); setNotice(`✓ client files${m ? m.replace(" · client files", "") : ": nothing to change"}`); }
    catch (e) { setNotice(`✕ ${String(e)}`); }
    finally { setRendering(false); }
  };
  const installed = (client: string) => client === "claude" || !!data()?.left.clients?.includes(client) || !!data()?.right.clients?.includes(client);
  const where = (client: string) => [data()?.left.clients?.includes(client) ? leftName() : "", data()?.right.clients?.includes(client) ? rightName() : ""].filter(Boolean).join(", ");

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
    <span class={`hs-pill ${STATUS[q.s].fill ? "fill" : ""}`} style={{ "--c": STATUS[q.s].color }}>{STATUS[q.s].label}</span>
  );

  const Row = (q: { r: SyncRow }) => {
    const opts = () => actionsOf(q.r.status, leftName(), rightName());
    const act = () => actionOf(q.r, choice());
    const also = () => data()?.elsewhere[q.r.id];
    const alsoText = (e: Elsewhere) => `${e.same ? "same content" : "same name, other content"} on ${q.r.status === "newhere" ? rightName() : leftName()}${e.scope ? ` in ${e.scope.toUpperCase()}` : ""}${e.name !== q.r.name ? ` as ${e.name}` : ""}`;
    const flip = () => choose({ [q.r.id]: nextAction(q.r.status, act()) });
    const remembered = () => act() === "none" && !picked()[q.r.id] && !!data()?.skipped.includes(q.r.id);
    return (
      <div class="ss-line">
        <div class={`ss hf hs-row ${sel() === q.r.id ? "sel" : ""} ${q.r.status !== "same" && act() === "none" ? "dim" : ""}`} onClick={() => setSel(q.r.id)} onDblClick={() => flip()} onMouseDown={(e) => { if (e.detail > 1) e.preventDefault(); }}
          title={`${q.r.name}${q.r.description ? ` — ${q.r.description}` : ""}${also() ? `\n≡ ${alsoText(also()!)}` : ""}${remembered() ? "\nSKIP remembered for these two machines" : ""}`}>
          <Pill s={q.r.status} />
          <span class="nm">{q.r.name}<Show when={also()}>{(e) => <span class="hs-also" classList={{ same: e().same }}>≡ {alsoText(e())}</span>}</Show></span>
          <Clients r={q.r} />
          <span class={`hs-h ${["here", "conflict", "newhere", "delthere"].includes(q.r.status) ? "on" : ""}`}>{short(q.r.here)}</span>
          <span class={`hs-h ${["there", "conflict", "newthere", "delhere"].includes(q.r.status) ? "on" : ""}`}>{short(q.r.there)}</span>
          <Show when={opts().length} fallback={<span class="hs-h">—</span>}>
            <span class="hs-act" classList={{ on: act() !== "none" }} style={{ "--c": STATUS[q.r.status].color }}
              title={`${opts().find((o) => o.value === act())?.label ?? "SKIP"}\ndouble-click to switch`} onDblClick={(e) => { e.stopPropagation(); flip(); }} onMouseDown={(e) => { if (e.detail > 1) e.preventDefault(); }}>
              {opts().find((o) => o.value === act())?.label ?? "SKIP"}
            </span>
          </Show>
        </div>
      </div>
    );
  };

  const [shut, setShut] = createSignal<Record<string, boolean>>({});

  return (
    <section class="archive harness hsync">
      <div class="arc-head">
        <span class="plate">Harness</span>
        {p.modeToggle}
        <Show when={p.machines.length > 1} fallback={<span class="micro">connect a server on another machine to sync with it</span>}>
          <div class="hs-pair">
            <select class="asel" value={pair()?.[0] ?? ""} onChange={(e) => { const r = pair()?.[1] ?? ""; const l = e.currentTarget.value; setPair([l, l === r ? pair()?.[0] ?? r : r]); }}>
              <For each={p.machines}>{(m) => <option value={m.id} selected={m.id === pair()?.[0]}>{m.name.toUpperCase()}</option>}</For>
            </select>
            <button class="abtn" title="swap sides" onClick={() => { const pr = pair(); if (pr) setPair([pr[1], pr[0]]); }}>⇄</button>
            <select class="asel" value={pair()?.[1] ?? ""} onChange={(e) => { const l = pair()?.[0] ?? ""; const r = e.currentTarget.value; setPair([r === l ? pair()?.[1] ?? l : l, r]); }}>
              <For each={p.machines}>{(m) => <option value={m.id} selected={m.id === pair()?.[1]}>{m.name.toUpperCase()}</option>}</For>
            </select>
          </div>
        </Show>
        <span class="micro">{data() ? (data()!.lastSync ? `last sync ${when(data()!.lastSync)}` : "never synced") : ""}</span>
        <input class="arc-q hs-q" placeholder="search: name, kind…" value={query()} onInput={(e) => setQuery(e.currentTarget.value)} />
        <span class="sp" />
        <Show when={notice()}>{(m) => <span class="micro" style={m().startsWith("✕") ? "color:var(--red)" : "color:var(--grn)"}>{m()}</span>}</Show>
        <button class="abtn" disabled={data.loading} onClick={() => { setPicked({}); refetch(); }}>↻ RESCAN</button>
        <button class="abtn" disabled={!data() || rendering() || applying()} onClick={regenerate}
          title="make the Codex, Copilot and Gemini files again from the Claude harness, on both machines">{rendering() ? "MAKING…" : "⟳ CLIENT FILES"}</button>
        <button class="abtn ok" disabled={!planSize(plan()) || applying() || data.loading} onClick={() => setConfirm(true)}
          title={unresolved() ? `${unresolved()} conflict(s) skipped until you pick a side` : "run every row's action"}>APPLY {planSize(plan())}</button>
      </div>

      <Show when={rows().length}>
        <div class="hs-sum">
          <span class="micro">{rows().length} objects · {leftName()} ⇄ {rightName()}</span>
          <button class={`chip ${filter() ? "" : "on"}`} onClick={() => setFilter(null)}>ALL <i>{rows().length}</i></button>
          <For each={STATUS_ORDER.filter((s) => counts()[s])}>{(s) => (
            <button class={`chip hs-f ${filter() === s ? "on" : ""}`} style={{ "--c": STATUS[s].color }} onClick={() => setFilter(filter() === s ? null : s)}>{STATUS[s].label} <i>{counts()[s]}</i></button>
          )}</For>
        </div>
      </Show>

      <div class="hsplit hs-split">
        <div class="hlist">
          <Show when={pair()} fallback={<div class="arc-empty">▞ NEEDS TWO MACHINES</div>}>
            <Show when={!data.error} fallback={<div class="arc-empty src-err">✕ {errorText()}</div>}>
              <Show when={data()} fallback={<div class="arc-empty">▞ COMPARING…</div>}>
                <div class="hs-cols"><span>STATUS</span><span>OBJECT</span><span title="Claude · Codex · Copilot · Gemini">C X P G</span><span title={leftName()}>{leftName()}</span><span title={rightName()}>{rightName()}</span><span>ACTION</span></div>
                <For each={scopes()}>{(sc) => (
                  <div class="rp hrp-grp">
                    <div class={`rp-hd hrp ${sc.scope ? "" : "personal"}`} onClick={() => setShut((s) => ({ ...s, [`@${sc.scope}`]: !s[`@${sc.scope}`] }))}>
                      <i class="rp-ac tl" /><i class="rp-ac br" /><i class="rp-dash t" /><i class="rp-dash b" />
                      <span class="hrp-tx">
                        <span class="nm">{sc.title}</span>
                        <span class="hrp-path">{sc.repo ? `${sc.repo.left}  ⇄  ${sc.repo.right}` : "~/.claude · applies everywhere on that machine"}</span>
                      </span>
                      <Show when={sc.differ} fallback={<span class="hs-pill" style={{ "--c": "var(--grn)" }}>IN SYNC</span>}>
                        {(n) => <span class="hs-pill" style={{ "--c": "var(--yel)" }}>{n()} DIFFER</span>}
                      </Show>
                      <span class="cnt">{sc.total}</span>
                    </div>
                    <Reveal when={!shut()[`@${sc.scope}`]}>
                      <div class="rp-body">
                        <For each={sc.groups}>{(g) => (
                          <div class="wt-grp hcat">
                            <div class="wt-hd" onClick={() => setShut((s) => ({ ...s, [`${sc.scope}/${g.kind}`]: !s[`${sc.scope}/${g.kind}`] }))}>
                              <span class="wt-tab"><span class="wt-dia" /><span class="nm">{g.title}</span></span>
                              <span class="wt-line" />
                              <Show when={g.rows.some((r) => r.status !== "same")}>
                                <button class="abtn hs-bulk" title={`every ${g.title} row here: sync`} onClick={(e) => { e.stopPropagation(); choose(bulkPick(g.rows, true)); }}>SYNC ALL</button>
                                <button class="abtn hs-bulk" title={`every ${g.title} row here: skip`} onClick={(e) => { e.stopPropagation(); choose(bulkPick(g.rows, false)); }}>SKIP ALL</button>
                              </Show>
                              <span class="wt-cnt">{String(g.rows.length).padStart(2, "0")}</span>
                              <button class="tg"><i class={shut()[`${sc.scope}/${g.kind}`] ? "arr" : "arr on"} /></button>
                            </div>
                            <Reveal when={!shut()[`${sc.scope}/${g.kind}`]}>
                              <div class="wt-body"><For each={g.rows}>{(r) => <Row r={r} />}</For></div>
                            </Reveal>
                          </div>
                        )}</For>
                        <Show when={!sc.total}><div class="hs-same">no harness in this repository on either machine</div></Show>
                      </div>
                    </Reveal>
                  </div>
                )}</For>
                <Show when={!filter() && !query() && counts().same}>
                  <div class="hs-same" onClick={() => setShowSame(!showSame())}>{showSame() ? "▾ hide" : "▸ show"} {counts().same} that match on both machines</div>
                </Show>
                <Show when={(data()?.onlyLeft.length ?? 0) + (data()?.onlyRight.length ?? 0)}>
                  <div class="hs-never">
                    <div class="hd">▞ REPOSITORIES ON ONE MACHINE ONLY · NOT COMPARED</div>
                    <For each={data()?.onlyLeft ?? []}>{(r) => <span class="k" title={r.root}>{r.name} · {leftName()}</span>}</For>
                    <For each={data()?.onlyRight ?? []}>{(r) => <span class="k" title={r.root}>{r.name} · {rightName()}</span>}</For>
                    <div class="m">Clone a repository to the other machine (same name) and its harness shows up here.</div>
                  </div>
                </Show>
                <div class="hs-never">
                  <div class="hd">▞ NEVER SYNCED · STAYS ON EACH MACHINE</div>
                  <span class="k">settings.local.json</span><span class="k">env &amp; API key helpers</span><span class="k">MCP env &amp; headers</span><span class="k">accounts &amp; credentials</span><span class="k">transcripts &amp; history</span><span class="k">CLAUDE.local.md</span>
                  <div class="m">The home and repository folders inside settings, hooks and MCP servers are kept as {"{{HOME}}"} and {"{{REPO}}"} and filled in by each machine. Codex, Copilot and Gemini files that Deck makes from the Claude ones are never compared; files you made in those clients yourself are.</div>
                </div>
              </Show>
            </Show>
          </Show>
        </div>
        <div class="hgrip" />
        <div class="hview">
          <Show when={row()} fallback={<div class="arc-empty">▞ PICK AN OBJECT</div>}>
            {(r) => (
              <>
                <div class="hvh">
                  <div class="hvh-l">
                    <div class="hvh-t"><span class="nm">{r().name}</span><span class="hvh-k">{r().kind.toUpperCase()}</span><Pill s={r().status} /></div>
                    <div class="hvh-p">{r().scope ? `${data()?.repos.find((x) => x.key === r().scope)?.name ?? r().scope} · ` : ""}{r().description ?? r().id}</div>
                  </div>
                </div>
                <div class="hs-tri" style={{ "--c": STATUS[r().status].color }}>
                  <div class={`m ${["here", "conflict", "newhere", "delthere"].includes(r().status) ? "ch" : ""}`}><div class="l">HERE</div><div class="n">{leftName()}</div><div class="h">{short(r().here)}</div><div class="w">{r().here ? when(r().here_mtime_ms) : "none"}</div></div>
                  <div class="ar">{r().status === "same" ? "=" : "≠"}</div>
                  <div class="m base"><div class="l">BASE</div><div class="n">LAST SYNC</div><div class="h">{short(r().base)}</div><div class="w">{r().base ? when(data()?.lastSync ?? 0) : "never synced"}</div></div>
                  <div class="ar">{r().status === "same" ? "=" : "≠"}</div>
                  <div class={`m ${["there", "conflict", "newthere", "delhere"].includes(r().status) ? "ch" : ""}`}><div class="l">THERE</div><div class="n">{rightName()}</div><div class="h">{short(r().there)}</div><div class="w">{r().there ? when(r().there_mtime_ms) : "none"}</div></div>
                </div>
                <Show when={r().status === "conflict"}>
                  <div class="hs-sub" style="color:var(--red)">RESOLVE</div>
                  <div class="hs-resolve">
                    <button class="abtn" onClick={() => choose({ [r().id]: "push" })}>TAKE {leftName()} →</button>
                    <button class="abtn" onClick={() => choose({ [r().id]: "pull" })}>← TAKE {rightName()}</button>
                    <span class="micro">{r().base ? "changed on both machines since the last sync" : "differs and was never synced: pick the one to keep"}</span>
                  </div>
                </Show>
                <div class="hs-sub">CLIENTS</div>
                <div class="hs-clients">
                  <For each={CLIENTS}>{(c) => { const u = () => clientUse(r().scope ?? "", r().kind, r().name)[c.id]; return (
                    <div classList={{ off: !u() }}><b>{c.letter}</b><span class="n">{c.name}</span>
                      <span class="w">{!u() ? "cannot use this" : u() === "source" ? "the source" : u()}</span>
                      <span class="micro">{c.id === "claude" || !u() ? "" : where(c.id) || "not installed"}</span>
                    </div>
                  ); }}</For>
                </div>
                <div class="hs-sub">DIFF · {["there", "newthere", "delhere"].includes(r().status) ? `${leftName()} → ${rightName()}` : `${rightName()} → ${leftName()}`}</div>
                <Show when={!both.loading} fallback={<div class="chat-note">loading…</div>}>
                  <Show when={!both.error} fallback={<div class="chat-note err">{String(both.error)}</div>}>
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

      <Reveal as="window" when={confirm()}>
        <div class="veil" onClick={() => !applying() && setConfirm(false)}>
          <div class="dlgbox wiz xfer" onClick={(e) => e.stopPropagation()}>
            <div class="dlgt">▞ APPLY {planSize(plan())} <span class="crumb"><span>› {leftName()} ⇄ {rightName()} · harness</span></span></div>
            <div class="xfer-list hs-plan">
              <For each={[
                { title: `→ TO ${rightName()}`, c: "var(--cy)", ids: plan().push },
                { title: `← TO ${leftName()}`, c: "var(--yel)", ids: plan().pull },
                { title: `✕ DELETE ON ${rightName()}`, c: "var(--org)", ids: plan().deleteThere },
                { title: `✕ DELETE ON ${leftName()}`, c: "var(--org)", ids: plan().deleteHere },
              ].filter((g) => g.ids.length)}>{(g) => (
                <div class="hs-pg" style={{ "--c": g.c }}>
                  <div class="hd">{g.title} <span class="micro">{g.ids.length}</span></div>
                  <For each={g.ids}>{(id) => { const r = rows().find((x) => x.id === id)!; return (
                    <div class="xfer-row"><Pill s={r.status} /><span class="nm">{r.name}</span><span class="micro path">{r.scope ? `${data()?.repos.find((x) => x.key === r.scope)?.name ?? r.scope} · ` : ""}{r.kind}</span></div>
                  ); }}</For>
                </div>
              )}</For>
            </div>
            <div class="micro xfer-sum">settings.local.json, CLAUDE.local.md, env, credentials, accounts and transcripts never travel · Codex, Copilot and Gemini files are made again afterwards</div>
            <Show when={unresolved()}><div class="xfer-warn">{unresolved()} conflict{unresolved() === 1 ? "" : "s"} not resolved: skipped, stays CONFLICT.</div></Show>
            <Show when={notice()?.startsWith("✕")}><div class="repo-error"><span>{notice()}</span></div></Show>
            <div class="dlga">
              <span class="micro">{applying() ? "applying…" : "Esc"}</span><span class="sp" />
              <button class="abtn" disabled={applying()} onClick={() => setConfirm(false)}>CANCEL</button>
              <button class="abtn ok" disabled={applying()} onClick={apply}>{applying() ? "APPLYING…" : "APPLY"}</button>
            </div>
          </div>
        </div>
      </Reveal>
    </section>
  );
}
