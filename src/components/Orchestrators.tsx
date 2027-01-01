import { For, Show, createMemo, createSignal } from "solid-js";
import { Rows } from "../rows";
import Reveal from "./Reveal";
import type { Pane, Tree } from "../api";
import type { NodeMark } from "../node";
import {
  buildOrchestra, cardActive, cardShown, chainOf, chatActive, chatsOf, matches, needsUser, shortPath, whereOf,
  type Card, type CellState, type Chat,
} from "../orchestra";
import { chatState, lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { Badge, Button, FoldIcon, Icon, Notice, RUN_STATE, RunMark, ServerSection, StateIcon } from "../ui";
import { treePlates } from "../theme/engine";
import { CellGrid, Legend, spoken, type About, type RunTip } from "./Cells";

/** How far what is shown of a node can be trusted: a short mark and the whole of it. */
export interface NodeNote { kind: NodeMark; text: string; title: string }
/** One sign beside a server's name: that it is down, else how far its data can be trusted. */
export const ServerMark = (p: { error?: string | null; mark?: NodeNote | null }) => <Show when={p.error} fallback={<NodeBadge mark={p.mark} />}><Badge size="compact" tone="warning" title={[p.error, p.mark?.title].filter(Boolean).join(" · ")}>{lexicon.states.offline}</Badge></Show>;
const NodeBadge = (p: { mark?: NodeNote | null }) => <Show when={p.mark}>{(m) => <Badge size="compact" tone={m().kind === "syncing" ? "info" : "neutral"} title={m().title}>{m().text}</Badge>}</Show>;

/** One server's part of ORCHESTRATORS. */
export interface OrchestraSection {
  id: string;
  name: string;
  tree?: Tree;
  error?: string | null;
  connecting?: boolean;
  mark?: NodeNote | null;
}

export interface MainRetry { pane: string; name: string; error: string }

/** + at the end of a head: makes one more of what stands under it. Always there, in the quiet ink. */
export const AddButton = (p: { label: string; hint: string; onClick: () => void }) => (
  <button type="button" class="add new" title={p.label === p.hint ? p.label : `${p.label} · ${p.hint}`} aria-label={p.label} onClick={(e) => { e.stopPropagation(); p.onClick(); }}><Icon name="action.add" /></button>
);

interface Props {
  tip: RunTip;
  sections: OrchestraSection[];
  /** More than one server: each in its own fold, as in REPOSITORIES. */
  multi: boolean;
  /** RUNS' filter: everything, or only what works, waits or failed (a MAIN is always listed). */
  mode: "active" | "all";
  selectedPane: string | null;
  onSelectPane: (paneId: string) => void;
  onPaneMenu: (e: MouseEvent, pane: Pane) => void;
  onNewMain: (server: string) => void;
  onNewRun: (server: string) => void;
  /** A new chat whose MAIN flag the server did not take: offered again, no second chat. */
  mainRetry?: MainRetry | null;
  onRetryMain?: () => void;
  srvFolded: Record<string, boolean>;
  onFoldServer: (id: string, e: MouseEvent) => void;
}

const storage = () => (typeof localStorage === "undefined" ? undefined : localStorage);
/** Cards opened by hand (they start folded), grid folds and the server headers' folds. */
const OPEN_KEY = "deck.orchestra.open";
function loadFlags(): Record<string, boolean> {
  try {
    const v = JSON.parse(storage()?.getItem(OPEN_KEY) ?? "{}");
    return v && typeof v === "object" && !Array.isArray(v) ? v : {};
  } catch { return {}; }
}
const [flags, setFlags] = createSignal<Record<string, boolean>>(loadFlags());
const flag = (k: string) => flags()[k] === true;
function setFlag(k: string, on: boolean) {
  const next = { ...flags() };
  if (on) next[k] = true; else delete next[k];
  setFlags(next);
  try { storage()?.setItem(OPEN_KEY, JSON.stringify(next)); } catch { /* storage unavailable */ }
}

/** The run tree as framed plates, where the family draws it so (src/styles/tree-plates.css): the same rows with more to see on each. */
const plates = () => !!treePlates();
/** Two letters for what runs in a chat. */
export const kindTag = (k: string | null | undefined) => (!k ? "SH" : /claude/i.test(k) ? "CC" : k.slice(0, 2).toUpperCase());
/** One more of what stands above: the dashed line of the plates; elsewhere the + of the head does it alone. */
const NewLine = (p: { label: string; hint: string; onClick: () => void }) => (
  <Show when={plates()}><button type="button" class="tr-btn ss-new" title={p.hint} onClick={() => p.onClick()}><span class="nl">{p.label}</span></button></Show>
);

const two = (n: number) => String(n).padStart(2, "0");

/** RUNS › ORCHESTRATORS: per server, the MAIN cards, then the standalone chats. */
export default function Orchestrators(p: Props) {
  return (
    <Show when={p.multi} fallback={
      // Keyed by server id: a tree refresh brings new section objects, the block (and its searches, filters, focus) stays.
      <For each={p.sections.map((s) => s.id)}>{(id) => {
        const sec = createMemo<OrchestraSection>((prev) => p.sections.find((s) => s.id === id) ?? prev, { id, name: id });
        return <ServerBlock sec={sec()} p={p} />;
      }}</For>}>
      <For each={p.sections.map((s) => s.id)}>{(id) => {
        const sec = createMemo<OrchestraSection>((prev) => p.sections.find((s) => s.id === id) ?? prev, { id, name: id });
        return (
          <ServerSection variant="tree" name={sec().name} link={sec().error ? "bad" : sec().connecting ? "wait" : "ok"} down={!!sec().error}
            folded={!!p.srvFolded[id]} onFold={(e) => p.onFoldServer(id, e)} title={`${sec().error ?? sec().name} · click to ${p.srvFolded[id] ? "unfold" : "fold"}`}
            marks={<ServerMark error={sec().error} mark={sec().mark} />} count={sec().tree?.panes.length ?? 0}>
            <ServerBlock sec={sec()} p={p} />
          </ServerSection>
        );
      }}</For>
    </Show>
  );
}

function ServerBlock(q: { sec: OrchestraSection; p: Props }) {
  const p = q.p;
  const chats = createMemo(() => chatsOf(q.sec.tree));
  const model = createMemo(() => buildOrchestra(q.sec.tree, q.sec.id, chats()));
  const mains = () => model().mains;
  const standalone = createMemo(() => model().standalone.map((x) => ({ id: x.chat.id, ...x })));
  const attention = createMemo(() => model().attention);
  const open = () => !flag(`fold:${q.sec.id}`);
  const soloOpen = () => !flag(`solo:${q.sec.id}`);
  const toggleSolo = () => setFlag(`solo:${q.sec.id}`, soloOpen());
  /** Standalone chats (and workers under them) that need the user: told on the header while the list is folded. */
  const soloAlarm = createMemo(() => standalone().reduce((n, x) => n + (needsUser(x.chat) ? 1 : 0) + (x.card?.problems.length ?? 0), 0));
  const shown = (k: Card) => p.mode === "all" || cardShown(k);
  const cards = createMemo(() => { const m = model(); return m.orphans ? [...m.mains, m.orphans] : m.mains; });
  const allProblems = createMemo(() => {
    const seen = new Set<string>();
    const out: Chat[] = [];
    for (const k of cards()) for (const c of k.problems) if (!seen.has(c.id)) { seen.add(c.id); out.push(c); }
    return out;
  });
  const [listOpen, setListOpen] = createSignal(false);
  return (
    <div class="oc">
      <div class="oc-hd ui-row" title={wording.sidebar.orchestra.header(mains().length)} onClick={() => setFlag(`fold:${q.sec.id}`, open())}>
        <Icon name="action.pin" />
        <span class="oc-t">MAIN</span>
        <span class="oc-sp" />
        <Show when={attention() > 0}>
          <button class="oc-alarm" aria-expanded={listOpen()} title={wording.sidebar.orchestra.attention(attention())}
                  onClick={(e) => { e.stopPropagation(); setListOpen(!listOpen()); if (!open()) setFlag(`fold:${q.sec.id}`, false); }}>
            <StateIcon state="warning" /><b>{attention()}</b>
          </button>
        </Show>
        <span class="oc-n">{two(mains().length)}</span>
        <AddButton label={wording.sidebar.orchestra.newMain} hint={wording.sidebar.orchestra.newMainHint} onClick={() => p.onNewMain(q.sec.id)} />
        <button class="tg" aria-expanded={open()} title={open() ? "collapse" : "expand"} onClick={(e) => { e.stopPropagation(); setFlag(`fold:${q.sec.id}`, open()); }}><FoldIcon open={open()} /></button>
      </div>
      <Reveal when={open()}>
        <div class="oc-body">
          <Reveal when={listOpen() && allProblems().length > 0}>
            <ProblemList items={allProblems()} chats={chats()} tip={p.tip} selected={p.selectedPane} onSelect={p.onSelectPane} keyFor={`srv:${q.sec.id}`} />
          </Reveal>
          <Show when={p.mainRetry && chats().has(p.mainRetry.pane) ? p.mainRetry : null}>{(r) => (
            <div class="oc-retry" role="alert">
              <Notice tone="danger"><p>{wording.sidebar.orchestra.mainFailed(r().name, r().error)}</p><Button size="compact" onClick={() => p.onRetryMain?.()}>{wording.sidebar.orchestra.retryMain}</Button></Notice>
            </div>
          )}</Show>
          <Rows each={cards()}>{(k) => <Reveal when={shown(k())}><CardRow k={k()} p={p} chats={chats()} /></Reveal>}</Rows>
          <Show when={!mains().length}>
            <div class="micro oc-none" title={wording.sidebar.orchestra.noMainsHint}>{wording.sidebar.orchestra.noMains} · {wording.sidebar.orchestra.noMainsHint}</div>
          </Show>
          <NewLine label={wording.sidebar.orchestra.newMain} hint={wording.sidebar.orchestra.newMainHint} onClick={() => p.onNewMain(q.sec.id)} />
        </div>
      </Reveal>
      <div class="oc-hd oc-sa ui-row" title={wording.sidebar.orchestra.standaloneHint} onClick={toggleSolo}>
        <span class="oc-t">{wording.sidebar.orchestra.standalone}</span><span class="oc-sp" />
        <Show when={!soloOpen() && soloAlarm() > 0}>
          <span class="oc-alarm" title={`${lexicon.states.inputRequired} / ${lexicon.states.failed}: ${soloAlarm()}`}><StateIcon state="warning" /><b>{soloAlarm()}</b></span>
        </Show>
        <span class="oc-n">{two(standalone().length)}</span>
        <AddButton label={wording.sidebar.newRun} hint={wording.sidebar.orchestra.newRunHint} onClick={() => p.onNewRun(q.sec.id)} />
        <button class="tg" aria-expanded={soloOpen()} aria-label={wording.sidebar.orchestra.standalone} title={soloOpen() ? "collapse" : "expand"} onClick={(e) => { e.stopPropagation(); toggleSolo(); }}><FoldIcon open={soloOpen()} /></button>
      </div>
      <Reveal when={soloOpen()}>
        <div>
          <Rows each={standalone()}>{(x) => (
            <Reveal when={p.mode === "all" || (x().card ? cardActive(x().card!) : chatActive(x().chat))}>
              <Show when={x().card} fallback={<ChatRow c={x().chat} p={p} chats={chats()} />}>{(k) => <CardRow k={k()} p={p} chats={chats()} plain />}</Show>
            </Reveal>
          )}</Rows>
          <NewLine label={wording.sidebar.newRun} hint={wording.sidebar.orchestra.newRunHint} onClick={() => p.onNewRun(q.sec.id)} />
        </div>
      </Reveal>
    </div>
  );
}

/** What the tip says of a chat: its state, who started it, where it works. */
function aboutChat(c: Chat, chats: ReadonlyMap<string, Chat>): About {
  const w = whereOf(c), chain = chainOf(chats, c).join(" › ");
  return {
    name: c.label, state: RUN_STATE[c.state], word: chatState(c.state),
    lines: [chain && `${chain} › ${c.label}`, c.orphan && wording.sidebar.orchestra.orphans, [w.repo, w.branch].filter(Boolean).join(" / "), c.agent?.display_agent ?? c.agent?.agent ?? c.pane.agent, c.pane.cwd],
  };
}

/** A standalone chat: the tree's session row (name, status), no workers. */
function ChatRow(q: { c: Chat; p: Props; chats: ReadonlyMap<string, Chat> }) {
  const about = () => aboutChat(q.c, q.chats);
  return (
    <div class="ss-line">
      <div class={`ss ui-row is-run ${q.c.id === q.p.selectedPane ? "sel" : ""}`}
           onClick={() => q.p.onSelectPane(q.c.id)} onContextMenu={(e) => { e.preventDefault(); q.p.onPaneMenu(e, q.c.pane); }}>
        <button type="button" class="nm rn" aria-label={spoken(about())} aria-current={q.c.id === q.p.selectedPane ? "true" : undefined} {...q.p.tip.handlers(about)}>{q.c.label}</button>
        <Show when={plates()}><span class="kd" aria-hidden="true">{kindTag(q.c.agent?.display_agent ?? q.c.agent?.agent ?? q.c.pane.agent)}</span></Show>
      </div>
      <span class="ss-st" title={chatState(q.c.state)}><RunMark state={RUN_STATE[q.c.state]} pulse={q.c.state === "input"} /></span>
    </div>
  );
}

/** A MAIN's row (or a chat with workers, or the group without an owner) and, opened, its matrix. */
function CardRow(q: { k: Card; p: Props; chats: ReadonlyMap<string, Chat>; plain?: boolean }) {
  const p = q.p;
  const open = () => flag(`card:${q.k.id}`);
  const toggle = (e: MouseEvent) => { e.stopPropagation(); setFlag(`card:${q.k.id}`, !open()); };
  const counts = createMemo(() => q.k.counts);
  const alarm = () => counts().input + counts().failed;
  const [problemsOnly, setProblemsOnly] = createSignal(false);
  const name = () => q.k.chat?.label ?? wording.sidebar.orchestra.orphans;
  const sel = () => !!q.k.chat && q.k.chat.id === p.selectedPane;
  const about = (): About => {
    const progress = wording.sidebar.orchestra.progress(counts().run, counts().total);
    if (!q.k.chat) return { name: name(), lines: [wording.sidebar.orchestra.orphansHint, progress] };
    const a = aboutChat(q.k.chat, q.chats);
    return { ...a, lines: [progress, ...a.lines] };
  };
  return (
    <div class={`oc-card ${open() ? "open" : ""} ${q.plain ? "plain" : ""} ${sel() ? "sel" : ""}`}>
      <div class="ss-line">
        <div class={`ss ui-row is-run oc-row ${sel() ? "sel" : ""}`} onContextMenu={(e) => { if (q.k.chat) { e.preventDefault(); p.onPaneMenu(e, q.k.chat.pane); } }}>
          <button class="tg oc-chev" aria-expanded={open()} title={open() ? wording.sidebar.orchestra.collapse : wording.sidebar.orchestra.expand} onClick={toggle}><FoldIcon open={open()} /></button>
          {/* The name opens the chat and says so; the group is the arrow's (without a chat there is only the group). */}
          <button class="nm rn" classList={{ "oc-open": !!q.k.chat }} aria-label={spoken(about())} {...p.tip.handlers(about)}
                  aria-current={sel() ? "true" : undefined} aria-expanded={q.k.chat ? undefined : open()}
                  onClick={(e) => { if (q.k.chat) p.onSelectPane(q.k.chat.id); else toggle(e); }}><Show when={q.k.chat} fallback={name()}><span class="oc-name">{name()}</span><span class="oc-go"><Icon name="bot.chat" /></span></Show></button>
          <Show when={alarm() > 0}>
            <button class="oc-alarm" title={wording.sidebar.orchestra.attention(alarm())} aria-expanded={problemsOnly() || open()}
                    onClick={(e) => { e.stopPropagation(); if (!open()) setProblemsOnly(!problemsOnly()); }}><RunMark state={counts().input ? "input" : "failed"} /><b>{alarm()}</b></button>
          </Show>
          <span class="oc-cnt" title={wording.sidebar.orchestra.progress(counts().run, counts().total)}>{counts().run}/{counts().total}</span>
        </div>
        <Show when={q.k.chat} fallback={<span class="ss-st" aria-hidden="true" />}>
          <span class="ss-st" title={chatState(q.k.chat!.state)}><RunMark state={RUN_STATE[q.k.chat!.state]} pulse={q.k.chat!.state === "input"} /></span>
        </Show>
      </div>
      <Reveal when={open()}>
        <Matrix k={q.k} counts={counts()} p={p} chats={q.chats} />
      </Reveal>
      <Reveal when={!open() && problemsOnly() && alarm() > 0}>
        <div class="oc-frame"><ProblemList items={q.k.problems} chats={q.chats} tip={p.tip} selected={p.selectedPane} onSelect={p.onSelectPane} keyFor={`card:${q.k.id}`} /></div>
      </Reveal>
    </div>
  );
}

/** ACTIVITY MATRIX of one card: a cell per worker, a search, the legend (a filter), the problems. */
function Matrix(q: { k: Card; counts: Card["counts"]; p: Props; chats: ReadonlyMap<string, Chat> }) {
  const p = q.p;
  const gridOpen = () => !flag(`grid:${q.k.id}`);
  const [filter, setFilter] = createSignal<CellState | null>(null);
  const [query, setQuery] = createSignal("");
  const cells = createMemo(() => q.k.members.filter((c) => (!filter() || c.state === filter()) && matches(c, query()))
    .map((c) => ({ id: c.id, get state() { return RUN_STATE[c.state]; }, about: () => aboutChat(c, q.chats) })));
  const title = () => `${lexicon.sections.activityMatrix} · ${q.k.label || wording.sidebar.orchestra.orphans}`;
  return (
    <div class="oc-frame">
      <div class="oc-mhd">
        <button class="oc-sq" aria-expanded={gridOpen()} aria-label={title()} title={wording.sidebar.orchestra.gridFold} onClick={() => setFlag(`grid:${q.k.id}`, gridOpen())}><FoldIcon open={gridOpen()} /><span>{lexicon.sections.activityMatrix}</span></button>
        <Show when={gridOpen() && q.k.members.length > 12}>
          <input class="ui-field oc-find" type="search" placeholder={wording.sidebar.orchestra.find} title={wording.sidebar.orchestra.find} aria-label={wording.sidebar.orchestra.find} value={query()} onInput={(e) => setQuery(e.currentTarget.value)} />
        </Show>
      </div>
      <Show when={q.k.members.length} fallback={<div class="micro oc-none">{wording.sidebar.orchestra.empty}</div>}>
        <Reveal when={gridOpen()}>
          <Show when={cells().length} fallback={<div class="micro oc-none" role="status">{wording.common.nothingMatches}</div>}><CellGrid cells={cells()} total={q.k.members.length} label={title()} selected={p.selectedPane} tip={p.tip} onSelect={p.onSelectPane}
                    onMenu={(e, id) => { const c = q.chats.get(id); if (c) p.onPaneMenu(e, c.pane); }} /></Show>
        </Reveal>
        <Legend hint={wording.sidebar.orchestra.legendHint} picked={filter()} onPick={setFilter}
                items={STATES.map((s) => ({ key: s, state: RUN_STATE[s], count: q.counts[s], word: chatState(s) }))} />
        <ProblemList items={q.k.problems} chats={q.chats} tip={p.tip} selected={p.selectedPane} onSelect={p.onSelectPane} keyFor={`card:${q.k.id}`} />
      </Show>
    </div>
  );
}

/** What asks for the user first. */
const STATES: CellState[] = ["input", "failed", "run", "idle", "unknown"];

/** Chats that wait for the user or failed: the first five, the rest behind + N MORE. */
function ProblemList(q: { tip: RunTip; items: Chat[]; chats: ReadonlyMap<string, Chat>; selected: string | null; onSelect: (id: string) => void; keyFor: string }) {
  const all = () => flag(`more:${q.keyFor}`);
  const shown = () => (all() ? q.items : q.items.slice(0, 5));
  return (
    <Show when={q.items.length}>
      <div class={`oc-probs ${all() ? "all" : ""}`}>
        <Rows each={shown()}>{(c) => {
          const about = () => aboutChat(c(), q.chats);
          return (
            <button class={`oc-prob ui-row ${c().id === q.selected ? "sel" : ""}`} aria-label={spoken(about())} {...q.tip.handlers(about)} onClick={() => q.onSelect(c().id)}>
              <RunMark state={RUN_STATE[c().state]} />
              <span class="nm">{shortPath(c())}</span>
              <Show when={plates()}><span class="oc-tag" classList={{ failed: c().state === "failed" }} aria-hidden="true">{chatState(c().state)}</span></Show>
            </button>
          );
        }}</Rows>
        <Show when={q.items.length > 5}>
          <button class="oc-more" onClick={() => setFlag(`more:${q.keyFor}`, !all())}>{all() ? wording.sidebar.orchestra.less : wording.sidebar.orchestra.more(q.items.length - 5)}</button>
        </Show>
      </div>
    </Show>
  );
}
