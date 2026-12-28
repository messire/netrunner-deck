import { For, Show, createMemo, createSignal, onCleanup } from "solid-js";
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
import { Badge, RUN_MARK, RunMark, ServerSection } from "../ui";

/** How far what is shown of a node can be trusted: a short mark and the whole of it. */
export interface NodeNote { kind: NodeMark; text: string; title: string }
/** That mark beside a name. (Of one that is down OFFLINE says enough.) */
export const NodeBadge = (p: { mark?: NodeNote | null }) => <Show when={p.mark}>{(m) => <Badge size="compact" tone={m().kind === "syncing" ? "info" : "neutral"} title={m().title}>{m().text}</Badge>}</Show>;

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

interface Props {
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
            marks={<><Show when={sec().error}><Badge tone="warning">{lexicon.states.offline}</Badge></Show><NodeBadge mark={sec().mark} /></>} count={sec().tree?.panes.length ?? 0}>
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
      <div class="oc-hd" title={wording.sidebar.orchestra.header(mains().length)} onClick={() => setFlag(`fold:${q.sec.id}`, open())}>
        <i class="oc-pin" aria-hidden="true" />
        <span class="oc-t">MAIN</span>
        <span class="oc-n">{two(mains().length)}</span>
        <span class="oc-sp" />
        <Show when={attention() > 0}>
          <button class="oc-alarm" aria-expanded={listOpen()} title={wording.sidebar.orchestra.attention(attention())}
                  onClick={(e) => { e.stopPropagation(); setListOpen(!listOpen()); if (!open()) setFlag(`fold:${q.sec.id}`, false); }}>
            <i class="oc-warn" aria-hidden="true" /><b>{attention()}</b>
          </button>
        </Show>
        <button class="tg" aria-expanded={open()} title={open() ? "collapse" : "expand"} onClick={(e) => { e.stopPropagation(); setFlag(`fold:${q.sec.id}`, open()); }}><i class={open() ? "arr on" : "arr"} /></button>
      </div>
      <Reveal when={open()}>
        <div class="oc-body">
          <Reveal when={listOpen() && allProblems().length > 0}>
            <ProblemList items={allProblems()} chats={chats()} selected={p.selectedPane} onSelect={p.onSelectPane} keyFor={`srv:${q.sec.id}`} />
          </Reveal>
          <Show when={p.mainRetry && chats().has(p.mainRetry.pane) ? p.mainRetry : null}>{(r) => (
            <div class="oc-retry" role="alert">
              <span>{wording.sidebar.orchestra.mainFailed(r().name, r().error)}</span>
              <button class="oc-btn" onClick={() => p.onRetryMain?.()}>{wording.sidebar.orchestra.retryMain}</button>
            </div>
          )}</Show>
          <Rows each={cards()}>{(k) => <Reveal when={shown(k())}><CardRow k={k()} p={p} chats={chats()} /></Reveal>}</Rows>
          <Show when={!mains().length}>
            <div class="micro oc-none" title={wording.sidebar.orchestra.noMainsHint}>{wording.sidebar.orchestra.noMains} · {wording.sidebar.orchestra.noMainsHint}</div>
          </Show>
          <button class="tr-btn ses ss-new oc-new" title={wording.sidebar.orchestra.newMainHint} onClick={() => p.onNewMain(q.sec.id)}><span class="nl"><i class="cp" aria-hidden="true" />{wording.sidebar.orchestra.newMain}</span></button>
        </div>
      </Reveal>
      <div class="oc-sa" title={wording.sidebar.orchestra.standaloneHint} onClick={toggleSolo}>
        <span class="ln s" /><span>{wording.sidebar.orchestra.standalone}</span><span class="oc-n">{two(standalone().length)}</span><span class="ln" />
        <Show when={!soloOpen() && soloAlarm() > 0}>
          <span class="oc-alarm" title={`${lexicon.states.inputRequired} / ${lexicon.states.failed}: ${soloAlarm()}`}><i class="oc-warn" aria-hidden="true" /><b>{soloAlarm()}</b></span>
        </Show>
        <button class="tg" aria-expanded={soloOpen()} aria-label={wording.sidebar.orchestra.standalone} title={soloOpen() ? "collapse" : "expand"} onClick={(e) => { e.stopPropagation(); toggleSolo(); }}><i class={soloOpen() ? "arr on" : "arr"} /></button>
      </div>
      <Reveal when={soloOpen()}>
        <div>
          <Rows each={standalone()}>{(x) => (
            <Reveal when={p.mode === "all" || (x().card ? cardActive(x().card!) : chatActive(x().chat))}>
              <Show when={x().card} fallback={<ChatRow c={x().chat} p={p} />}>{(k) => <CardRow k={k()} p={p} chats={chats()} plain />}</Show>
            </Reveal>
          )}</Rows>
        </div>
      </Reveal>
      <button class="tr-btn ses ss-new" title={wording.sidebar.orchestra.newRunHint} onClick={() => p.onNewRun(q.sec.id)}><span class="nl"><i class="cp" aria-hidden="true" />{wording.sidebar.newRun}</span></button>
    </div>
  );
}

/** A standalone chat: the tree's session row (name, kind, status), no workers. */
function ChatRow(q: { c: Chat; p: Props }) {
  const kind = () => { const k = q.c.agent?.display_agent ?? q.c.agent?.agent ?? q.c.pane.agent ?? ""; return /claude/i.test(k) ? "CC" : k.slice(0, 2).toUpperCase(); };
  return (
    <div class="ss-line">
      <div class={`ss ${q.c.id === q.p.selectedPane ? "sel" : ""}`} title={[q.c.pane.cwd, chatState(q.c.state)].filter(Boolean).join(" · ")}
           onClick={() => q.p.onSelectPane(q.c.id)} onContextMenu={(e) => { e.preventDefault(); q.p.onPaneMenu(e, q.c.pane); }}>
        <span class="nm">{q.c.label}</span>
        <span class="kd">{kind()}</span>
      </div>
      <span class={`ss-st ${RUN_MARK[q.c.state] === "w" || RUN_MARK[q.c.state] === "b" ? RUN_MARK[q.c.state] : ""}`} title={chatState(q.c.state)} />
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
  const own = () => (q.k.chat ? RUN_MARK[q.k.chat.state] : "");
  return (
    <div class={`oc-card ${open() ? "open" : ""} ${q.plain ? "plain" : ""} ${sel() ? "sel" : ""}`}>
      <div class="ss-line">
        <div class={`ss oc-row ${sel() ? "sel" : ""}`} onContextMenu={(e) => { if (q.k.chat) { e.preventDefault(); p.onPaneMenu(e, q.k.chat.pane); } }}>
          <button class="tg oc-chev" aria-expanded={open()} title={open() ? wording.sidebar.orchestra.collapse : wording.sidebar.orchestra.expand} onClick={toggle}><i class={open() ? "arr on" : "arr"} /></button>
          <button class="nm oc-name" title={q.k.chat ? wording.sidebar.orchestra.cardHint(name()) : wording.sidebar.orchestra.orphansHint}
                  aria-current={sel() ? "true" : undefined}
                  onClick={(e) => { if (q.k.chat) p.onSelectPane(q.k.chat.id); else toggle(e); }}>{name()}</button>
          <span class="oc-cnt" title={wording.sidebar.orchestra.progress(counts().run, counts().total)}>{counts().run}/{counts().total}</span>
          <Show when={alarm() > 0} fallback={<span class="oc-bang-sp" />}>
            <button class="oc-bang" title={wording.sidebar.orchestra.attention(alarm())} aria-expanded={problemsOnly() || open()}
                    onClick={(e) => { e.stopPropagation(); if (!open()) setProblemsOnly(!problemsOnly()); }}>!<b>{alarm()}</b></button>
          </Show>
        </div>
        <Show when={q.k.chat} fallback={<span class="ss-st oc-nost" aria-hidden="true" />}>
          <span class={`ss-st ${own() === "w" || own() === "b" ? own() : ""}`} title={chatState(q.k.chat!.state)} />
        </Show>
      </div>
      <Reveal when={open()}>
        <Matrix k={q.k} counts={counts()} p={p} chats={q.chats} />
      </Reveal>
      <Reveal when={!open() && problemsOnly() && alarm() > 0}>
        <div class="oc-frame"><ProblemList items={q.k.problems} chats={q.chats} selected={p.selectedPane} onSelect={p.onSelectPane} keyFor={`card:${q.k.id}`} /></div>
      </Reveal>
    </div>
  );
}

/** ACTIVITY MATRIX of one card: a cell per worker, the legend (a filter), a search, the problems. */
function Matrix(q: { k: Card; counts: Card["counts"]; p: Props; chats: ReadonlyMap<string, Chat> }) {
  const p = q.p;
  const gridOpen = () => !flag(`grid:${q.k.id}`);
  const [filter, setFilter] = createSignal<CellState | null>(null);
  const [query, setQuery] = createSignal("");
  const [peek, setPeek] = createSignal<Chat | null>(null);
  const [at, setAt] = createSignal(0);
  const cells = createMemo(() => q.k.members.filter((c) => (!filter() || c.state === filter()) && matches(c, query())));
  const describe = (c: Chat) => {
    const w = whereOf(c);
    return wording.sidebar.orchestra.cell(c.label, chatState(c.state), chainOf(q.chats, c).join(" › "), [w.repo, w.branch].filter(Boolean).join(" / ")) + (c.pane.cwd ? ` · ${c.pane.cwd}` : "");
  };
  let grid: HTMLDivElement | undefined;
  const columns = () => {
    if (!grid) return 1;
    const cols = getComputedStyle(grid).gridTemplateColumns.split(" ").filter(Boolean).length;
    return Math.max(1, cols);
  };
  const focusCell = (i: number) => {
    const n = cells().length;
    if (!n) return;
    const j = Math.max(0, Math.min(n - 1, i));
    setAt(j);
    const el = grid?.children[j] as HTMLElement | undefined;
    el?.focus();
  };
  const onKey = (e: KeyboardEvent) => {
    const i = Math.min(at(), cells().length - 1);
    const step: Record<string, number> = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: columns(), ArrowUp: -columns() };
    if (e.key in step) { e.preventDefault(); focusCell(i + step[e.key]); }
    else if (e.key === "Home") { e.preventDefault(); focusCell(0); }
    else if (e.key === "End") { e.preventDefault(); focusCell(cells().length - 1); }
    else if (e.key === "Enter" || e.key === " ") { e.preventDefault(); const c = cells()[i]; if (c) p.onSelectPane(c.id); }
  };
  const legend: { s: CellState; key: "run" | "idle" | "input" | "failed" | "unknown" }[] = [
    { s: "run", key: "run" }, { s: "idle", key: "idle" }, { s: "input", key: "input" }, { s: "failed", key: "failed" }, { s: "unknown", key: "unknown" },
  ];
  onCleanup(() => setPeek(null));
  return (
    <div class="oc-frame">
      <div class="oc-mhd">
        <button class="oc-sq" aria-expanded={gridOpen()} title={wording.sidebar.orchestra.gridFold} onClick={() => setFlag(`grid:${q.k.id}`, gridOpen())}>{gridOpen() ? "−" : "+"}</button>
        <span>{lexicon.sections.activityMatrix}</span>
      </div>
      <Show when={q.k.members.length} fallback={<div class="micro oc-none">{wording.sidebar.orchestra.empty}</div>}>
        <Reveal when={gridOpen()}>
          <div>
            <Show when={q.k.members.length > 12}>
              <input class="oc-find" type="search" placeholder={wording.sidebar.orchestra.find} aria-label={wording.sidebar.orchestra.find} value={query()} onInput={(e) => setQuery(e.currentTarget.value)} />
            </Show>
            <div class="oc-grid" role="grid" aria-label={`${lexicon.sections.activityMatrix} · ${q.k.label}`} ref={(el) => (grid = el)} onKeyDown={onKey}
                 onMouseLeave={() => setPeek(null)}>
              <Rows each={cells()}>{(c, i) => (
                <button role="gridcell" class={`oc-cell oc-mk ${RUN_MARK[c().state]} ${c().id === p.selectedPane ? "cur" : ""}`}
                        tabIndex={i() === Math.min(at(), cells().length - 1) ? 0 : -1}
                        aria-label={describe(c())} aria-selected={c().id === p.selectedPane}
                        onMouseEnter={() => setPeek(c())} onFocus={() => { setAt(i()); setPeek(c()); }}
                        onClick={() => { setAt(i()); p.onSelectPane(c().id); }}
                        onContextMenu={(e) => { e.preventDefault(); p.onPaneMenu(e, c().pane); }} />
              )}</Rows>
            </div>
            <div class="oc-peek" aria-live="polite">{peek() ? describe(peek()!) : "\u00a0"}</div>
          </div>
        </Reveal>
        <div class="oc-lg" title={wording.sidebar.orchestra.legendHint}>
          <For each={legend.filter((l) => l.s !== "unknown" || q.counts.unknown > 0)}>{(l) => (
            <button class={`oc-lgi ${RUN_MARK[l.s]} ${filter() === l.s ? "on" : ""}`} aria-pressed={filter() === l.s}
                    onClick={() => setFilter(filter() === l.s ? null : l.s)}>
              <RunMark state={l.s} /><b>{q.counts[l.key]}</b> {chatState(l.s)}
            </button>
          )}</For>
        </div>
        <ProblemList items={q.k.problems} chats={q.chats} selected={p.selectedPane} onSelect={p.onSelectPane} keyFor={`card:${q.k.id}`} />
      </Show>
    </div>
  );
}

/** Chats that wait for the user or failed: the first five, the rest behind + N MORE. */
function ProblemList(q: { items: Chat[]; chats: ReadonlyMap<string, Chat>; selected: string | null; onSelect: (id: string) => void; keyFor: string }) {
  const all = () => flag(`more:${q.keyFor}`);
  const shown = () => (all() ? q.items : q.items.slice(0, 5));
  return (
    <Show when={q.items.length}>
      <div class={`oc-probs ${all() ? "all" : ""}`}>
        <Rows each={shown()}>{(c) => {
          const full = () => [...chainOf(q.chats, c()), shortPath(c())].join(" › ") + (c().pane.cwd ? ` · ${c().pane.cwd}` : "");
          return (
            <button class={`oc-prob ${c().state} ${c().id === q.selected ? "sel" : ""}`} title={full()} onClick={() => q.onSelect(c().id)}>
              <i class={`oc-pi ${c().state}`} aria-hidden="true" />
              <span class="nm">{shortPath(c())}</span>
              <span class={`oc-tag ${c().state}`}>{c().state === "failed" ? lexicon.states.failed : lexicon.states.inputRequired}</span>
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
