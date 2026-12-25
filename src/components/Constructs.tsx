import { For, Show, createMemo, createResource, createSignal, onCleanup } from "solid-js";
import { DockGlyph, DockHead } from "./SideDock";
import Reveal from "./Reveal";
import type { MenuItem } from "./ContextMenu";
import type { Constructs as Store } from "../constructStore";
import { constructCall } from "../constructStore";
import { brokenOf, grouped, lastOf, mainAct, needsUser, newConstructText, parsePeriod, periodOf, span, type Act, type ConstructDetails, type ConstructRun, type Group, type Placed } from "../constructs";
import { kept } from "../kept";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { Badge, Button, Dialog, IconButton, Notice, Option } from "../ui";
import PromptBox from "./PromptBox";

const FOLDED = "deck.constructs.folded";
const DRAFT = "deck.constructs.draft";
const read = (key: string) => { try { return localStorage.getItem(key); } catch { return null; } };
const write = (key: string, v: string | null) => { try { if (v === null) localStorage.removeItem(key); else localStorage.setItem(key, v); } catch { /* per-viewer convenience only */ } };
const plain = (e: unknown) => String(e).replace(/^Error: /, "").replace(/^[a-z_]+: /, "");

export interface MainChat { pane: string; name: string; node: string }
interface Props {
  store: Store;
  mains: MainChat[];
  onMenu: (e: MouseEvent, title: string, items: MenuItem[]) => void;
  /** Sends the text to that MAIN and shows its chat. */
  onSend: (pane: string, text: string) => Promise<void>;
  onNewMain: () => void;
  /** Shows the chat of a bot that is one. */
  onOpenPane: (pane: string) => void;
}

/** CONSTRUCTS (#76): the bots of every linked node, whichever chat is open. */
export default function Constructs(p: Props) {
  const w = () => wording.constructs;
  const nodes = p.store.nodes;
  const groups = kept(() => grouped(nodes()), "id");
  const broken = kept(() => brokenOf(nodes()), "id");
  const [folded, setFolded] = createSignal<Record<string, boolean>>(JSON.parse(read(FOLDED) ?? "{}"));
  const fold = (g: Group) => { const next = { ...folded(), [g]: !folded()[g] }; setFolded(next); write(FOLDED, JSON.stringify(next)); };
  const [now, setNow] = createSignal(Date.now());
  const clock = setInterval(() => setNow(Date.now()), 1000);
  onCleanup(() => clearInterval(clock));

  // One command at a time per bot; what a node refused stands on its card.
  const [busy, setBusy] = createSignal<Record<string, boolean>>({});
  const [errors, setErrors] = createSignal<Record<string, string | null>>({});
  const run = async (key: string, work: () => Promise<unknown>) => {
    if (busy()[key]) return;
    setBusy({ ...busy(), [key]: true }); setErrors({ ...errors(), [key]: null });
    try { await work(); } catch (e) { setErrors({ ...errors(), [key]: plain(e) }); } finally { setBusy({ ...busy(), [key]: false }); }
  };
  const act = (x: Placed, method: string, params: Record<string, unknown> = {}) => run(x.key, () => p.store.act(x.node.id, method, { id: x.bot.id, ...params }));

  // The box over the window is found by its bot again at each use: it follows the list.
  const [open, setOpen] = createSignal<string | null>(null);
  const [period, setPeriod] = createSignal<Placed | null>(null);
  const [removing, setRemoving] = createSignal<{ x: Placed; would: { runs: number; events: number; data_bytes: number; unknown: number } } | null>(null);
  const [moving, setMoving] = createSignal<{ x: Placed; to: string; name: string } | null>(null);
  const [making, setMaking] = createSignal(false);
  const placed = (key: string | null) => groups().flatMap((g) => g.items).find((x) => x.key === key) ?? null;
  const press = (x: Placed, a: Act) => { if (x.bot.chat) p.onOpenPane(x.bot.chat.pane); else if (a === "details") setOpen(x.key); else void act(x, a); };

  const menu = (e: MouseEvent, x: Placed) => {
    if (x.bot.chat) { const { pane } = x.bot.chat; p.onMenu(e, x.bot.name, [{ label: w().acts.open, run: () => p.onOpenPane(pane) }]); return; }
    const m = w().menu, b = x.bot, up = x.node.error === null, still = up && !b.leaving && !b.arriving;
    const others = nodes().filter((n) => n.id !== x.node.id && n.error === null && !n.old);
    p.onMenu(e, b.name, [
      { label: m.details, run: () => setOpen(x.key) },
      { label: m.period, disabled: !still, run: () => setPeriod({ ...x }) },
      // A move that was cut goes on, or is taken back by starting it again.
      ...(b.leaving ? [{ label: m.carryOn, disabled: !up || !nodes().some((n) => n.name === b.leaving && n.error === null), run: () => { const to = nodes().find((n) => n.name === b.leaving); if (to) void run(x.key, () => p.store.move(b.id, x.node.id, to.id)); } }] : []),
      ...(b.arriving && !nodes().some((n) => n.id !== x.node.id && (n.error !== null || n.bots.some((o) => o.id === b.id))) ? [{ label: m.carryOn, disabled: !up, run: () => act(x, "settle") }] : []),
      { label: m.moveTo, disabled: !still || !others.length, items: others.map((n) => ({ label: n.name.toUpperCase(), run: () => setMoving({ x: { ...x }, to: n.id, name: n.name }) })) },
      ...(b.state === "active" || b.state === "failed" || b.state === "paused" ? [{ label: m.stop, disabled: !still, run: () => { void act(x, "stop"); } }] : []),
      // The box that follows says what goes with it and asks.
      { label: m.delete, disabled: !still, run: () => { void run(x.key, async () => { const r = await p.store.act(x.node.id, "delete", { id: b.id }); setRemoving({ x: { ...x }, would: r.would_delete }); }); } },
    ]);
  };

  const Bot = (q: { x: Placed }) => {
    const b = () => q.x.bot;
    const button = () => mainAct(q.x);
    return (
      <article class={`ct is-${q.x.node.error !== null ? "unknown" : b().state}`} data-bot={q.x.key} onContextMenu={(e) => { e.preventDefault(); menu(e, q.x); }}>
        <span class="ct-seal" aria-hidden="true"><DockGlyph tab="constructs" /></span>
        <button type="button" class="ct-main" onClick={() => press(q.x, "details")} title={[b().name, b().about].filter(Boolean).join("\n")}>
          <b class="ct-n">{b().name}</b>
          <span class="ct-w">{q.x.node.name} · {periodOf(b().trigger)}<Show when={b().chat}>{(c) => <> · {w().chatUntil(span(c().ends_ms - now() - q.x.node.skew))}</>}</Show></span>
          <span class="ct-s" classList={{ bad: q.x.node.error === null && b().state === "failed", ask: q.x.node.error === null && needsUser(b()) }}>{lastOf(q.x, now())}</span>
        </button>
        <span class="ct-ops">
          <Show when={button()}>{(a) => <Button size="compact" variant={a() === "retry" || a() === "details" ? "caution" : "secondary"} disabled={busy()[q.x.key]} aria-label={`${w().acts[a()]} · ${b().name}`} onClick={() => press(q.x, a())}>{w().acts[a()]}</Button>}</Show>
          <IconButton size="compact" variant="quiet" label={w().more(b().name)} title={w().more(b().name)} onClick={(e) => menu(e, q.x)}>⋮</IconButton>
        </span>
        <Show when={errors()[q.x.key]}>{(e) => <p class="ct-err" role="alert">✕ {e()}</p>}</Show>
      </article>
    );
  };

  const names = (f: (n: ReturnType<typeof nodes>[number]) => boolean) => nodes().filter(f).map((n) => n.name).join(", ");
  return (
    <>
      <DockHead tab="constructs" />
      <div class="hk-list ct-list">
        <For each={broken()}>{(n) => (
          <section class="ct-broken" tabindex="0" aria-label={w().broken(n.name)}>
            <Notice tone="danger">✕ {w().broken(n.name)}</Notice>
            <Show when={n.stale}><p class="micro ct-note">{w().brokenStale}</p></Show>
            <ul><For each={n.records}>{(r) => <li><b>{r.id}</b> — {r.reason}</li>}</For></ul>
          </section>
        )}</For>
        <For each={groups()}>{(g) => (
          <section class={`ct-group is-${g.id}`} aria-label={w().groups[g.id]}>
            <button type="button" class="ct-gh" aria-expanded={!folded()[g.id]} onClick={() => fold(g.id)}><span aria-hidden="true">{folded()[g.id] ? "▸" : "▾"}</span> {w().groups[g.id]} <b>{g.items.length}</b></button>
            <Show when={!folded()[g.id]}><For each={g.items}>{(x) => <Bot x={x} />}</For></Show>
          </section>
        )}</For>
        <Show when={!groups().length && !broken().length}><div class="hk-empty">▞ {lexicon.empty.constructs}<br />{w().noneHint}</div></Show>
        <Show when={names((n) => n.old)}>{(t) => <p class="micro ct-note">{w().oldNodes(t())}</p>}</Show>
        <Show when={names((n) => n.error !== null && !n.bots.length && !n.broken.length)}>{(t) => <p class="micro ct-note">{w().lostNodes(t())}</p>}</Show>
      </div>
      <div class="dock-foot"><Button size="compact" onClick={() => setMaking(true)} title={w().newHint} icon="+">{lexicon.actions.construct.new}</Button></div>

      <Reveal as="window" when={placed(open())}>{(x) => <Details x={x()} now={now()} busy={!!busy()[x().key]} error={errors()[x().key] ?? null} onAct={(m, params) => act(x(), m, params)} onClose={() => setOpen(null)} />}</Reveal>
      <Reveal as="window" when={period()}>{(x) => (
        <PromptBox title={`${w().periodTitle} · ${x().bot.name}`} value={periodText(x())} placeholder={w().periodHint} onClose={() => setPeriod(null)}
          ok={(v) => { const at = x(); const trigger = parsePeriod(v); void run(at.key, async () => { if (!trigger) throw new Error(w().periodBad); await p.store.act(at.node.id, "update", { id: at.bot.id, revision: at.bot.revision, set: { trigger } }); }); }} />
      )}</Reveal>
      <Reveal as="window" when={removing()}>{(r) => (
        <Dialog label={lexicon.actions.construct.delete} title={`▞ ${lexicon.actions.construct.delete}`} crumb={`${r().x.bot.name} · ${r().x.node.name}`} onClose={() => setRemoving(null)}
          actions={<><Button onClick={() => setRemoving(null)}>CANCEL</Button><Button variant="danger" onClick={() => { const { x } = r(); setRemoving(null); void act(x, "delete", { confirm: true }); }}>{lexicon.actions.construct.delete}</Button></>}>
          <p class="ct-text">{w().deleteText(r().would.runs, r().would.events, bytes(r().would.data_bytes))}</p>
          <Show when={r().would.unknown}><Notice tone="warning">{w().deleteUnknown(r().would.unknown)}</Notice></Show>
        </Dialog>
      )}</Reveal>
      <Reveal as="window" when={moving()}>{(m) => (
        <MoveBox name={m().x.bot.name} from={m().x.node.name} to={m().name} onClose={() => setMoving(null)}
          onGo={() => { const { x, to } = m(); setMoving(null); void run(x.key, () => p.store.move(x.bot.id, x.node.id, to)); }} />
      )}</Reveal>
      <Reveal as="window" when={making()}><NewBox mains={p.mains} onSend={p.onSend} onNewMain={p.onNewMain} onClose={() => setMaking(false)} /></Reveal>
    </>
  );
}

const periodText = (x: Placed) => { const t = x.bot.trigger; return t.kind === "cron" ? [t.cron, t.tz].filter(Boolean).join(" ") : t.kind === "interval" ? periodOf(t).replace(/^\S+ /, "") : ""; };
const bytes = (n: number) => (n < 1024 ? `${n} B` : n < 1048576 ? `${Math.round(n / 1024)} KB` : `${(n / 1048576).toFixed(1)} MB`);

/** What a move does, before it does it. `asked`: an agent wants it. */
export function MoveBox(p: { name: string; from: string; to: string; asked?: boolean; onGo: () => void; onClose: () => void }) {
  const title = () => lexicon.actions.construct.move;
  return (
    <Dialog label={title()} title={`▞ ${title()}`} crumb={`${p.from} → ${p.to}`} onClose={() => p.onClose()}
      actions={<><Button onClick={() => p.onClose()}>CANCEL</Button><Button variant="primary" onClick={() => p.onGo()}>{title()}</Button></>}>
      <p class="ct-text">{p.asked ? `${wording.constructs.moveAsked} ` : ""}{wording.constructs.moveText(p.name, p.from, p.to)}</p>
    </Dialog>
  );
}

function Details(p: { x: Placed; now: number; busy: boolean; error: string | null; onAct: (method: string, params?: Record<string, unknown>) => Promise<unknown>; onClose: () => void }) {
  const w = () => wording.constructs;
  const b = () => p.x.bot;
  // Read again whenever the list says that something about it changed.
  const stamp = createMemo(() => (p.x.node.error !== null ? null : JSON.stringify([p.x.node.id, b().id, b().revision, b().last_run, b().pending, b().attention, b().state, b().asks, b().trial, b().version])));
  const [more] = createResource(stamp, async () => {
    const [d, h] = await Promise.all([constructCall(p.x.node.id, "get", { id: b().id }), constructCall(p.x.node.id, "history", { id: b().id, limit: 60 })]);
    return { d: d as ConstructDetails, runs: h.runs as ConstructRun[] };
  });
  const seen = () => (more.state === "errored" ? undefined : more.latest);
  const time = (ms: number | null) => (ms === null ? "—" : new Date(ms - p.x.node.skew).toLocaleString());
  const rights = (d: ConstructDetails) => { const r = d.spec.permissions, whole = d.spec.work.agent?.workspace; return [whole && w().wholeIn(whole), r.network && w().network, ...r.read.map(w().reads), ...r.actions.map((a) => w().writes(a.kind, a.target))].filter(Boolean).join(" · ") || w().noRights; };
  const Fact = (q: { k: string; v: string }) => <><dt>{q.k}</dt><dd>{q.v}</dd></>;
  return (
    <Dialog size="wide" class="ct-box" label={b().name} title={`▞ ${b().name}`} crumb={p.x.node.name} onClose={() => p.onClose()} hint={w().asleep} actions={<Button onClick={() => p.onClose()}>CLOSE</Button>}>
      <div class="ct-body">
        <p class="ct-text"><Badge tone={p.x.node.error !== null ? "neutral" : ({ active: "success", failed: "danger", paused: "warning", stopped: "neutral" } as const)[b().state]}>{w().groups[p.x.node.error !== null ? "unknown" : b().state]}</Badge> {lastOf(p.x, p.now)}</p>
        <Show when={p.error}>{(e) => <Notice tone="danger">{e()}</Notice>}</Show>
        <For each={b().asks}>{(a) => (
          <Notice tone="warning">
            <p><b>{w().allowTitle(a.version)}</b></p>
            <ul class="ct-wants"><For each={a.wants}>{(x) => <li>{x}</li>}</For></ul>
            <Button size="compact" variant="success" disabled={p.busy} onClick={() => void p.onAct("approve", { version: a.version })}>{w().allow}</Button>
          </Notice>
        )}</For>
        <Show when={seen()?.d.events.some((e) => e.yours)}>
          <h4>{w().settle}</h4>
          <For each={seen()!.d.events.filter((e) => e.yours)}>{(e) => (
            <div class="ct-ev">
              <b>{e.key}</b>
              <span class="micro">{[e.target, time(e.at_ms), e.error].filter(Boolean).join(" · ")}</span>
              <p class="micro">{e.stage === "unknown" ? w().settleHint : w().settleFailed}</p>
              <div class="ct-row">
                <Show when={e.stage === "unknown"}>
                  <Button size="compact" disabled={p.busy} onClick={() => void p.onAct("resolve", { key: e.key, written: true })}>{w().written}</Button>
                  <Show when={seen()!.d.spec.work.verify}><Button size="compact" disabled={p.busy} onClick={() => void p.onAct("retry")}>{w().lookAgain}</Button></Show>
                </Show>
                <Button size="compact" variant="caution" disabled={p.busy} onClick={() => void p.onAct("resolve", { key: e.key, written: false })}>{e.stage === "unknown" ? w().notWritten : w().again}</Button>
                <Button size="compact" variant="quiet" disabled={p.busy} onClick={() => void p.onAct("drop", { key: e.key })}>{w().dropIt}</Button>
              </div>
            </div>
          )}</For>
        </Show>
        <Show when={b().about}><p class="ct-text">{b().about}</p></Show>
        <dl class="ct-facts">
          <Fact k={w().when} v={periodOf(b().trigger)} />
          <Fact k={w().next} v={time(b().next_ms)} />
          <Fact k={w().lastGood} v={b().last_ok_ms === null ? "—" : `${time(b().last_ok_ms)} · ${span(p.now + p.x.node.skew - b().last_ok_ms!)}`} />
          <Fact k={w().calls} v={w().callsOf(b().ai_today, b().ai_per_day, b().ai_total)} />
          <Show when={seen()}>{(m) => (
            <>
              <Fact k={w().rights} v={rights(m().d)} />
              <Show when={m().d.spec.secrets.length}><Fact k={w().secrets} v={m().d.spec.secrets.map((s) => `${s.from} → ${s.for.join(", ")}`).join(" · ")} /></Show>
              <Fact k={w().limits} v={((l) => m().d.spec.work.agent?.workspace ? `${l.timeout_s} s` : w().limitsOf(l.timeout_s, l.processes, l.memory_mb, l.output_kb))(m().d.spec.limits)} />
              <dt>{w().version}</dt>
              <dd class="ct-row"><For each={m().d.versions.slice(-6)}>{(v) => (
                <Show when={!v.runs && v.tested && !v.asks} fallback={<span class="micro">{w().version.toLowerCase()} {v.version}: {v.runs ? w().runsNow : w().untestedVersion}</span>}>
                  <Button size="compact" disabled={p.busy} onClick={() => void p.onAct("use", { version: v.version, revision: b().revision })}>{w().useVersion(v.version)}</Button>
                </Show>
              )}</For></dd>
            </>
          )}</Show>
        </dl>
        <Show when={more.state === "errored"}><Notice tone="danger">{plain(more.error)}</Notice></Show>
        <Show when={seen()}>{(m) => (
          <>
            <h4>{w().history}</h4>
            <Show when={m().runs.length} fallback={<p class="micro">{w().noHistory}</p>}>
              <ol class="ct-runs"><For each={m().runs}>{(r) => (
                <li classList={{ bad: !r.ok }}>
                  <span class="micro">{time(r.at_ms)}</span> <b>{r.ok ? "✓" : "✕"} {w().kinds[r.kind] ?? r.kind}</b>{" "}
                  <span>{[r.times > 1 ? w().times(r.times) : r.events ? w().events(r.events) : null, r.ai ? `AI ${r.ai}` : null, r.reason, `${Math.max(1, Math.round(r.ms / 100)) / 10} s`].filter(Boolean).join(" · ")}</span>
                  <Show when={r.notes?.length || r.log}><details><summary>{w().log}</summary><pre>{[...(r.notes ?? []), r.log].filter(Boolean).join("\n")}</pre></details></Show>
                </li>
              )}</For></ol>
            </Show>
          </>
        )}</Show>
      </div>
    </Dialog>
  );
}

/** + NEW: the wish in the user's words, handed to a MAIN. The text stays until it is sent. */
function NewBox(p: { mains: MainChat[]; onSend: (pane: string, text: string) => Promise<void>; onNewMain: () => void; onClose: () => void }) {
  const w = () => wording.constructs;
  let box!: HTMLTextAreaElement;
  const [text, setText] = createSignal(read(DRAFT) ?? "");
  const [pick, setPick] = createSignal<string | null>(null);
  const [error, setError] = createSignal<string | null>(null);
  const [busy, setBusy] = createSignal(false);
  const main = () => p.mains.find((m) => m.pane === pick()) ?? (p.mains.length === 1 ? p.mains[0] : null);
  const send = async () => {
    const m = main();
    if (!m || !text().trim() || busy()) return;
    setBusy(true); setError(null);
    try { await p.onSend(m.pane, newConstructText(text())); write(DRAFT, null); p.onClose(); } catch (e) { setError(plain(e)); } finally { setBusy(false); }
  };
  const title = () => lexicon.actions.construct.new;
  return (
    <Dialog size="wide" label={title()} title={`▞ ${title()}`} busy={busy()} dismiss="press" onClose={() => p.onClose()} initialFocus={() => box} hint={w().newHint}
      onKey={(e) => { if (e.key === "Enter" && (e as KeyboardEvent).ctrlKey) { void send(); return true; } }}
      actions={<><Button onClick={() => p.onClose()}>CANCEL</Button>
        <Show when={p.mains.length} fallback={<Button variant="primary" onClick={() => { p.onClose(); p.onNewMain(); }}>{w().startMain}</Button>}>
          <Button variant="primary" disabled={busy() || !text().trim() || !main()} onClick={() => void send()}>{w().send}</Button>
        </Show></>}>
      <textarea ref={box} class="arc-q wide ct-wish" rows={5} aria-label={w().wish} placeholder={`${w().wish}.\n\n${w().wishExample}`} value={text()} onInput={(e) => { setText(e.currentTarget.value); write(DRAFT, e.currentTarget.value || null); }} />
      <Show when={p.mains.length > 1}>
        <div class="lbl">{w().whichMain}</div>
        <For each={p.mains}>{(m) => <Option mark={main()?.pane === m.pane ? "●" : "○"} label={m.name} hint={m.node} state={main()?.pane === m.pane ? "selected" : undefined} onPick={() => setPick(m.pane)} />}</For>
      </Show>
      <Show when={!p.mains.length}><Notice tone="warning">{w().noMain}</Notice></Show>
      <Show when={error()}>{(e) => <Notice tone="danger">{e()}</Notice>}</Show>
    </Dialog>
  );
}
