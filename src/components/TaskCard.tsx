import { For, Show, createMemo, createSignal, type JSX } from "solid-js";
import type { RoleShow } from "../catalog";
import { callText, dateOf, plain } from "../constructs";
import { kept, snapshot } from "../kept";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { createPart, orch } from "../orchPart";
import type { ProviderAccounts, ProviderList } from "../providers";
import { choiceText, holdsOf, isNarrowed, isOpenEffect, isOver, proofText, recoveryOf, ruleLines, rulesAt, standsText, stuckOn, targetText, type Names, type PlacedTask } from "../taskRules";
import type { Tasks } from "../taskStore";
import type { Choice, Handover, PolicyShown, Routed, Task, TaskHold, TaskKit, TaskShort, TaskShow } from "../tasks";
import { tagId } from "../servers";
import { Badge, type BadgeTone, Button, ChoiceGroup, createArmed, Dialog, Notice, StateIcon } from "../ui";
import type { CatalogPick } from "./CatalogView";
import { Lost } from "./OrchParts";

type Page = "now" | "work" | "means";
const PAGES: readonly Page[] = ["now", "work", "means"];
export const AT_TONE: Record<TaskShort["at"], BadgeTone> = { queued: "neutral", starting: "info", running: "success", held: "warning", waiting: "neutral", interrupted: "warning", done: "success", failed: "danger", cancelled: "neutral" };

/** One task, opened (#142): where it stands and what it needs, the work itself, and what it is done with. */
export default function TaskCard(p: { x: PlacedTask; store: Tasks; now: number; onHold: (h: TaskHold) => void; onItem: (x: CatalogPick) => void; onTask: (id: string) => void; onOpenPane: (pane: string) => void; hasPane: (pane: string) => boolean; onClose: () => void }) {
  const w = () => wording.work;
  const node = () => p.x.node, id = p.x.t.id;
  const [page, setPage] = createSignal<Page>("now");
  const on = (x: Page, more = "") => (page() === x ? `${node()}|${id}|${more}` : null);
  const show = createPart(() => `${node()}|${id}`, () => orch<TaskShow>(node(), "task.show", { id }), 4000);
  const providers = createPart(node, () => orch<ProviderList>(node(), "providers.list")), accounts = createPart(node, () => orch<ProviderAccounts>(node(), "providers.accounts"));
  const names = createMemo((): Names => ({ providers: Object.fromEntries((providers.data()?.providers ?? []).map((x) => [x.id, x.title])), accounts: Object.fromEntries((accounts.data()?.accounts ?? []).map((x) => [x.id, x.title])) }));
  const task = () => show.data()?.task;
  const role = () => p.x.t.attempt?.role;
  const roleShow = createPart(() => (role() ? `${node()}|${role()!.id}@${role()!.version}` : null), () => orch<RoleShow>(node(), "role.show", { id: role()!.id, version: role()!.version }));
  const route = createPart(() => (isOver(p.x.t) ? null : on("means", p.x.t.at)), () => orch<Routed>(node(), "task.route", { id }));
  const kit = createPart(() => on("means", String(p.x.t.attempt?.n)), () => orch<TaskKit>(node(), "task.kit", { id }));
  const policy = createPart(() => on("means"), () => orch<PolicyShown>(node(), "policy.get"));

  const [busy, setBusy] = createSignal(false), [error, setError] = createSignal<string | null>(null);
  const off = () => busy() || p.x.lost || !task();
  const arming = createArmed<string>();
  const change = async (method: string, params: Record<string, unknown>) => {
    if (off()) return false;
    setBusy(true); setError(null);
    try { show.put(await p.store.act<TaskShow>(node(), method, { id, ...params })); return true; } catch (e) { setError(plain(e)); void show.again(); return false; } finally { setBusy(false); }
  };
  const holds = kept(() => holdsOf(p.store.nodes().find((n) => n.id === node()) ?? { holds: [] }, id), "id");
  const effects = kept(() => task()?.effects ?? [], "id");
  const [proofs, setProofs] = createSignal<Record<string, string>>({});
  const settle = async (effect: string, done: boolean) => { if (await change("task.effect", { effect, done, proof: proofs()[effect].trim() })) setProofs({ ...proofs(), [effect]: "" }); };
  const [why, setWhy] = createSignal("");
  const hand = (to: Choice | null) => void change("task.handover", { rev: task()!.rev, to, why: why().trim() || w().whyDefault } satisfies Omit<Handover, "id">).then((ok) => { if (ok) setPage("now"); });
  const time = (ms: number) => dateOf(ms - p.x.skew);
  const pane = () => { const a = p.x.t.attempt; const x = a && tagId(node(), a.pane); return x && p.hasPane(x) ? x : null; };
  const who = (c: Parameters<typeof choiceText>[0]) => choiceText(c, names());
  const whyText = (x: string) => w().whys[x] ?? x;

  const Fact = (q: { k: string; children: JSX.Element }) => <><dt>{q.k}</dt><dd>{q.children}</dd></>;
  const Part = (q: { title: string; children: JSX.Element }) => <section aria-label={q.title}><h4>{q.title}</h4>{q.children}</section>;

  /** Its role at the version it works with; a way there where the node has a catalogue. */
  const RoleName = (q: { r: { id: string; version: number } }) => <Show when={roleShow.data()} fallback={w().roleVersion(q.r.id, q.r.version)}><button type="button" class="tk-link" onClick={() => p.onItem({ mode: "roles", node: node(), id: q.r.id, version: q.r.version })}>{w().roleVersion(q.r.id, q.r.version)}</button></Show>;

  const Now = (q: { t: Task }) => {
    const recovery = () => recoveryOf(q.t);
    const steps = () => { const r = recovery()!; const at = ["choosing", "starting", "going"].indexOf(r.step); return [
      { text: w().stopped(who(r.from), whyText(r.why)), is: "done" }, { text: r.to ? w().chosen(who(r.to)) : w().choosing, is: at > 0 ? "done" : "now" },
      { text: w().taking, is: at > 1 ? "done" : at === 1 ? "now" : "next" }, { text: w().going, is: at > 1 ? "done" : "next" }]; };
    const open = () => effects().filter((e) => isOpenEffect(e, q.t) && q.t.effects_open.includes(e.id));
    const stuck = () => stuckOn(p.x.t, holds()) && !open().length;
    return (
      <>
        <Show when={holds().length || open().length || stuck()}>
          <Part title={w().needed}>
            <For each={holds()}>{(h) => (
              <div class="ct-ev" data-hold={h.id}><b>{wording.decide.kinds[h.kind]}</b>
                <p class="micro">{callText({ tool: h.tool, call: typeof h.call.question === "string" ? { command: h.call.question } : h.call })}</p>
                <div class="ct-row"><Button size="compact" variant="caution" onClick={() => p.onHold(snapshot(h))}>{w().answer}</Button><Show when={h.state === "later"}><span class="micro">{w().putOff(h.until_ms ? time(h.until_ms) : null)}</span></Show></div>
              </div>
            )}</For>
            <For each={open()}>{(e) => (
              <div class="ct-ev" data-effect={e.id}><b>{w().effectKinds[e.kind] ?? e.kind} · {targetText(e.target) || e.tool}</b>
                <p class="micro">{w().settleHint}</p>
                <input class="ui-field arc-q wide" aria-label={w().settleProof} placeholder={w().settleProof} disabled={off()} value={proofs()[e.id] ?? ""} onInput={(x) => setProofs({ ...proofs(), [e.id]: x.currentTarget.value })} />
                <div class="ct-row tk-do"><Button size="compact" disabled={off() || !proofs()[e.id]?.trim()} onClick={() => void settle(e.id, true)}>{w().there}</Button><Button size="compact" variant="caution" disabled={off() || !proofs()[e.id]?.trim()} onClick={() => void settle(e.id, false)}>{w().notThere}</Button></div>
              </div>
            )}</For>
            <Show when={stuck()}><p class="ct-text">{w().stuck}</p></Show>
          </Part>
        </Show>
        <Show when={recovery()}><Part title={w().recovery}><ol class="tk-steps"><For each={steps()}>{(s) => <li class={`is-${s.is}`} aria-current={s.is === "now" ? "step" : undefined}><StateIcon state={s.is === "done" ? "done" : s.is === "now" ? "running" : "queued"} /> {s.text}</li>}</For></ol></Part></Show>
        <Show when={q.t.result}>{(r) => <Part title={w().result}><p class="ct-text">{r()}</p></Part>}</Show>
        <Show when={q.t.next && !isOver(q.t) && q.t.next}>{(r) => <Part title={w().next}><p class="ct-text">{r()}</p></Part>}</Show>
        <Part title={w().goal}><p class="ct-text">{q.t.goal}</p></Part>
        <Show when={q.t.accept.length}><Part title={w().accept}><ul class="ct-lines"><For each={q.t.accept}>{(a) => <li>{a}</li>}</For></ul></Part></Show>
        <dl class="ct-facts">
          <Show when={q.t.attempt}>{(a) => <>
            <Fact k={w().by}>{who(a())}</Fact>
            <Show when={a().role}>{(r) => <Fact k={w().role}><RoleName r={r()} /></Fact>}</Show>
            <Fact k={w().attempt}>{a().n} · {time(a().since_ms)}</Fact>
          </>}</Show>
          <Show when={!role() && q.t.role}>{(r) => <Fact k={w().role}>{r()}</Fact>}</Show>
          <Show when={w().limitsOf(q.t.limits.minutes, q.t.limits.attempts, q.t.limits.workers, q.t.limits.tokens)}>{(l) => <Fact k={w().limits}>{l()}</Fact>}</Show>
          <Show when={p.x.t.class}>{(c) => <Fact k={w().rules.data}>{c()}</Fact>}</Show>
          <Fact k={w().node}>{p.x.nodeName}</Fact>
          <Fact k={w().folder}>{q.t.cwd}</Fact>
          <Show when={q.t.worktree}>{(t) => <Fact k={w().files}>{t()}</Fact>}</Show>
        </dl>
        <Show when={show.data()!.children.length}>
          <Part title={w().inParts}><ul class="ct-lines tk-parts"><For each={show.data()!.children}>{(c) => (
            <li><button type="button" class="tk-link" onClick={() => p.onTask(c.id)}>{c.title}</button> <Badge size="compact" tone={AT_TONE[c.at]}>{wording.tasks.states[c.at]}</Badge> <span class="micro">{standsText(c, p.now, p.x.skew)}</span></li>
          )}</For></ul></Part>
        </Show>
      </>
    );
  };

  const Work = (q: { t: Task }) => (
    <>
      <Show when={!q.t.plan && !q.t.reviews.length && !q.t.effects.length && !q.t.switches.length}><p class="ct-text">{w().noWork}</p></Show>
      <Show when={q.t.plan}>{(l) => (
        <Part title={w().plan}><ol class="ct-tasks"><For each={l().steps}>{(s) => (
          <li class="ct-task"><div class="ct-task-h"><b>{s.title}</b></div><p>{s.task}</p>
            <span class="micro">{[s.role, s.after.length && w().after(s.after.join(", ")), s.review && w().reviews(s.review.of), s.writes && w().writes].filter(Boolean).join(" · ")}</span></li>
        )}</For></ol></Part>
      )}</Show>
      <Show when={q.t.reviews.length}>
        <Part title={w().review}><ul class="ct-tasks"><For each={[...q.t.reviews].reverse()}>{(r) => (
          <li class="ct-task"><div class="ct-task-h"><Badge size="compact" tone={r.verdict === "passed" ? "success" : r.verdict === "changes" ? "warning" : "neutral"}>{w().verdicts[r.verdict]}</Badge><span class="micro">{time(r.at_ms)}</span></div>
            <Show when={r.findings.length} fallback={<p class="micro">{w().clean}</p>}><ul class="ct-log"><For each={r.findings}>{(f) => (
              <li classList={{ "is-hold": f.blocks }}><span class="micro">{f.blocks ? w().blocks : w().aside}</span><p>{f.text}</p><pre class="tk-proof">{proofText(f.proof)}</pre></li>
            )}</For></ul></Show></li>
        )}</For></ul></Part>
      </Show>
      <Show when={q.t.effects.length}>
        <Part title={w().effects}><ul class="ct-log"><For each={q.t.effects}>{(e) => (
          <li classList={{ "is-hold": isOpenEffect(e, q.t) }}><b>{w().effectKinds[e.kind] ?? e.kind}</b> {targetText(e.target) || e.tool} <Badge size="compact" tone={e.state === "done" ? "success" : isOpenEffect(e, q.t) ? "warning" : "neutral"}>{w().effectStates[e.state]}</Badge> <span class="micro">{time(e.at_ms)}</span><Show when={e.proof}>{(t) => <p class="micro">{t()}</p>}</Show></li>
        )}</For></ul></Part>
      </Show>
      <Show when={q.t.switches.length}>
        <Part title={w().switches}><ul class="ct-log"><For each={[...q.t.switches].reverse()}>{(s) => <li>{w().switched(who(s.from), who(s.to))}<p class="micro">{whyText(s.why)} · {time(s.at_ms)}</p></li>}</For></ul></Part>
      </Show>
    </>
  );

  const Means = (q: { t: Task }) => {
    const levels = () => rulesAt(policy.data()!.file, q.t.cwd, q.t.rules);
    const offered = (r: Routed) => (r.way === "pick" ? [r.choice] : []);
    const needs = () => roleShow.data()?.resolved.role;
    return (
      <>
        <Show when={route.data() || route.part().is === "lost"}><Part title={w().route}>
          <Lost part={route.part()} />
          <Show when={route.data()}>{(r) => <>
            <p class="ct-text"><Badge size="compact" tone={r().way === "pick" ? "success" : "warning"}>{w().ways[r().way]}</Badge> {[r().way === "pick" && who((r() as Extract<Routed, { way: "pick" }>).choice), ...r().why].filter(Boolean).join(" · ")}</p>
            <Show when={r().rejected.length}><p class="micro">{w().notThem}</p><ul class="ct-log"><For each={r().rejected}>{(x) => <li>{who(x.choice)}<p class="micro">{x.why}</p></li>}</For></ul></Show>
          </>}</Show>
        </Part></Show>
        <Show when={!isOver(q.t)}>
          <Part title={w().hand}>
            <p class="micro">{w().handHint}</p>
            <div class="ct-row tk-do"><input class="ui-field arc-q" aria-label={w().why} placeholder={w().why} disabled={off()} value={why()} onInput={(e) => setWhy(e.currentTarget.value)} />
              <Button size="compact" disabled={off()} onClick={() => hand(null)}>{w().handAny}</Button>
              <For each={route.data() ? offered(route.data()!) : []}>{(c) => <Button size="compact" disabled={off()} onClick={() => hand(c)}>{w().handTo(who(c))}</Button>}</For></div>
          </Part>
        </Show>
        <Show when={policy.data() || policy.part().is === "lost" || isNarrowed(p.x.t)}><Part title={w().allowed}>
          <Show when={p.x.t.class}>{(c) => <dl class="ct-facts"><Fact k={w().rules.data}>{c()}</Fact></dl>}</Show>
          <Show when={p.x.t.parent}>{(id) => <p class="ct-text"><button type="button" class="tk-link" onClick={() => p.onTask(id())}>{w().parentRules}</button></p>}</Show>
          <Lost part={policy.part()} />
          <Show when={policy.data()}>{(s) => <>
            <Show when={s().state !== "broken"} fallback={<Notice tone="warning">{w().brokenRules(s().why ?? "")}</Notice>}>
              <Show when={levels().length} fallback={<Show when={s().state !== "none" || !isNarrowed(p.x.t)}><p class="ct-text">{s().state === "none" ? w().notLimited : w().notLimitedHere}</p></Show>}>
                <For each={levels()}>{(l) => <div class="tk-level"><span class="micro">{[w().levels[l.level], l.name].filter(Boolean).join(" · ")}</span><dl class="ct-facts"><For each={ruleLines(l.rules, names())}>{([k, v]) => <Fact k={k}>{v}</Fact>}</For></dl></div>}</For>
              </Show>
              <Show when={Object.keys(s().file?.workspaces ?? {}).length}><p class="micro">{w().byWorkspace}</p></Show>
              <Show when={levels().length || isNarrowed(p.x.t)}><p class="micro">{w().notCovered}</p></Show>
            </Show>
          </>}</Show>
        </Part></Show>
        <Show when={!role() || roleShow.part().is !== "absent"}>
          <Part title={w().prefers}>
            <Show when={role()} fallback={<p class="ct-text">{w().noRole}</p>}>{(r) => <>
              <p class="micro"><RoleName r={r()} /></p>
              <Show when={needs()}>{(n) => <Show when={n().prefer.length} fallback={<p class="ct-text">{w().prefersNone}</p>}><ol class="tk-prefer"><For each={n().prefer}>{(x) => <li>{x}</li>}</For></ol><p class="micro">{w().prefersHint}</p></Show>}</Show>
              <Lost part={roleShow.part()} />
            </>}</Show>
          </Part>
        </Show>
        <Show when={kit.data() || kit.part().is === "lost"}><Part title={w().kit}>
          <Lost part={kit.part()} />
          <Show when={kit.data()}>{(k) => <>
            <Show when={k().kit} fallback={<p class="ct-text">{w().kitNone}</p>}>{(x) => <>
              <ul class="ct-lines"><For each={x().items}>{(i) => <li><button type="button" class="tk-link" onClick={() => p.onItem({ mode: "index", node: node(), id: i.id })}>{i.id}</button><Show when={i.instead_of}>{(o) => <span class="micro"> · {w().insteadOf(o())}</span>}</Show></li>}</For></ul>
              <Show when={x().missing.length}><p class="micro">{w().kitMissing}</p><ul class="ct-log"><For each={x().missing}>{(m) => <li class="is-hold">{m.id}<p class="micro">{m.why}</p></li>}</For></ul></Show>
            </>}</Show>
          </>}</Show>
        </Part></Show>
      </>
    );
  };

  const lost = () => { const x = show.part(); return p.x.lost ? p.store.nodes().find((n) => n.id === node())?.error ?? "" : x.is === "lost" ? x.why : null; };
  return (
    <Dialog size="wide" class="ct-box tk-box" icon="nav.tasks" label={p.x.t.title} title={`${p.x.t.title}`} crumb={p.x.nodeName} onClose={() => p.onClose()}
      actions={<>
        <Show when={!isOver(p.x.t)}><Button variant="danger" disabled={off()} confirm={w().sure} armed={arming.is("cancel")} {...arming.confirm()} onClick={() => arming.press("cancel", () => void change("task.cancel", { rev: task()!.rev }))}>{w().cancel}</Button></Show>
        <span class="sp" />
        <Show when={pane()}>{(x) => <Button onClick={() => { p.onClose(); p.onOpenPane(x()); }}>{w().openRun}</Button>}</Show>
        <Button keyName="Esc" onClick={() => p.onClose()}>{lexicon.verbs.close}</Button>
      </>}>
      <ChoiceGroup size="compact" label={w().tabs.label} value={page()} onChange={setPage} items={PAGES.map((x) => ({ id: x, get label() { return w().tabs[x]; } }))} />
      <div class="ct-body" data-page={page()}>
        <p class="ct-text ct-now"><Badge tone={AT_TONE[p.x.t.at]}>{wording.tasks.states[p.x.t.at]}</Badge> {standsText(p.x.t, p.now, p.x.skew)}</p>
        <Show when={lost() !== null}><Notice tone="warning"><span role="alert">{task() ? w().stale(lost()!) : w().noAnswer(lost()!)}</span></Notice></Show>
        <Show when={error()}>{(e) => <Notice tone="danger"><span role="alert">{e()}</span></Notice>}</Show>
        <Show when={task()}>{(t) => <>
          <Show when={page() === "now"}><Now t={t()} /></Show>
          <Show when={page() === "work"}><Work t={t()} /></Show>
          <Show when={page() === "means"}><Means t={t()} /></Show>
        </>}</Show>
      </div>
    </Dialog>
  );
}
