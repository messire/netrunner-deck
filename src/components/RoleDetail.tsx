import { For, Show, createEffect, createMemo, createSignal, onCleanup } from "solid-js";
import { api } from "../api";
import type { RoleDiff, RoleExport, RoleShow } from "../catalog";
import { childrenOf, goodId, isAway } from "../catalogRules";
import type { Catalog } from "../catalogStore";
import { dateOf, plain } from "../constructs";
import { kept } from "../kept";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { dataOf } from "../orch";
import { createPart, orch } from "../orchPart";
import { Badge, Button, createArmed, Icon, Notice, Tag } from "../ui";
import { trialOf, useOf } from "../curatorRules";
import { TrialCard } from "./CuratorView";
import { DiffFields, Fact, Lost, OriginText, Sect, Uses } from "./OrchParts";
import { RoleForm } from "./RoleForm";

/** One role, opened (#142): what it says, where it comes from, who uses it and how that went; its versions side by side, and every change the user may make. */
export default function RoleDetail(p: { node: string; nodeName: string; id: string; version?: number; cat: Catalog; onRole: (id: string, version?: number) => void; onNeed: (words: string) => void; onTask: (id: string) => void; onGone: () => void }) {
  const w = () => wording.catalog;
  const [seen, setSeen] = createSignal<number | null>(p.version ?? null);
  const show = createPart(() => `${p.node}|${p.id}|${seen()}`, () => orch<RoleShow>(p.node, "role.show", { id: p.id, ...(seen() ? { version: seen() } : {}) }), 15_000);
  // What was shown stays while another version is read.
  const [last, setLast] = createSignal<RoleShow | undefined>();
  createEffect(() => { const d = show.data(); if (d) setLast(d); });
  const r = () => show.data() ?? last();
  const old = createMemo(() => { const x = r(); return x && x.item.active > 0 && x.version.n !== x.item.active ? { from: x.version.n, to: x.item.active } : null; }, undefined, { equals: (a, b) => a?.from === b?.from && a?.to === b?.to });
  const diff = createPart(() => (old() ? `${p.node}|${p.id}|${old()!.from}|${old()!.to}` : null), () => orch<RoleDiff>(p.node, "role.diff", { id: p.id, ...old()! }));
  const roles = () => dataOf(p.cat.nodes().find((n) => n.id === p.node)?.roles ?? { is: "absent" as const })?.roles ?? [];
  /** The curator's change that brought the shown version. */
  const trial = createMemo(() => { const x = r(), n = p.cat.nodes().find((y) => y.id === p.node); return x && n ? trialOf(dataOf(n.curator), x.item.id, x.version.n) : undefined; }, undefined, { equals: (a, b) => JSON.stringify(a) === JSON.stringify(b) });
  const versions = kept(() => r()?.versions ?? [], "n");
  const [busy, setBusy] = createSignal(false), [error, setError] = createSignal<string | null>(null), [said, setSaid] = createSignal<string | null>(null);
  const [editing, setEditing] = createSignal<RoleShow | null>(null), [cloning, setCloning] = createSignal<string | null>(null);
  const arming = createArmed<string>();
  // The user may have gone to another one before the answer came: then it moves nothing.
  let alive = true;
  onCleanup(() => { alive = false; });
  const run = async (work: () => Promise<void>) => {
    if (busy()) return;
    setBusy(true); setError(null); setSaid(null);
    try { await work(); } catch (e) { setError(/\b(conflict|stale)\b/.test(String(e)) ? w().conflict : plain(e)); void show.again(); } finally { setBusy(false); void p.cat.again(p.node, ["roles", "curator"]); }
  };
  const change = (method: string, params: Record<string, unknown>) => void run(async () => { const at = seen(), x = await orch<RoleShow>(p.node, method, { id: p.id, revision: r()!.item.revision, ...params }); if (seen() === at) { setSeen(null); setLast(x); } await show.again(); });
  const copy = () => void run(async () => { await api.clipboardWriteText(JSON.stringify(await orch<RoleExport>(p.node, "role.export", { id: p.id }), null, 2)); setSaid(w().copied); });
  const titleOf = (id: string) => roles().find((x) => x.id === id)?.title ?? id;

  return (
    <Show when={r()} fallback={<Lost part={show.part()} />}>{(x) => {
      const role = () => x().resolved.role, item = () => x().item;
      return (
        <div class="cv-d" data-role={item().id}>
          <div class="hvh"><div class="hvh-l">
            <div class="hvh-t"><span class="nm">{item().title}</span><Show when={item().state !== "active"}><Badge>{w().states[item().state]}</Badge></Show><Show when={item().pinned}><Badge tone="info" title={w().pinHint}>{w().pinned}</Badge></Show><Show when={!item().active}><Badge tone="warning">{w().noneCounts}</Badge></Show></div>
            <div class="hvh-p">{item().id} · {p.nodeName}</div>
          </div></div>
          <div class="cv-acts">
            <Button size="compact" disabled={busy() || isAway(item()) || old() !== null} title={old() ? w().editOld : undefined} onClick={() => setEditing(structuredClone(x()))}>{w().edit}</Button>
            <Button size="compact" disabled={busy() || old() !== null} title={old() ? w().copyOld : undefined} onClick={() => setCloning(cloning() === null ? `${item().id}-2` : null)}>{w().clone}</Button>
            <Button size="compact" disabled={busy() || old() !== null} title={old() ? w().copyOld : w().exportHint} onClick={copy}>{w().export}</Button>
            <Button size="compact" disabled={busy()} title={w().pinHint} aria-pressed={item().pinned} onClick={() => change("role.pin", { pinned: !item().pinned })}>{item().pinned ? w().unpin : w().pin}</Button>
            <Button size="compact" disabled={busy()} onClick={() => change("role.archive", { archived: item().state !== "archived" })}>{item().state === "archived" ? w().takeBack : w().putAway}</Button>
            <Button size="compact" variant="danger" disabled={busy()} confirm={w().sure} armed={arming.is("delete")} {...arming.confirm()} onClick={() => arming.press("delete", () => void run(async () => { await orch(p.node, "role.delete", { id: p.id, revision: item().revision }); if (alive) p.onGone(); }))}>{lexicon.verbs.delete}</Button>
          </div>
          <Show when={cloning() !== null}><div class="ct-row tk-do">
            <input class="ui-field arc-q" aria-label={w().asId} value={cloning()!} disabled={busy()} onInput={(e) => setCloning(e.currentTarget.value)} />
            <Button size="compact" disabled={busy() || old() !== null || !goodId(cloning()!)} onClick={() => void run(async () => { const c = await orch<RoleShow>(p.node, "role.clone", { id: p.id, as: cloning() }); if (alive) p.onRole(c.item.id); })}>{w().clone}</Button>
            <Show when={!goodId(cloning()!)}><span class="micro">{w().badId}</span></Show>
          </div></Show>
          <Show when={error()}>{(e) => <Notice tone="danger"><span role="alert">{e()}</span></Notice>}</Show>
          <Show when={said()}>{(t) => <p class="micro" role="status">{t()}</p>}</Show>
          <Lost part={show.part()} />

          <Sect title={w().versions}>
            <div class="ct-tags"><For each={versions()}>{(v) => <Tag selected={v.n === x().version.n} onClick={() => setSeen(v.n)}>{v.n}{v.n === item().active ? <> <Icon name="action.check" /></> : ""}</Tag>}</For></div>
            <p class="ct-text">{w().version(x().version.n)} · {{ all: w().counts, part: wording.curator.inPart, not: w().countsNot }[useOf(x().version.n, item().active, trial())]} · <OriginText o={x().version.origin} onTask={p.onTask} /> · {dateOf(x().version.at_ms)}</p>
            <Show when={x().version.note}>{(t) => <p class="ct-text">{w().because(t())}</p>}</Show>
            <Show when={x().version.n !== item().active}><Button size="compact" variant="caution" disabled={busy() || isAway(item())} onClick={() => change("role.rollback", { version: x().version.n })}>{w().useVersion(x().version.n)}</Button></Show>
            <Lost part={diff.part()} />
            <Show when={old() && diff.data()}>{(d) => <><p class="micro">{w().diffOf(d().from, d().to)}</p><DiffFields d={d()} /></>}</Show>
          </Sect>
          <Show when={trial()}>{(t) => <Sect title={wording.curator.mode}><TrialCard node={p.node} t={t()} cat={p.cat} /></Sect>}</Show>
          <Sect title={w().purpose}><p class="ct-text">{role().purpose}</p></Sect>
          <Sect title={w().instructions}><pre class="hraw">{role().instructions}</pre></Sect>
          <Sect title={w().result}><p class="ct-text">{role().result}</p></Sect>
          <Show when={role().accept.length}><Sect title={w().accept}><ul class="ct-lines"><For each={role().accept}>{(t) => <li>{t}</li>}</For></ul></Sect></Show>
          <Sect title={w().depends}><dl class="ct-facts">
            <Fact k={w().parent}><Show when={x().version.body.parent} fallback={w().noParent}>{(id) => <button type="button" class="tk-link" onClick={() => p.onRole(id())}>{titleOf(id())}</button>}</Show></Fact>
            <Show when={childrenOf(roles(), item().id).length}><Fact k={w().children}><For each={childrenOf(roles(), item().id)}>{(c, i) => <>{i() ? ", " : ""}<button type="button" class="tk-link" onClick={() => p.onRole(c.id)}>{c.title}</button></>}</For></Fact></Show>
            <Show when={role().needs.length}><Fact k={w().needs}><For each={role().needs}>{(n, i) => <>{i() ? ", " : ""}<button type="button" class="tk-link" onClick={() => p.onNeed(n)}>{n}</button></>}</For></Fact></Show>
            <Show when={role().prefer.length}><Fact k={w().prefers}>{role().prefer.join(", ")}</Fact></Show>
            <Show when={wording.work.limitsOf(role().limits.minutes, role().limits.attempts, role().limits.workers, role().limits.tokens)}>{(l) => <Fact k={w().mayTake}>{l()}</Fact>}</Show>
            <Fact k={w().scope}>{x().version.body.scope ?? w().everywhere}</Fact>
            <Fact k={w().delegate}>{role().may_delegate ? w().yes : w().no}</Fact>
          </dl></Sect>
          <Sect title={w().uses}><Uses uses={item().uses} onTask={p.onTask} /></Sect>
          <Show when={editing()} keyed>{(of) => <RoleForm nodes={[{ id: p.node, name: p.nodeName }]} of={of} roles={roles} onClose={() => setEditing(null)} onDone={() => { setEditing(null); setSeen(null); void show.again(); void p.cat.again(p.node, ["roles"]); }} />}</Show>
        </div>
      );
    }}</Show>
  );
}
