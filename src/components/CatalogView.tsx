import { For, Match, Show, Switch as Pick, createEffect, createMemo, createSignal, on, onCleanup, type JSX } from "solid-js";
import type { HarnessFound, HarnessWhole, Learnt } from "../catalog";
import { FOUND_MAX, isAway, isCut, matchLearned, matchRoles, worksText, type OriginKind } from "../catalogRules";
import type { Catalog } from "../catalogStore";
import { plain } from "../constructs";
import { kept } from "../kept";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { dataOf } from "../orch";
import { createPart, orch } from "../orchPart";
import { Badge, Button, Icon, Notice, RegionTitle, Switch } from "../ui";
import LearnedDetail from "./LearnedDetail";
import { Lost } from "./OrchParts";
import RoleDetail from "./RoleDetail";
import { NodePick, RoleForm, RoleImport } from "./RoleForm";
import "../orch.css";

export type CatalogMode = "roles" | "learned" | "index";
/** What is opened in it, also by a link from a task. `id` "": only the mode. */
export interface CatalogPick { mode: CatalogMode; node: string; id: string; version?: number }
const ORIGINS: readonly OriginKind[] = ["user", "builtin", "agent", "import", "curator"];
interface Row { key: string; id: string; node: string; nodeName: string; title: string; about: string; more: string; away: boolean; badges: string[] }

/** The catalogue of roles, of what was learned, and the index of the harness (#142), of every shown node that has it. */
export default function CatalogView(p: { mode: CatalogMode; cat: Catalog; modeToggle: JSX.Element; picked: CatalogPick | null; onPick: (x: CatalogPick | null) => void; onTask: (node: string, id: string) => void }) {
  const w = () => wording.catalog;
  const nodes = createMemo(() => p.cat.having(p.mode));
  const refs = () => nodes().map((n) => ({ id: n.id, name: n.name }));
  const [words, setWords] = createSignal(""), [origin, setOrigin] = createSignal<OriginKind | "">(""), [away, setAway] = createSignal(false);
  // The index is searched on the node: a moment after the last key.
  const [asked, setAsked] = createSignal("");
  createEffect(on([words, () => p.mode], ([text, mode]) => { if (mode !== "index") return; const t = setTimeout(() => setAsked(text.trim()), 250); onCleanup(() => clearTimeout(t)); }));
  const found = createPart(() => (p.mode === "index" && asked() ? JSON.stringify([asked(), refs()]) : null), async () => {
    const all = await Promise.allSettled(refs().map(async (n) => ({ ...n, items: (await orch<HarnessFound>(n.id, "harness.find", { words: asked(), limit: FOUND_MAX })).items })));
    const good = all.flatMap((r) => (r.status === "fulfilled" ? [r.value] : [])), bad = all.flatMap((r, i) => (r.status === "rejected" ? [{ name: refs()[i]?.name ?? "", why: plain(r.reason) }] : []));
    return { good, bad };
  });
  const rows = kept<Row>(() => {
    const f = { words: words(), origin: origin(), away: away() };
    const row = (n: { id: string; name: string }, id: string, r: Omit<Row, "id" | "node" | "nodeName" | "key">): Row => ({ key: `${n.id}|${id}`, id, node: n.id, nodeName: n.name, ...r });
    if (p.mode === "roles") return nodes().flatMap((n) => matchRoles(dataOf(n.roles)!.roles, f).map((r) => row(n, r.id, { title: r.title, about: r.purpose, away: isAway(r), more: [r.active ? w().version(r.active) : w().noneCounts, w().origins[r.origin.by], r.parent && w().fromParent(r.parent)].filter(Boolean).join(" · "), badges: [...(r.pinned ? [w().pinned] : []), ...(r.state !== "active" ? [w().states[r.state]] : [])] })));
    if (p.mode === "learned") return nodes().flatMap((n) => matchLearned(dataOf(n.learned)!.items, f).map((x) => row(n, x.item.id, { title: x.item.title, about: x.signs.join(" · "), away: isAway(x.item), more: x.scope ?? w().everywhere, badges: [w().states[x.item.state], ...(x.unseen_script ? [w().unseenScript] : [])] })));
    return (found.data()?.good ?? []).flatMap((n) => n.items.map((x) => row(n, x.id, { title: x.name, about: x.about, away: x.works.is === "no", more: [x.kind, x.scope, worksText(x.works)].join(" · "), badges: [] })));
  }, "key");
  const total = () => nodes().reduce((n, x) => n + (p.mode === "roles" ? dataOf(x.roles)!.roles.length : p.mode === "learned" ? dataOf(x.learned)!.items.length : 0), 0);
  /** Nodes that did not answer, with or without something from before. */
  const lost = () => [...p.cat.nodes().flatMap((n) => { const x = n[p.mode]; return x.is === "lost" ? [{ name: n.name, why: x.why }] : []; }), ...(p.mode === "index" ? found.data()?.bad ?? [] : [])];
  const empty = () => { if (!nodes().length) return lost().length ? "" : wording.common.scanning; if (p.mode !== "index") return total() ? wording.common.nothingMatches : w().none[p.mode]; if (!asked()) return w().typeWords; return found.part().is === "here" ? wording.common.nothingMatches : wording.common.scanning; };
  const [making, setMaking] = createSignal<"new" | "import" | null>(null);
  const picked = createMemo(() => (p.picked?.mode === p.mode && p.picked.id ? p.picked : null));
  const isPicked = (r: Row) => picked()?.node === r.node && picked()?.id === r.id;
  const open = (node: string, id: string, version?: number) => p.onPick({ mode: p.mode, node, id, version });
  const made = (node: string, id: string) => { setMaking(null); void p.cat.again(node, ["roles"]); open(node, id); };
  const nameOf = (id: string) => p.cat.nodes().find((n) => n.id === id)?.name ?? id;

  const [learnNode, setLearnNode] = createSignal(""), [path, setPath] = createSignal(""), [learning, setLearning] = createSignal(false), [learnt, setLearnt] = createSignal<string | null>(null);
  const learnAt = () => (nodes().some((n) => n.id === learnNode()) ? learnNode() : nodes()[0]?.id ?? "");
  let alive = true;
  onCleanup(() => { alive = false; });
  const learnFrom = async () => {
    const node = learnAt();
    if (!node || learning() || !path().trim()) return;
    const began = picked();
    setLearning(true); setLearnt(null);
    try {
      const r = await orch<Learnt>(node, "learn.from", { path: path().trim() }); setLearnt(r.item ? w().learnt : w().learntNothing(r.why ?? "")); await p.cat.again(node, ["learned"]);
      // It took a while: what the user opened since, and may be writing in, stays.
      if (r.item && alive && !began && !picked() && p.mode === "learned") open(node, r.item);
    } catch (e) { setLearnt(plain(e)); void p.cat.again(node, ["learned"]); } finally { setLearning(false); }
  };

  return (
    <section class="archive harness cv">
      <div class="arc-head">
        <RegionTitle>{lexicon.sections.loadout}</RegionTitle>
        {p.modeToggle}
        <input class="ui-field arc-q" aria-label={w().search[p.mode]} placeholder={w().search[p.mode]} value={words()} onInput={(e) => setWords(e.currentTarget.value)} />
        <Show when={p.mode === "roles"}><select class="ui-field asel" aria-label={w().origin} onChange={(e) => setOrigin(e.currentTarget.value as OriginKind | "")}><option value="">{w().anyOrigin}</option><For each={ORIGINS}>{(o) => <option value={o} selected={o === origin()}>{w().origins[o]}</option>}</For></select></Show>
        <Show when={p.mode !== "index"}><span class="cv-sw"><Switch checked={away()} label={w().showAway} onChange={setAway} /><span class="micro">{w().showAway}</span></span></Show>
        <span class="sp" />
        <Show when={p.mode === "roles" && nodes().length > 0}><Button icon={<Icon name="action.add" />} onClick={() => setMaking("new")}>{w().newRole}</Button><Button onClick={() => setMaking("import")}>{w().import}</Button></Show>
      </div>
      <For each={lost()}>{(l) => <Notice tone="warning"><span role="alert">{l.name}: {wording.work.noAnswer(l.why)}</span></Notice>}</For>
      <div class="hsplit">
        <div class="hlist cv-list" data-mode={p.mode}>
          <Show when={p.mode === "learned" && nodes().length > 0}>
            <form class="ct-row tk-do" onSubmit={(e) => { e.preventDefault(); void learnFrom(); }}>
              <NodePick nodes={refs()} value={learnAt()} onPick={setLearnNode} />
              <input class="ui-field arc-q" aria-label={w().learnPath} placeholder={w().learnPath} title={w().learnHint} value={path()} disabled={learning()} onInput={(e) => setPath(e.currentTarget.value)} />
              <Button type="submit" size="compact" disabled={learning() || !path().trim()}>{learning() ? w().learning : w().learn}</Button>
            </form>
            <Show when={learnt()}>{(t) => <p class="micro" role="status">{t()}</p>}</Show>
          </Show>
          <For each={rows()}>{(r) => (
            <button type="button" class="dc cv-row ui-row" classList={{ sel: isPicked(r), away: r.away }} aria-pressed={isPicked(r)} data-item={r.key} title={r.title} onClick={() => open(r.node, r.id)}>
              <span class="dc-h"><b>{r.title}</b><span class="cv-b"><For each={r.badges}>{(b) => <Badge size="compact">{b}</Badge>}</For></span></span>
              <span class="dc-a">{r.about}</span>
              <span class="dc-w">{[r.more, nodes().length > 1 && r.nodeName].filter(Boolean).join(" · ")}</span>
            </button>
          )}</For>
          <Show when={p.mode === "index" && rows().length > 0 && isCut(found.data()?.good ?? [])}><p class="micro" role="status">{w().firstOnes(FOUND_MAX)}</p></Show>
          <Show when={!rows().length}><div class="arc-empty">{empty()}</div></Show>
        </div>
        <div />
        <div class="hview">
          <Show when={picked()} keyed fallback={<div class="arc-empty">{w().pick}</div>}>{(x) => (
            <Pick>
              <Match when={x.mode === "roles"}><RoleDetail node={x.node} nodeName={nameOf(x.node)} id={x.id} version={x.version} cat={p.cat} onRole={(id, v) => open(x.node, id, v)} onNeed={(n) => { setWords(n.replace(/[/_-]+/g, " ")); p.onPick({ mode: "index", node: x.node, id: "" }); }} onTask={(t) => p.onTask(x.node, t)} onGone={() => p.onPick(null)} /></Match>
              <Match when={x.mode === "learned"}><LearnedDetail node={x.node} nodeName={nameOf(x.node)} id={x.id} cat={p.cat} onTask={(t) => p.onTask(x.node, t)} onGone={() => p.onPick(null)} /></Match>
              <Match when={x.mode === "index"}><IndexDetail node={x.node} nodeName={nameOf(x.node)} id={x.id} /></Match>
            </Pick>
          )}</Show>
        </div>
      </div>
      <Show when={making() === "new"}><RoleForm nodes={refs()} roles={(n) => { const x = p.cat.nodes().find((y) => y.id === n); return (x && dataOf(x.roles)?.roles) ?? []; }} onDone={made} onClose={() => setMaking(null)} /></Show>
      <Show when={making() === "import"}><RoleImport nodes={refs()} onDone={made} onClose={() => setMaking(null)} /></Show>
    </section>
  );
}

/** One piece of the harness as a task gets it: text only, whoever wrote it. */
function IndexDetail(p: { node: string; nodeName: string; id: string }) {
  const w = () => wording.catalog;
  const whole = createPart(() => `${p.node}|${p.id}`, () => orch<HarnessWhole>(p.node, "harness.get", { id: p.id }));
  return (
    <>
      <Lost part={whole.part()} />
      <Show when={whole.data()}>{(x) => (
        <div class="cv-d" data-index={x().item.id}>
          <div class="hvh"><div class="hvh-l"><div class="hvh-t"><span class="nm">{x().item.name}</span><span class="hvh-k">{x().item.kind}</span></div><div class="hvh-p">{x().item.id} · {p.nodeName}</div></div></div>
          <p class="ct-text">{x().item.about}</p>
          <dl class="ct-facts"><dt>{w().worksHere}</dt><dd>{worksText(x().works)}</dd><dt>{w().scope}</dt><dd>{x().item.scope}</dd><Show when={x().files.length}><dt>{w().files}</dt><dd>{x().files.join(", ")}</dd></Show></dl>
          <pre class="hraw">{x().text}</pre>
        </div>
      )}</Show>
    </>
  );
}
