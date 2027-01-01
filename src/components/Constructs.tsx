import { For, Show, createComputed, createEffect, createMemo, createSignal, createUniqueId, on, onCleanup, onMount } from "solid-js";
import { DockHead } from "./SideDock";
import Reveal from "./Reveal";
import type { MenuItem } from "./ContextMenu";
import { Archive, KeptBox, MigrationBox, type Kept } from "./BotArchive";
import { DecisionBox, Decisions } from "./BotDecisions";
import { Details, type Part } from "./BotDetails";
import type { Constructs as Store } from "../constructStore";
import { GROUPS, aimAt, brokenOf, doubtOf, does, groupOf, lastOf, lifeOf, mainAct, needsUser, newConstructText, parseDoubt, parsePeriod, periodOf, placed, plain, slotsOf, span, strayed, type Act, type Aim, type Doubt, type Group, type Placed, type Trigger } from "../constructs";
import { waiting, type Decision } from "../decisions";
import { NotConfirmed } from "../node";
import { kept, snapshot } from "../kept";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { BOT_STATE, Button, CardActions, ChoiceGroup, Dialog, FoldIcon, Icon, IconButton, Notice, Option, StateIcon } from "../ui";
import type { IconKey } from "../theme/icons";
import PromptBox from "./PromptBox";

const FOLDED = "deck.constructs.folded";
const DRAFT = "deck.constructs.draft";
/** The draft was sent, and it is not known whether it arrived. */
const DOUBT = "deck.constructs.doubt";
/** The reports the user has opened: `{node: migration version}`. A finished one is shown until then. */
const REPORTS = "deck.constructs.reports";
const read = (key: string) => { try { return localStorage.getItem(key); } catch { return null; } };
const write = (key: string, v: string | null) => { try { if (v === null) localStorage.removeItem(key); else localStorage.setItem(key, v); } catch { /* per-viewer convenience only */ } };
const parsed = <T,>(key: string): Record<string, T> => { try { return JSON.parse(read(key) ?? "{}") ?? {}; } catch { return {}; } };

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
  hasPane: (pane: string) => boolean;
  /** The card (`Placed.id`) that a link in a chat asked for: its details open once. */
  asked?: string | null;
  onAsked?: () => void;
}
type View = "list" | "decisions" | "archive";
/** Px on a card: the least of a node's name with its gap, and the fold's button (`.ct-w`, `.ct-s` in dock.css). */
const NODE_ROOM = 42, FOLD_ROOM = 26;
/** What sets a bot to work, as a picture; its words stand in the card's second line. */
const KIND: Record<Trigger["kind"], IconKey> = { interval: "bot.interval", cron: "bot.cron", live: "bot.live", event: "bot.event" };
/** The card last opened and the unfolded ones (`Placed.id`): they outlive the closed panel, not the window. */
const [chosen, setChosen] = createSignal<string | null>(null);
const [unfolded, setUnfolded] = createSignal<Record<string, boolean>>({});

/** CONSTRUCTS (#76): the bots of every linked node, whichever chat is open. */
export default function Constructs(p: Props) {
  const w = () => wording.constructs;
  const nodes = p.store.nodes;
  // One flat list, so that a card, its menu and its boxes stay with their bot whatever moves around it (#106).
  const bots = kept(() => placed(nodes()), "id");
  const inGroup = (g: Group) => bots().filter((x) => groupOf(x) === g);
  const broken = kept(() => brokenOf(nodes()), "id");
  const [folded, setFolded] = createSignal<Record<string, boolean>>(parsed(FOLDED));
  const fold = (g: Group) => { const next = { ...folded(), [g]: !folded()[g] }; setFolded(next); write(FOLDED, JSON.stringify(next)); };
  /** The list as it stands: a group's head, then its cards. One flat list, so that a bot whose state changes takes its card along. */
  const rows = createMemo(() => GROUPS.flatMap((g): (Group | Placed)[] => { const of = inGroup(g); return of.length ? [g, ...(folded()[g] ? [] : of)] : []; }));
  // A moved element loses the focus: the same button gets it back, or the card's group when that is folded.
  let list!: HTMLDivElement;
  let held: { el: HTMLElement; id: string } | null = null;
  createComputed(on(rows, () => {
    const el = document.activeElement, id = el instanceof HTMLElement ? el.closest<HTMLElement>(".ct[data-bot]")?.dataset.bot : undefined;
    held = id ? { el: el as HTMLElement, id } : null;
  }, { defer: true }));
  createEffect(on(rows, () => {
    const was = held;
    held = null;
    if (!was || (document.activeElement && document.activeElement !== document.body)) return;
    const x = find(was.id);
    (was.el.isConnected ? was.el : x && list.querySelector<HTMLElement>(`.ct-gh[data-group=${groupOf(x)}]`))?.focus({ preventScroll: true });
  }, { defer: true }));
  const [view, setView] = createSignal<View>("list");
  // An archive is offered where a node has one.
  const views = (): View[] => ["list", "decisions", ...(nodes().some((n) => does(n, "life")) ? ["archive" as const] : [])];
  const shownView = () => (views().includes(view()) ? view() : "list");
  const waits = createMemo(() => waiting(p.store.decisions()));
  const [now, setNow] = createSignal(Date.now());
  const clock = setInterval(() => setNow(Date.now()), 1000);
  onCleanup(() => clearInterval(clock));

  // One command at a time per bot; what a node refused stands on its card.
  const [busy, setBusy] = createSignal<Record<string, boolean>>({});
  const [errors, setErrors] = createSignal<Record<string, string | null>>({});
  /** What was not done to a bot that has no card (any more). */
  const [notice, setNotice] = createSignal<string | null>(null);
  const run = async (key: string, work: () => Promise<unknown>): Promise<boolean> => {
    if (busy()[key]) return false;
    setBusy({ ...busy(), [key]: true }); setErrors({ ...errors(), [key]: null }); setNotice(null);
    try { await work(); return true; } catch (e) { const t = plain(e); if (find(key)) setErrors({ ...errors(), [key]: t }); else setNotice(t); return false; } finally { setBusy({ ...busy(), [key]: false }); }
  };
  const find = (id: string | null) => bots().find((x) => x.id === id);
  /** Goes on only while the bot is what the user saw when they opened its menu or box. */
  const same = (aim: Aim, period = false): Placed => {
    const now = find(aim.id), why = strayed(aim, now, period);
    if (why) throw new Error(w().strayed[why](aim.name));
    return now!;
  };
  const act = (aim: Aim, method: string, params: Record<string, unknown> = {}) => run(aim.id, () => { same(aim); return p.store.act(aim.node, method, { id: aim.bot, ...params }); });

  // A box over the window belongs to the bot it was opened for and goes with it.
  const [open, setOpen] = createSignal<{ aim: Aim; part?: Part; task?: string | null; /** The version they had tried, to run from then on: no news to them when it does. */ next?: number } | null>(null);
  const [period, setPeriod] = createSignal<{ aim: Aim; text: string } | null>(null);
  const [removing, setRemoving] = createSignal<{ aim: Aim; node: string; would: { runs: number; events: number; data_bytes: number; unknown: number } } | null>(null);
  const [moving, setMoving] = createSignal<{ aim: Aim; from: string; to: string; name: string } | null>(null);
  const [making, setMaking] = createSignal(false);
  const [deciding, setDeciding] = createSignal<Decision | null>(null);
  /** What the user wrote to a question and did not send yet: the box is built anew when they read it again. */
  const drafts = new Map<string, string>();
  const [keptBot, setKeptBot] = createSignal<Kept | null>(null);
  const [report, setReport] = createSignal<string | null>(null);
  const details = (id: string, part?: Part, task?: string | null) => { const x = find(id); if (x) { setChosen(id); setOpen({ aim: aimAt(x), part, task }); } };
  // Opened again, the panel stands where it was left.
  /** What has no room on a card: `name` leaves none for the node, which goes to the line below; `says`: the reason is cut, so it unfolds. */
  const [tight, setTight] = createSignal<Record<string, { name: boolean; says: boolean }>>({});
  const measure = () => {
    const was = tight(), next: Record<string, { name: boolean; says: boolean }> = {};
    for (const card of list.querySelectorAll<HTMLElement>(".ct")) {
      const id = card.dataset.bot!, name = card.querySelector(".ct-n")!, line = card.querySelector(".ct-s")!, why = line.querySelector<HTMLElement>("b");
      const open = card.classList.contains("open");
      next[id] = open && was[id] ? was[id] : { name: name.scrollWidth + NODE_ROOM > name.parentElement!.clientWidth, says: !!why && why.offsetWidth > line.clientWidth - (card.querySelector(".ct-fold") ? FOLD_ROOM : 0) };
    }
    if (JSON.stringify(next) !== JSON.stringify(was)) setTight(next);
  };
  const said = createMemo(() => `${shownView()}${JSON.stringify(rows().map((x) => (typeof x === "string" ? x : [x.id, x.bot.name, groupOf(x) === "failed" || needsUser(x) ? lastOf(x, now()) : ""])))}`);
  createEffect(on(said, measure));
  onMount(() => { const sized = new ResizeObserver(measure); sized.observe(list); onCleanup(() => sized.disconnect()); });
  onMount(() => { const id = chosen(); if (id) [...list.querySelectorAll<HTMLElement>(".ct")].find((el) => el.dataset.bot === id)?.scrollIntoView?.({ block: "nearest" }); });
  createEffect(on(() => p.asked, (id) => { if (id) { details(id); p.onAsked?.(); } }));
  const press = (x: Placed, a: Act) => { if (x.bot.chat) p.onOpenPane(x.bot.chat.pane); else if (a === "details") details(x.id); else void act(aimAt(x), a); };
  /** A command from the details: what changed under them is said once, then they stand for what is shown now. */
  const actOpen = async (method: string, params: Record<string, unknown> = {}) => {
    let o = open()!;
    const x = find(o.aim.id);
    if (x && o.next === x.bot.version && o.next !== o.aim.version) setOpen(o = { ...o, aim: aimAt(x), next: undefined });
    const stray = x && strayed(o.aim, x);
    const ok = await act(o.aim, method, params);
    if (open() === o) { if (stray === "changed") setOpen({ ...o, aim: aimAt(x!) }); else if (ok && method === "trial" && params.apply) setOpen({ ...o, next: Number(params.version) }); else if (ok && method === "use") setOpen({ ...o, aim: { ...o.aim, version: Number(params.version) } }); }
    return ok;
  };
  const decide = (d: Decision) => {
    if (d.kind === "chat") { if (d.pane) p.onOpenPane(d.pane); return; }
    const id = `${d.node}|${d.botId}`;
    if (!d.hold) { details(id); return; }
    // A copy: a row of the list is changed in place, and an answer must be for what was read.
    setOpen(null); setDeciding(snapshot(d));
  };
  const [reports, setReports] = createSignal(parsed<number>(REPORTS));
  const openReport = (id: string) => { const m = nodes().find((n) => n.id === id)?.migration; if (m && m.state === "") { const next = { ...reports(), [id]: m.version }; setReports(next); write(REPORTS, JSON.stringify(next)); } setNotice(null); setReport(id); };
  const migrated = (all: boolean) => nodes().filter((n) => n.migration && does(n, "migration") && (all || n.migration.state !== "" || reports()[n.id] !== n.migration.version));

  const menu = (e: MouseEvent, x: Placed) => {
    setChosen(x.id);
    if (x.bot.chat) { const { pane } = x.bot.chat; p.onMenu(e, x.bot.name, [{ label: w().acts.open, run: () => p.onOpenPane(pane) }]); return; }
    // Everything a row does is meant for this bot as it is now, not for whatever the card shows when it is pressed.
    const aim = aimAt(x), m = w().menu, b = x.bot, up = x.node.error === null, still = up && !b.leaving && !b.arriving, over = !!b.life?.ended;
    const others = nodes().filter((n) => n.id !== aim.node && n.error === null && !n.old).map((n) => ({ id: n.id, name: n.name }));
    const from = x.node.name, text = periodText(x), leaving = b.leaving;
    p.onMenu(e, aim.name, [
      { label: m.details, run: () => details(aim.id) },
      ...(over && does(x.node, "life") ? [{ label: w().restore, disabled: !still, run: () => void restore(aim) }] : []),
      ...(over ? [] : [{ label: m.period, disabled: !still, run: () => setPeriod({ aim, text }) }]),
      // A move that was cut goes on, or is taken back by starting it again.
      ...(leaving ? [{ label: m.carryOn, disabled: !up || !nodes().some((n) => n.name === leaving && n.error === null), run: () => { const to = nodes().find((n) => n.name === leaving); if (to) void run(aim.id, () => { same(aim); return p.store.move(aim.bot, aim.node, to.id); }); } }] : []),
      ...(b.arriving && !nodes().some((n) => n.id !== aim.node && (n.error !== null || n.bots.some((o) => o.id === aim.bot))) ? [{ label: m.carryOn, disabled: !up, run: () => void act(aim, "settle") }] : []),
      { label: m.moveTo, disabled: !still || !others.length, items: others.map((n) => ({ label: n.name.toUpperCase(), run: () => setMoving({ aim, from, to: n.id, name: n.name }) })) },
      ...(b.state === "active" || b.state === "failed" || b.state === "paused" ? [{ label: m.stop, disabled: !still, run: () => { void act(aim, "stop"); } }] : []),
      // The box that follows says what goes with it and asks.
      { label: m.delete, disabled: !still, run: () => { void run(aim.id, async () => { same(aim); const r = await p.store.act(aim.node, "delete", { id: aim.bot }); setRemoving({ aim, node: from, would: r.would_delete }); }); } },
    ]);
  };
  const restore = (aim: Aim) => run(aim.id, () => { const x = same(aim); return p.store.act(aim.node, "archive.restore", { id: aim.bot, revision: x.bot.revision }); });

  const Bot = (q: { x: Placed }) => {
    const b = () => q.x.bot, up = () => q.x.node.error === null, state = () => groupOf(q.x);
    const button = () => mainAct(q.x);
    const failed = () => state() === "failed", asks = () => up() && needsUser(q.x), says = createUniqueId();
    const period = () => [periodOf(b().trigger), b().chat && w().chatUntil(span(b().chat!.ends_ms - now() - q.x.node.skew))].filter(Boolean).join(" · ");
    /** What unfolds under it: until when, who is busy, what comes next, what it is for. An older server says little of it. */
    const more = () => { const x = b(), look = x.life?.last_look; return [...(x.life?.ended ? [] : [lifeOf(x.life?.spec), look && x.life!.spec.kind !== "persistent" ? w().looked(w().looks[look.evidence.state] ?? look.evidence.state, span(now() + q.x.node.skew - look.at_ms)) : null, x.queue ? slotsOf(x.queue) : null, x.next ? w().upNext(x.next) : null]), x.about].filter((t): t is string => !!t); };
    const room = () => tight()[q.x.id], unfolds = () => !!more().length || !!room()?.says;
    const isOpen = () => unfolded()[q.x.id] && unfolds();
    /** The node, where the name took its place. */
    const node = () => (room()?.name ? `${q.x.node.name} · ` : "");
    return (
      <article class={`ct ui-row is-card is-${state()}`} classList={{ sel: chosen() === q.x.id, open: isOpen(), "is-tall": isOpen(), "is-success": state() === "active" && !asks(), "is-attention": asks() && !failed(), "is-error": failed() }} data-bot={q.x.id} aria-label={`${b().name} · ${w().groups[state()]}`} onContextMenu={(e) => { e.preventDefault(); menu(e, q.x); }}>
        <span class="ct-seal"><span class="ct-kind"><Icon name={b().chat ? "bot.chat" : KIND[b().trigger.kind] ?? "bot.event"} size={20} /></span><StateIcon state={asks() ? "input" : BOT_STATE[state()]} /></span>
        <button type="button" class="ct-main" aria-describedby={says} onClick={() => press(q.x, "details")} title={[`${b().name} · ${q.x.node.name}`, period(), lastOf(q.x, now()), b().about].filter(Boolean).join("\n")}>
          <b class="ct-n">{b().name}</b><Show when={!room()?.name}><span class="ct-w">{q.x.node.name}</span></Show>
        </button>
        <span class="ct-ops">
          <Show when={button()}>{(a) => <Button size="compact" variant={a() === "retry" || a() === "details" ? "caution" : "secondary"} aria-disabled={busy()[q.x.id] || undefined} aria-label={`${w().acts[a()]} · ${b().name}`} onClick={(e) => { if (e.detail < 2 && !busy()[q.x.id]) press(q.x, a()); }}>{w().acts[a()]}</Button>}</Show>
          <IconButton size="compact" variant="quiet" label={w().more(b().name)} title={w().more(b().name)} onClick={(e) => menu(e, q.x)}><Icon name="action.more" /></IconButton>
        </span>
        <span class="ct-s" id={says}><Show when={failed() || asks()} fallback={<>{node()}{period()} · {lastOf(q.x, now())}</>}><b classList={{ bad: failed(), ask: !failed() }}>{lastOf(q.x, now())}</b> · {node()}{period()}</Show></span>
        <Show when={unfolds()}><button type="button" class="ct-fold" aria-expanded={isOpen()} aria-label={`${w().parts.about} · ${b().name}`} onClick={() => setUnfolded({ ...unfolded(), [q.x.id]: !isOpen() })}><FoldIcon open={isOpen()} /></button></Show>
        <Show when={isOpen() && more().length}><div class="ct-more"><For each={more()}>{(t) => <span>{t}</span>}</For></div></Show>
        <Show when={errors()[q.x.id]}>{(e) => <p class="ct-err" role="alert"><StateIcon state="failed" /> {e()}</p>}</Show>
      </article>
    );
  };
  const Head = (q: { g: Group }) => <button type="button" class={`ct-gh is-${q.g}`} data-group={q.g} aria-expanded={!folded()[q.g]} onClick={() => fold(q.g)}><FoldIcon open={!folded()[q.g]} /> {w().groups[q.g]} <b>{inGroup(q.g).length}</b></button>;

  const names = (f: (n: ReturnType<typeof nodes>[number]) => boolean) => nodes().filter(f).map((n) => n.name).join(", ");
  return (
    <>
      <DockHead tab="constructs" />
      <div class="ct-views"><ChoiceGroup size="compact" label={w().views.label} value={shownView()} onChange={setView}
        items={views().map((id) => ({ id, get label() { return id === "decisions" ? w().views.decisions(waits()) : w().views[id]; }, get title() { return id === "decisions" && waits() ? w().nAsking(waits()) : undefined; } }))} /></div>
      <div ref={list} class="hk-list ct-list" data-view={shownView()}>
        <Show when={notice()}>{(t) => <div class="ct-notice"><Notice tone="warning"><span role="alert">{t()}</span></Notice><Button size="compact" variant="quiet" onClick={() => setNotice(null)}>{w().dismiss.toUpperCase()}</Button></div>}</Show>
        <Show when={shownView() !== "decisions"}><For each={migrated(shownView() === "archive")}>{(n) => (
          <div class="ct-report"><span class="micro" title={wording.migration.line(n.name, n.migration!.done, n.migration!.total)}>{wording.migration.line(n.name, n.migration!.done, n.migration!.total)}</span><Button size="compact" onClick={() => openReport(n.id)}>{wording.migration.open}</Button></div>
        )}</For></Show>
        <Show when={shownView() === "decisions"}><Decisions store={p.store} now={now()} onOpen={decide} onBot={(id) => details(id)} /></Show>
        <Show when={shownView() === "archive"}><Archive nodes={nodes()} onOpen={(k) => { setNotice(null); setKeptBot(k); }} /></Show>
        <Show when={shownView() === "list"}>
          <For each={broken()}>{(n) => (
            <section class="ct-broken" tabindex="0" aria-label={w().broken(n.name)}>
              <Notice tone="danger">{w().broken(n.name)}</Notice>
              <Show when={n.stale}><p class="micro ct-note">{w().brokenStale}</p></Show>
              <ul><For each={n.records}>{(r) => <li><b>{r.id}</b> — {r.reason}</li>}</For></ul>
            </section>
          )}</For>
          <For each={rows()}>{(r) => (typeof r === "string" ? <Head g={r} /> : <Bot x={r} />)}</For>
          <Show when={!bots().length && !broken().length}><div class="hk-empty">{lexicon.empty.constructs}<br />{w().noneHint}</div></Show>
        </Show>
        <Show when={shownView() !== "archive"}>
          <Show when={names((n) => n.error === null && does(n, "holds") && !n.ice)}>{(t) => <p class="micro ct-note">{wording.ice.toggle(t())}: off</p>}</Show>
          <Show when={names((n) => n.old)}>{(t) => <p class="micro ct-note">{w().oldNodes(t())}</p>}</Show>
          <Show when={names((n) => n.error !== null && !n.broken.length && (shownView() === "decisions" || !n.bots.length))}>{(t) => <p class="micro ct-note">{w().lostNodes(t())}</p>}</Show>
        </Show>
      </div>
      <div class="dock-foot"><Button size="compact" onClick={() => setMaking(true)} title={w().newHint} icon={<Icon name="action.add" />}>{lexicon.actions.construct.new}</Button></div>

      <Reveal as="window" when={open() && find(open()!.aim.id) ? { o: open()!, x: find(open()!.aim.id)! } : null}>{(v) => (
        <Details x={v().x} now={now()} part={v().o.part} task={v().o.task} busy={!!busy()[v().x.id]} error={errors()[v().x.id] ?? null} decisions={p.store.decisions().filter((d) => d.hold && d.node === v().x.node.id && d.botId === v().x.bot.id)}
          onDecision={decide} onAct={actOpen} onRestore={() => void restore(v().o.aim)} onClose={() => setOpen(null)} />
      )}</Reveal>
      <Reveal as="window" when={deciding()}>{(d) => (
        <Show when={d()} keyed>{(at) => <DecisionBox d={at} drafts={drafts} store={p.store} now={now()} onAgain={(x) => setDeciding(snapshot(x))} onClose={() => setDeciding(null)} onOpenPane={p.onOpenPane} hasPane={p.hasPane}
          onTask={(x) => { setDeciding(null); details(`${x.node}|${x.botId}`, x.hold?.task ? "tasks" : "about", x.hold?.task); }} />}</Show>
      )}</Reveal>
      <Reveal as="window" when={keptBot()}>{(k) => (
        <KeptBox k={k()} node={nodes().find((n) => n.id === k().node)} now={now()} busy={!!busy()[k().id]} error={errors()[k().id] ?? notice()} onClose={() => setKeptBot(null)}
          onRestore={(revision) => { const at = k(); void run(at.id, () => p.store.act(at.node, "archive.restore", { id: at.bot.id, revision })).then((ok) => { if (ok && keptBot() === at) { setKeptBot(null); setView("list"); } }); }} />
      )}</Reveal>
      <Reveal as="window" when={nodes().find((n) => n.id === report() && n.migration) ?? null}>{(n) => (
        <MigrationBox node={n()} busy={!!busy()[`${n().id}|report`]} error={notice()} onClose={() => setReport(null)}
          onUndo={(b) => { const node = n().id; return run(`${node}|report`, () => p.store.act(node, "migration.undo", { id: b.id })); }} />
      )}</Reveal>
      <Reveal as="window" when={period()}>{(x) => (
        <PromptBox title={`${w().periodTitle} · ${x().aim.name}`} value={x().text} placeholder={w().periodHint} onClose={() => setPeriod(null)}
          ok={(v) => { const { aim } = x(); const trigger = parsePeriod(v); void run(aim.id, async () => { if (!trigger) throw new Error(w().periodBad); const at = same(aim, true); await p.store.act(aim.node, "update", { id: aim.bot, revision: at.bot.revision, set: { trigger } }); }); }} />
      )}</Reveal>
      <Reveal as="window" when={removing()}>{(r) => (
        <Dialog tone="danger" label={lexicon.actions.construct.delete} title={`${lexicon.actions.construct.delete}`} crumb={`${r().aim.name} · ${r().node}`} onClose={() => setRemoving(null)}
          actions={<><Button keyName="Esc" onClick={() => setRemoving(null)}>{lexicon.verbs.cancel}</Button><Button variant="danger" onClick={() => { const { aim } = r(); setRemoving(null); void act(aim, "delete", { confirm: true }); }}>{lexicon.actions.construct.delete}</Button></>}>
          <p class="ct-text">{w().deleteText(r().would.runs, r().would.events, bytes(r().would.data_bytes))}</p>
          <Show when={r().would.unknown}><Notice tone="warning">{w().deleteUnknown(r().would.unknown)}</Notice></Show>
        </Dialog>
      )}</Reveal>
      <Reveal as="window" when={moving()}>{(m) => (
        <MoveBox name={m().aim.name} from={m().from} to={m().name} onClose={() => setMoving(null)}
          onGo={() => { const { aim, to } = m(); setMoving(null); void run(aim.id, () => { same(aim); return p.store.move(aim.bot, aim.node, to); }); }} />
      )}</Reveal>
      <Reveal as="window" when={making()}><NewBox mains={p.mains} onSend={p.onSend} isOpen={p.hasPane} onShow={p.onOpenPane} onNewMain={p.onNewMain} onClose={() => setMaking(false)} /></Reveal>
    </>
  );
}

const periodText = (x: Placed) => { const t = x.bot.trigger; return t.kind === "cron" ? [t.cron, t.tz].filter(Boolean).join(" ") : t.kind === "interval" ? periodOf(t).replace(/^\S+ /, "") : ""; };
const bytes = (n: number) => (n < 1024 ? `${n} B` : n < 1048576 ? `${Math.round(n / 1024)} KB` : `${(n / 1048576).toFixed(1)} MB`);

/** What a move does, before it does it. `asked`: an agent wants it. */
export function MoveBox(p: { name: string; from: string; to: string; asked?: boolean; onGo: () => void; onClose: () => void }) {
  const title = () => lexicon.actions.construct.move;
  return (
    <Dialog icon="action.swap" label={title()} title={`${title()}`} crumb={`${p.from} → ${p.to}`} onClose={() => p.onClose()}
      actions={<><Button keyName="Esc" onClick={() => p.onClose()}>{lexicon.verbs.cancel}</Button><Button variant="primary" onClick={() => p.onGo()}>{title()}</Button></>}>
      <p class="ct-text">{p.asked ? `${wording.constructs.moveAsked} ` : ""}{wording.constructs.moveText(p.name, p.from, p.to)}</p>
    </Dialog>
  );
}

/** + NEW: the wish in the user's words, handed to a MAIN. The text stays until it is sent. */
function NewBox(p: { mains: MainChat[]; onSend: (pane: string, text: string) => Promise<void>; isOpen: (pane: string) => boolean; onShow: (pane: string) => void; onNewMain: () => void; onClose: () => void }) {
  const w = () => wording.constructs;
  let box!: HTMLTextAreaElement;
  const [text, setText] = createSignal(read(DRAFT) ?? "");
  const [pick, setPick] = createSignal<string | null>(null);
  const [error, setError] = createSignal<string | null>(null);
  const [busy, setBusy] = createSignal(false);
  const [sent, setSentRaw] = createSignal<Doubt | null>(parseDoubt(read(DOUBT)));
  const setSent = (d: Doubt | null) => { setSentRaw(d); write(DOUBT, d && JSON.stringify(d)); };
  /** What stands in the box may have arrived already: it is not simply sent again. */
  const doubt = () => doubtOf(sent(), text());
  const done = () => { setSent(null); write(DRAFT, null); p.onClose(); };
  const main = () => p.mains.find((m) => m.pane === pick()) ?? (p.mains.length === 1 ? p.mains[0] : null);
  const send = async (again = false) => {
    const m = main();
    if (!m || !text().trim() || busy() || (doubt() && !again)) return;
    const words = text().trim();
    setBusy(true); setError(null);
    try { await p.onSend(m.pane, newConstructText(text())); done(); } catch (e) {
      if (e instanceof NotConfirmed) setSent({ pane: m.pane, name: m.name, text: words }); else setError(plain(e));
    } finally { setBusy(false); }
  };
  const title = () => lexicon.actions.construct.new;
  return (
    <Dialog size="wide" icon="action.add" label={title()} title={`${title()}`} busy={busy()} dismiss="press" onClose={() => p.onClose()} initialFocus={() => box} hint={w().newHint}
      onKey={(e) => { if (e.key === "Enter" && (e as KeyboardEvent).ctrlKey) { void send(); return true; } }}
      actions={<><Button keyName="Esc" onClick={() => p.onClose()}>{lexicon.verbs.cancel}</Button>
        <Show when={p.mains.length} fallback={<Button variant="primary" onClick={() => { p.onClose(); p.onNewMain(); }}>{w().startMain}</Button>}>
          <Show when={!doubt()}><Button keyName="Ctrl+Enter" variant="primary" disabled={busy() || !text().trim() || !main()} onClick={() => void send()}>{w().send}</Button></Show>
        </Show></>}>
      <textarea ref={box} class="ui-field arc-q wide ct-wish" rows={5} aria-label={w().wish} placeholder={`${w().wish}.\n\n${w().wishExample}`} value={text()} onInput={(e) => { setText(e.currentTarget.value); write(DRAFT, e.currentTarget.value || null); }} />
      <Show when={p.mains.length > 1}>
        <div class="lbl">{w().whichMain}</div>
        <For each={p.mains}>{(m) => <Option mark={main()?.pane === m.pane ? "●" : "○"} label={m.name} hint={m.node} state={main()?.pane === m.pane ? "selected" : undefined} onPick={() => setPick(m.pane)} />}</For>
      </Show>
      <Show when={!p.mains.length}><Notice tone="warning">{w().noMain}</Notice></Show>
      <Show when={doubt()}>{(d) => (
        <Notice tone="warning">
          <div>{w().unsure(d().name)}</div>
          <CardActions align="end">
            <Show when={p.isOpen(d().pane)}><Button onClick={() => { const { pane } = d(); p.onClose(); p.onShow(pane); }}>{w().unsureOpen}</Button></Show>
            <Button onClick={done}>{w().unsureThere}</Button>
            <Button disabled={busy() || !main()} onClick={() => void send(true)}>{w().unsureAgain}</Button>
          </CardActions>
        </Notice>
      )}</Show>
      <Show when={error()}>{(e) => <Notice tone="danger">{e()}</Notice>}</Show>
    </Dialog>
  );
}
