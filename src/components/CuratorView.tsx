import { For, Show, createMemo, createSignal, type JSX } from "solid-js";
import type { Curator, RoleDiff, RoleShow } from "../catalog";
import type { Catalog, CatalogNode } from "../catalogStore";
import { changedDay, dayLimit, seenText, trialsOf, useOf, type Trial } from "../curatorRules";
import { dateOf, plain } from "../constructs";
import { kept } from "../kept";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { dataOf } from "../orch";
import { createPart, orch } from "../orchPart";
import { Badge, Button, Notice, Switch, createArmed, type BadgeTone, RegionTitle } from "../ui";
import { DiffFields, Fact, Lost, Sect } from "./OrchParts";
import "../orch.css";

const TONE: Record<Trial["outcome"], BadgeTone> = { running: "info", taken: "success", rejected: "warning", too_few: "neutral" };
const failed = (e: unknown) => (/\b(conflict|stale)\b/.test(String(e)) ? wording.catalog.conflict : plain(e));

/** What the curator may spend, and what it changed: why, with what effect, and the way back (#142). */
export default function CuratorView(p: { cat: Catalog; modeToggle: JSX.Element; onRole: (node: string, id: string, version?: number) => void }) {
  const w = () => wording.curator;
  // By id: a new answer keeps what is typed.
  const ids = createMemo(() => p.cat.nodes().filter((n) => n.curator.is === "here" || n.curator.is === "lost").map((n) => n.id), undefined, { equals: (a, b) => a.join("\n") === b.join("\n") });
  return (
    <section class="archive harness cv">
      <div class="arc-head"><RegionTitle>{lexicon.sections.loadout}</RegionTitle>{p.modeToggle}<span class="micro">{w().about}</span></div>
      <div class="hview cu"><For each={ids()}>{(id) => <Show when={p.cat.nodes().find((n) => n.id === id)}>{(n) => <NodeCurator n={n()} cat={p.cat} onRole={(r, v) => p.onRole(id, r, v)} />}</Show>}</For></div>
    </section>
  );
}

function NodeCurator(p: { n: CatalogNode; cat: Catalog; onRole: (id: string, version?: number) => void }) {
  const w = () => wording.curator;
  const c = () => dataOf<Curator>(p.n.curator);
  const trials = kept<Trial & { key: string }>(() => (c() ? trialsOf(c()!) : []).map((t) => ({ ...t, key: `${t.role}|${t.new}|${t.since_ms}` })), "key");
  const [busy, setBusy] = createSignal(false), [error, setError] = createSignal<string | null>(null);
  /** What is typed and not saved; `null`: nothing. */
  const [questions, setQuestions] = createSignal<string | null>(null), [tokens, setTokens] = createSignal<string | null>(null);
  const set = async (x: Partial<Curator["settings"]>) => {
    if (busy()) return;
    setBusy(true); setError(null);
    try { await orch<Curator>(p.n.id, "learn.curator.set", x); await p.cat.again(p.n.id, ["curator"]); if (!("on" in x)) { setQuestions(null); setTokens(null); } } catch (e) { setError(plain(e)); } finally { setBusy(false); }
  };
  const typed = () => { const s = c()!.settings, q = questions() === null ? s.questions_a_day : dayLimit(questions()!), t = tokens() === null ? s.tokens_a_day : dayLimit(tokens()!); return { q, t, bad: q === null || t === null, same: q === s.questions_a_day && t === s.tokens_a_day }; };
  return (
    <section class="cv-d" aria-label={p.n.name} data-curator={p.n.id}>
      <div class="hvh"><div class="hvh-l"><div class="hvh-t"><span class="nm">{p.n.name}</span></div></div></div>
      <Lost part={p.n.curator} />
      <Show when={c()}>{(x) => <>
        <div class="ct-row"><Switch checked={x().settings.on} disabled={busy()} label={w().on} onChange={(on) => void set({ on })} /><span>{w().on}</span></div>
        <p class="micro">{w().onHint}</p>
        <Show when={error()}>{(e) => <Notice tone="danger"><span role="alert">{e()}</span></Notice>}</Show>
        <form class="ct-row cu-day" onSubmit={(e) => { e.preventDefault(); const v = typed(); if (!v.bad && !v.same) void set(changedDay(x().settings, v.q!, v.t!)); }}>
          <label class="cv-f"><span class="ct-k">{w().questionsDay}</span><input class="ui-field arc-q" inputmode="numeric" value={questions() ?? x().settings.questions_a_day} disabled={busy()} onInput={(e) => setQuestions(e.currentTarget.value)} /></label>
          <label class="cv-f"><span class="ct-k">{w().tokensDay}</span><input class="ui-field arc-q" inputmode="numeric" value={tokens() ?? x().settings.tokens_a_day} disabled={busy()} onInput={(e) => setTokens(e.currentTarget.value)} /></label>
          <Button type="submit" size="compact" disabled={busy() || typed().bad || typed().same}>{w().save}</Button>
          <Show when={typed().bad}><span class="micro">{w().badNumber}</span></Show>
        </form>
        <p class="ct-text">{w().today(x().questions)} · {x().tokens === null ? w().tokensUnknown : w().tokensToday(x().tokens!)}</p>
        <Sect title={w().changes}><Show when={trials().length} fallback={<p class="ct-text">{w().none}</p>}><For each={trials()}>{(t) => <TrialCard node={p.n.id} t={t} cat={p.cat} onRole={p.onRole} />}</For></Show></Sect>
      </>}</Show>
    </section>
  );
}

/** One change: what, why, what was seen before and after, and the way back while its version is the one in use. */
export function TrialCard(p: { node: string; t: Trial; cat: Catalog; onRole?: (id: string, version?: number) => void }) {
  const w = () => wording.curator;
  const roles = () => p.cat.nodes().find((n) => n.id === p.node)?.roles ?? { is: "absent" as const };
  const role = () => dataOf(roles())?.roles.find((r) => r.id === p.t.role);
  const inUse = () => role()?.active === p.t.new;
  const diff = createPart(() => `${p.node}|${p.t.role}|${p.t.old}|${p.t.new}`, () => orch<RoleDiff>(p.node, "role.diff", { id: p.t.role, from: p.t.old, to: p.t.new }));
  const made = createPart(() => `${p.node}|${p.t.role}|${p.t.new}`, () => orch<RoleShow>(p.node, "role.show", { id: p.t.role, version: p.t.new }));
  const [busy, setBusy] = createSignal(false), [error, setError] = createSignal<string | null>(null);
  const arming = createArmed<string>();
  // The revision is that of the list the button was drawn from: a change since then is refused, not run over.
  const back = async () => {
    const r = role();
    if (busy() || !r) return;
    setBusy(true); setError(null);
    try { await orch<RoleShow>(p.node, "role.rollback", { id: r.id, revision: r.revision, version: p.t.old }); } catch (e) { setError(failed(e)); } finally { await p.cat.again(p.node, ["roles", "curator"]); setBusy(false); }
  };
  return (
    <article class="cu-t" data-trial={`${p.t.role}|${p.t.new}`}>
      <div class="ct-row"><Show when={p.onRole} fallback={<b>{w().versions(p.t.old, p.t.new)}</b>}>{(go) => <button type="button" class="tk-link" onClick={() => go()(p.t.role, p.t.new)}>{role()?.title ?? p.t.role} · {w().versions(p.t.old, p.t.new)}</button>}</Show>
        <Badge size="compact" tone={TONE[p.t.outcome]}>{w().outcomes[p.t.outcome]}</Badge><span class="micro">{dateOf(p.t.since_ms)}</span><span class="sp" />
        <Show when={inUse()} fallback={<Show when={role()}><span class="micro">{useOf(p.t.new, role()!.active, p.t) === "part" ? w().inPart : w().notInUse}</span></Show>}><Button size="compact" variant="caution" disabled={busy()} confirm={wording.catalog.sure} armed={arming.is("back")} {...arming.confirm()} onClick={() => arming.press("back", () => void back())}>{w().back(p.t.old)}</Button></Show></div>
      <Show when={error()}>{(e) => <Notice tone="danger"><span role="alert">{e()}</span></Notice>}</Show>
      <dl class="ct-facts">
        <Fact k={w().why}>{made.data() ? made.data()!.version.note || w().noWhy : <Show when={made.part().is === "lost"} fallback={wording.common.scanning}><Lost part={made.part()} /></Show>}</Fact>
        <Fact k={w().withVersion(p.t.old)}>{seenText(p.t.seen_old)}</Fact>
        <Fact k={w().withVersion(p.t.new)}>{seenText(p.t.seen_new)}</Fact>
        <Show when={p.t.why}>{(t) => <Fact k={w().verdict}>{t()}</Fact>}</Show>
      </dl>
      <Lost part={diff.part()} />
      <Show when={diff.data()}>{(d) => <DiffFields d={d()} />}</Show>
    </article>
  );
}
