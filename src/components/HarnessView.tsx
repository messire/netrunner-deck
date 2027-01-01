import { For, Show, createEffect, createMemo, createResource, createSignal, on, onCleanup, onMount, untrack } from "solid-js";
import Reveal from "./Reveal";
import PromptBox from "./PromptBox";
import { md } from "../markdown";
import { api, type HarnessItem, type HarnessRepo, type RepoGroup } from "../api";
import { aboutOf, kindLabel, matchHarness, sectionHarness, splitFrontmatter, tagCounts, toggledTag } from "../harness";
import { hideInFile } from "../harness-mask";
import Equipment, { createFileTip, fileTipView, isCut, kb, when } from "./Equipment";
import { ChosenTags, TagFilter } from "./TagFilter";
import { groupShownHere, hiddenGroups, moveRepo, storedHiddenGroups, toggleHiddenGroup } from "../archive-tree";
import type { Source } from "../sources";
import ServerSections, { SourceTag } from "./ServerSections";
import HarnessSync, { type SyncMachine } from "./HarnessSync";
import CuratorView from "./CuratorView";
import CatalogView, { type CatalogMode, type CatalogPick } from "./CatalogView";
import { createCatalog } from "../catalogStore";
import { orch } from "../orchPart";
import type { RepoRef } from "../harness-sync";
import { lexicon, plural } from "../lexicon";
import { wording } from "../lexicon/copy";
import { Badge, Button, FoldIcon, Icon, IconButton, Notice, Outcome, Region, RegionTitle, Row, StateIcon, Tag, cursorAfter } from "../ui";

/**
 * HARNESS: Claude Code's configuration per repository — what the agent is
 * told (CLAUDE.md, rules), how it is set up (settings, MCP) and what it can
 * do (skills, agents, commands). Personal (`~/.claude`, applies everywhere)
 * is pinned first; the repositories are the archive's, in its groups.
 * It is the picked server's machine that is read (one section per server
 * under ALL). Left the areas, beside them the files of the chosen one (a
 * search or a tag shows every area that matches). A chosen file opens at the
 * right and is closed again; in a narrow window it stands in the list's place,
 * with a way back to the same row, scroll and filters (#260).
 */
interface Props {
  sources: Source<HarnessRepo[]>[];
  groups: RepoGroup[];
  onGroups: (groups: RepoGroup[]) => void;
  /** The last change of a group was not stored: it is taken back, and said. */
  groupError?: string | null;
  onRefresh: () => void;
  /** Right-click on PERSONAL or one of its items of `server` (COPY TO / MOVE TO another server). */
  onPersonalMenu?: (server: string, e: MouseEvent, item?: HarnessItem) => void;
  /** One server per connected machine: the sides SYNC can compare. */
  machines: SyncMachine[];
  /** SYNC wrote to the harness of these servers' machines. */
  onApplied?: (servers: string[]) => void;
  /** The shown nodes that may have a catalogue (#142). */
  nodes: { id: string; name: string }[];
  /** A role or a skill a task pointed at: it opens once. */
  asked?: CatalogPick | null;
  onAsked?: () => void;
  onTask: (node: string, id: string) => void;
  /** The repositories Deck knows on a server's machine. */
  reposOf: (server: string) => RepoRef[];
}

export default function HarnessView(p: Props) {
  // CATALOGUE (what is on a machine) or SYNC (two machines side by side), remembered.
  type Mode = "catalogue" | "sync" | "curator" | CatalogMode;
  const CATALOG: readonly CatalogMode[] = ["roles", "learned", "index"];
  const [wanted, setModeRaw] = createSignal<Mode>((() => { try { const m = localStorage.getItem("deck.harness.mode") as Mode; return m === "sync" || m === "curator" || CATALOG.includes(m as CatalogMode) ? m : "catalogue"; } catch { return "catalogue"; } })());
  // Roles, what was learned and the index (#142): offered where a node has them, or did not say.
  const cat = createCatalog({ nodes: () => p.nodes, ask: orch });
  const offered = createMemo(() => CATALOG.filter((m) => cat.offers(m)), undefined, { equals: (a, b) => a.join() === b.join() });
  const catalogMode = createMemo(() => offered().find((m) => m === wanted()) ?? null);
  const curated = createMemo(() => cat.offers("curator"));
  const mode = () => (wanted() === "sync" ? "sync" : wanted() === "curator" && curated() ? "curator" : catalogMode() ?? "catalogue");
  const [picked, setPicked] = createSignal<CatalogPick | null>(null);
  const pick = (x: CatalogPick | null) => { setPicked(x); if (x) setMode(x.mode); };
  createEffect(() => { const a = p.asked; if (a) untrack(() => { pick(a); p.onAsked?.(); }); });
  const setMode = (m: Mode) => { setModeRaw(m); try { localStorage.setItem("deck.harness.mode", m); } catch { /* per-viewer convenience */ } };
  const ModeToggle = () => (
    <div class="hs-mode ui-seg">
      <button class={mode() === "catalogue" ? "on" : ""} onClick={() => setMode("catalogue")} title={wording.loadout.catalogueHint}>{lexicon.sections.loadoutCatalogue}</button>
      <button class={mode() === "sync" ? "on" : ""} onClick={() => setMode("sync")} title={wording.loadout.syncHint}>{wording.loadout.sync}</button>
      <For each={offered()}>{(m) => <button class={mode() === m ? "on" : ""} data-mode={m} onClick={() => setMode(m)} title={wording.catalog.modeHints[m]}>{wording.catalog.modes[m]}</button>}</For>
      <Show when={curated()}><button class={mode() === "curator" ? "on" : ""} data-mode="curator" onClick={() => setMode("curator")} title={wording.curator.modeHint}>{wording.curator.mode}</button></Show>
    </div>
  );
  const [query, setQuery] = createSignal("");
  // Two servers have a PERSONAL each (and may share repositories): under ALL a fold is per server.
  const keyOf = (server: string, key: string) => (p.sources.length > 1 ? `${server}:${key}` : key);
  // The area in the middle; until one is picked, the first PERSONAL (or whatever comes first).
  const [areaKey, setAreaKey] = createSignal<string | null>(null);
  const filtering = () => !!query().trim() || tags().size > 0;
  const [current, setCurrentRaw] = createSignal<{ server: string; item: HarnessItem; area: string } | null>(null);
  // Reading: the file is open, beside the list or, in a narrow window, in its place.
  const [reading, setReading] = createSignal(false);
  let back: HTMLDivElement | undefined, paper: HTMLDivElement | undefined, board!: HTMLDivElement, split!: HTMLDivElement;
  const narrow = () => split.clientWidth < 1200;
  /** In a narrow window what changes the list shows the list. */
  const toList = () => { if (narrow()) setReading(false); };
  /** Where the list stood when a file took its place. */
  let stood = 0;
  const setCurrent = (server: string, item: HarnessItem, area: string) => {
    tip.hide();
    if (!reading()) stood = board.scrollTop;
    setCurrentRaw({ server, item, area }); setReading(true);
    if (paper) paper.scrollTop = 0;
    if (narrow()) back?.querySelector("button")?.focus();
  };
  const rowOf = (c: { item: HarnessItem; area: string }) => {
    const of = [...board.querySelectorAll<HTMLElement>(".eq")].find((x) => x.dataset.area === c.area);
    return [...of?.querySelectorAll<HTMLElement>(".hf") ?? []].find((x) => x.dataset.path === c.item.path) ?? of;
  };
  /** Closes the file: the focus goes to the row it was opened from (two nodes may have the same path), the list stands where it stood. */
  const goBack = () => {
    const c = current(), inPlace = narrow();
    setReading(false);
    if (!c) return;
    if (inPlace && !filtering()) setAreaKey(c.area);
    if (inPlace) board.scrollTop = stood;
    const row = rowOf(c);
    (row?.querySelector<HTMLElement>(".hf-open") ?? board.querySelector<HTMLElement>("button"))?.focus({ preventScroll: !!row });
    if (inPlace) row?.scrollIntoView({ block: "nearest" });
  };
  const item = () => current()?.item ?? null;
  const [ask, setAsk] = createSignal<{ title: string; value: string; ok: (v: string) => void } | null>(null);

  // The chosen tags (any-of); the filter stays complete, so one more can be added.
  const [tags, setTags] = createSignal<ReadonlySet<string>>(new Set<string>());
  const toggleTag = (t: string) => { setTags(toggledTag(tags(), t)); toList(); };
  const resetTags = () => setTags(new Set<string>());
  const all = () => p.sources.flatMap((s) => s.data ?? []);
  // One filter for the whole harness: counts across personal + every repository of every shown server.
  const allTags = createMemo(() => tagCounts(all().flatMap((r) => r.items)));
  const [text] = createResource(() => current() ?? null, (c) => api.harnessRead(c.server, c.item.path));
  /** Empty after a failure: reading a failed resource throws, and that would take the whole window down. */
  const got = () => (text.error ? "" : text() ?? "");
  const isMd = () => /\.md$/i.test(item()?.path ?? "");

  // CLASSIFY in flight per repo key; `deck://harness` ends it and triggers a rescan.
  const [classifying, setClassifying] = createSignal<Set<string>>(new Set());
  const [notice, setNotice] = createSignal<{ text: string; bad?: boolean } | null>(null);
  onMount(() => {
    let un: (() => void) | undefined;
    api.onHarness((e) => {
      setClassifying((s) => { const n = new Set(s); n.delete(e.key); return n; });
      setNotice(e.error ? { bad: true, text: `${e.key}: ${e.error}` } : { text: `${e.key}: ${e.written ?? 0} file${e.written === 1 ? "" : "s"} tagged` });
      p.onRefresh();
    }).then((u) => (un = u));
    onCleanup(() => un?.());
  });
  const classify = (server: string, r: HarnessRepo) => {
    setNotice(null);
    api.harnessClassify(server, r.key, r.items).then((started) => { if (started) setClassifying((s) => new Set(s).add(r.key)); }, (e) => setNotice({ bad: true, text: String(e) }));
  };

  // This tab's own hidden groups (ARCHIVE keeps its own).
  const [hidOwn, setHidOwn] = createSignal(storedHiddenGroups("harness"));
  const hidden = () => hiddenGroups(hidOwn(), p.groups);
  const toggleGroup = (id: string) => setHidOwn(toggleHiddenGroup("harness", hidden(), id));

  const newGroup = () => setAsk({ title: "NEW GROUP", value: "", ok: (name) => p.onGroups([...p.groups, { id: `g${Date.now().toString(36)}`, name, repos: [], hidden: false }]) });

  // Kind groups of an area fold on their own (open by default), per area.
  const [kindShut, setKindShut] = createSignal<Record<string, boolean>>({});
  /** What is folded of a search's finds lasts as long as the search: the next one hides nothing. */
  const [foundShut, setFoundShut] = createSignal<Record<string, boolean>>({});
  createEffect(on([query, tags], () => setFoundShut({}), { defer: true }));

  /** Every area on show: its server, the group it stands in, and its matching files. Groups hidden on this tab are out. */
  const layouts = createMemo(() => p.sources.map((src) => ({ src, ...sectionHarness(matchHarness(src.data ?? [], query(), tags()), p.groups) })));
  const layoutOf = (src: Source<HarnessRepo[]>) => layouts().find((l) => l.src.id === src.id);
  const areas = createMemo(() => layouts().flatMap((l) => [
    ...(l.personal ? [{ src: l.src, r: l.personal, group: null as RepoGroup | null }] : []),
    ...l.sections.filter((s) => !(s.group && hidden().has(s.group.id))).flatMap((s) => s.repos.map((r) => ({ src: l.src, r, group: s.group }))),
  ].map((a) => ({ ...a, key: keyOf(a.src.id, a.r.key) }))));
  const area = createMemo(() => areas().find((a) => a.key === areaKey()) ?? areas().find((a) => a.r.personal) ?? areas()[0]);
  /** The boards in the middle, by key, so a new answer redraws only what changed: the chosen area, or all that match. */
  const boards = createMemo(() => (filtering() ? areas().map((a) => a.key) : area() ? [area()!.key] : []), undefined, { equals: (a, b) => a.join("\n") === b.join("\n") });
  const showArea = (key: string) => {
    setAreaKey(key); toList();
    if (filtering()) [...board.querySelectorAll<HTMLElement>(".eq")].find((x) => x.dataset.area === key)?.scrollIntoView({ block: "start" });
    else board.scrollTop = 0;
  };
  const areaOf = (server: string, it: HarnessItem) => p.sources.find((s) => s.id === server)?.data?.find((r) => r.items.some((x) => x.path === it.path));
  /** Where the way back leads: the file's own area, with its node where there are several. */
  const backTo = () => { const c = current(), r = c && areaOf(c.server, c.item); return r ? `${r.name}${p.sources.length > 1 ? ` · ${nodeOf(c!.server)}` : ""}` : lexicon.sections.loadout; };
  const nodeOf = (server: string) => (p.sources.find((s) => s.id === server)?.name ?? "").toUpperCase();

  // A repository is put into a group from its plate, or dragged onto the group's name.
  const [dragging, setDragging] = createSignal<string | null>(null), [over, setOver] = createSignal<string | null>(null);
  const regroup = (repo: string, group: string | null) => { const next = moveRepo(p.groups, repo, group); if (next !== p.groups) p.onGroups(next); };
  const dragEnd = () => { setDragging(null); setOver(null); };

  const Area = (q: { r: HarnessRepo; src: Source<HarnessRepo[]> }) => {
    const key = () => keyOf(q.src.id, q.r.key);
    return (
      <Row class={`lo-area${q.r.personal ? " personal" : ""}`} selected={!filtering() && area()?.key === key()} name={<span class="lo-an">{q.r.name}</span>} meta={q.r.exists ? q.r.items.length : "—"} title={`${q.r.name}\n${q.r.root}${q.r.exists ? "" : "\nCHECKOUT MISSING"}`}
        mark={q.r.exists ? undefined : <span class="lo-miss"><StateIcon state="warning" /></span>} onClick={() => showArea(key())}
        onContextMenu={(e) => { if (q.r.personal && p.onPersonalMenu) { e.preventDefault(); p.onPersonalMenu(q.src.id, e); } }}
        draggable={!q.r.personal} onDragStart={(e) => { setDragging(q.r.key); e.dataTransfer?.setData("text/plain", q.r.key); }} onDragEnd={dragEnd} />
    );
  };
  const Section = (q: { group: RepoGroup | null; repos: HarnessRepo[]; src: Source<HarnessRepo[]> }) => {
    const id = () => `${q.src.id}|${q.group?.id ?? ""}`, hid = () => !!q.group && hidden().has(q.group.id);
    return (
      <div class="lo-group" classList={{ "is-over": over() === id() }} onDragOver={(e) => { if (dragging()) { e.preventDefault(); setOver(id()); } }} onDragLeave={() => { if (over() === id()) setOver(null); }}
        onDrop={(e) => { e.preventDefault(); const r = dragging(); dragEnd(); if (r && e.dataTransfer?.getData("text/plain") === r) regroup(r, q.group?.id ?? null); }}>
        <Show when={q.group} fallback={<div class="lo-hd"><span class="nm">MAIN</span><span class="lo-n" title={plural(q.repos.length, "repo")}>{q.repos.length}</span></div>}>{(g) => (
          <button type="button" class="lo-hd" aria-expanded={!hid()} onClick={() => toggleGroup(g().id)} title={`${g().name}\n${hid() ? "hidden on this tab · click to show" : "click to hide on this tab"}`}>
            <span class="nm">{g().name.toUpperCase()}</span><span class="lo-n" title={plural(q.repos.length, "repo")}>{q.repos.length}</span><FoldIcon open={!hid()} />
          </button>
        )}</Show>
        <Show when={!hid()}><For each={q.repos}>{(r) => <Area r={r} src={q.src} />}</For></Show>
      </div>
    );
  };

  const tip = createFileTip();
  /** Up and down go along the headings and the files in sight, right goes into the open file. */
  const onBoardKey = (e: KeyboardEvent) => {
    const stops = [...board.querySelectorAll<HTMLElement>("button.ui-region-t,.hf-open")], at = stops.indexOf(e.target as HTMLElement);
    if (at < 0 || e.ctrlKey || e.altKey || e.metaKey) return;
    if (e.key === "ArrowRight" && reading() && paper) { e.preventDefault(); paper.focus(); return; }
    const to = e.key === "Home" ? 0 : e.key === "End" ? stops.length - 1 : cursorAfter(e.key, at, stops.length, "clamp");
    if (to === null) return;
    e.preventDefault();
    const el = stops[to], row = el.closest<HTMLElement>(".hf");
    el.focus({ preventScroll: true });
    (row ?? el).scrollIntoView({ block: "nearest" });
    // Scrolling closes a tip: once it is over the row's own opens again.
    const it = row && areas().find((a) => a.key === row.closest<HTMLElement>(".eq")?.dataset.area)?.r.items.find((x) => x.path === row.dataset.path);
    if (it) requestAnimationFrame(() => { if (document.activeElement === el && isCut(row)) tip.show(it, row, true); });
  };

  const Board = (q: { of: string }) => {
    const a = createMemo<ReturnType<typeof areas>[number]>((was) => areas().find((x) => x.key === q.of) ?? was!);
    const full = () => a().src.data?.find((x) => x.key === a().r.key) ?? a().r;
    const shut = () => (filtering() ? foundShut() : kindShut()), fold = (k: string) => (filtering() ? setFoundShut : setKindShut)((s) => ({ ...s, [`${q.of}::${k}`]: !s[`${q.of}::${k}`] }));
    return (
      <Equipment tip={tip} area={a().r} full={full()} node={a().src.name.toUpperCase()} id={q.of} hit={filtering()}
        isOpen={(k) => !shut()[`${q.of}::${k}`]} onFold={fold}
        isPicked={(it) => current()?.server === a().src.id && item()?.path === it.path} onPick={(it) => setCurrent(a().src.id, it, q.of)}
        tags={tags()} onTag={toggleTag} onMenu={a().r.personal && p.onPersonalMenu ? (e, it) => p.onPersonalMenu!(a().src.id, e, it) : undefined}
        classifying={classifying().has(a().r.key)} onClassify={a().src.remote ? undefined : () => classify(a().src.id, full())}
        group={a().r.personal ? undefined : (
          <select class="ui-field asel" title="move to a group" aria-label="move to a group" onChange={(e) => regroup(a().r.key, e.currentTarget.value || null)}>
            <option value="" selected={!a().group}>MAIN</option>
            <For each={p.groups}>{(g) => <option value={g.id} selected={g.id === a().group?.id}>{g.name.toUpperCase()}</option>}</For>
          </select>
        )} />
    );
  };

  // List | file divider: dragged, remembered like the side panels' widths.
  const LIST_KEY = "deck.harness.listWidth";
  const [listWidth, setListWidth] = createSignal<number | null>((() => { try { return Number(localStorage.getItem(LIST_KEY)) || null; } catch { return null; } })());
  const clampList = (px: number) => Math.round(Math.max(380, Math.min(px, split.clientWidth - board.offsetLeft - 334)));
  const startSplitDrag = (e: PointerEvent) => {
    e.preventDefault();
    const left = board.getBoundingClientRect().left;
    const move = (ev: PointerEvent) => setListWidth(clampList(ev.clientX - left - 7));
    const up = () => {
      window.removeEventListener("pointermove", move); window.removeEventListener("pointerup", up);
      try { const w = listWidth(); if (w) localStorage.setItem(LIST_KEY, String(w)); } catch { /* storage unavailable */ }
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };
  const resetSplit = () => { setListWidth(null); try { localStorage.removeItem(LIST_KEY); } catch { /* storage unavailable */ } };
  // Hidden before anything is drawn from it (#251): the page never holds the file's own text.
  const doc = createMemo(() => { const text = hideInFile(item()?.path ?? "", got()); return isMd() ? splitFrontmatter(text) : { fields: [], body: text }; });
  /** What the heading over the file already says is not said again under it. */
  const fields = createMemo(() => doc().fields.filter((f) => !(f.value === item()?.name && f.key === "name") && !(f.key === "description" && f.value === (item() ? aboutOf(item()!) : ""))));
  const ext = (path: string) => /\.([A-Za-z0-9]+)$/.exec(path)?.[1].toUpperCase() ?? "FILE";

  return (
    <Show when={mode() === "catalogue"} fallback={
      <Show when={catalogMode()} fallback={<Show when={mode() === "curator"} fallback={<HarnessSync machines={p.machines} onApplied={p.onApplied} reposOf={p.reposOf} modeToggle={<ModeToggle />} />}><CuratorView cat={cat} modeToggle={<ModeToggle />} onRole={(node, id, version) => pick({ mode: "roles", node, id, version })} /></Show>}>
        {(m) => <CatalogView mode={m()} cat={cat} modeToggle={<ModeToggle />} picked={picked()} onPick={pick} onTask={p.onTask} />}
      </Show>}>
    <section class="archive harness">
      <Reveal as="window" when={ask()}>{(q) => <PromptBox title={q().title} value={q().value} placeholder="group name" ok={q().ok} onClose={() => setAsk(null)} />}</Reveal>
      <div class="arc-head ui-bar">
        <RegionTitle>{lexicon.sections.loadout}</RegionTitle>
        <ModeToggle />
        <SourceTag sources={p.sources} />
        <input class="ui-field arc-q" title={wording.loadout.about} placeholder="search: repo, name, kind, description…" value={query()} onInput={(e) => { setQuery(e.currentTarget.value); toList(); }} />
        <Show when={allTags().length || tags().size}><TagFilter tags={allTags()} chosen={tags()} onToggle={toggleTag} onReset={resetTags} /></Show>
        <span class="sp" />
        <Show when={p.sources.length === 1 && p.sources[0].error}>{(m) => <Outcome of={{ text: m(), bad: true }} />}</Show>
        <Show when={p.groupError}>{(m) => <Outcome of={{ text: m(), bad: true }} />}</Show>
        <Show when={notice()}>{(m) => <Outcome of={m()} />}</Show>
        <Button onClick={newGroup} title={wording.loadout.groupHint} icon={<Icon name="action.add" />}>GROUP</Button>
        <Button onClick={p.onRefresh} icon={<Icon name="action.refresh" />}>{wording.loadout.scan}</Button>
      </div>
      <ChosenTags tags={allTags()} chosen={tags()} onToggle={toggleTag} onReset={resetTags} />
      <div class="lo">
      <div class="lo-split" classList={{ "is-reading": reading() && !!item() }} ref={split} onKeyDown={(e) => { if (e.key === "Escape" && !e.defaultPrevented && reading() && item()) { e.preventDefault(); e.stopPropagation(); goBack(); } }} style={listWidth() ? { "--lo-board": `${listWidth()}px` } : undefined}>
        <nav class="lo-areas" aria-label={lexicon.sections.loadout}>
          <ServerSections view="harness" narrow sources={p.sources} count={(s) => (s.data ?? []).reduce((n, r) => n + r.items.length, 0)}>{(src) => (
            <Show when={src.data} fallback={<div class="arc-empty">{src.error ? <Notice tone="danger">{src.error}</Notice> : wording.common.scanning}</div>}>
              <Show when={layoutOf(src)?.personal}>{(r) => <Area r={r()} src={src} />}</Show>
              <For each={layoutOf(src)?.sections}>{(sec) => <Show when={sec.group ? groupShownHere(sec.group, sec.repos.length) : sec.repos.length}><Section group={sec.group} repos={sec.repos} src={src} /></Show>}</For>
            </Show>
          )}</ServerSections>
        </nav>
        <div class="lo-board" ref={board} onKeyDown={onBoardKey}>
          <For each={boards()}>{(key) => <Board of={key} />}</For>
          <Show when={!boards().length}><div class="arc-empty">{p.sources.some((s) => s.data) ? wording.common.nothingMatches : p.sources.some((s) => !s.error && !s.down) ? wording.common.scanning : ""}</div></Show>
        </div>
        <Show when={reading() && item()}>
          {(it) => (
            <>
              <div class="hgrip" title="drag to resize · double-click resets" onPointerDown={startSplitDrag} onDblClick={resetSplit} />
              <div class="lo-view">
                <div class="lo-back" ref={back}><Button size="compact" icon={<Icon name="action.left" />} onClick={goBack}>{backTo()}</Button></div>
                <Region label={it().name} title={kindLabel(it().kind)} meta={`${kb(it().size)} · ${when(it().mtime_ms)}`} actions={<IconButton class="lo-close" size="compact" variant="quiet" label={wording.loadout.closeFile} title={wording.loadout.closeFile} onClick={goBack}><Icon name="action.close" /></IconButton>}>
                <div class="hview" tabIndex={0} role="group" aria-label={it().name} ref={paper}>
                {/* Here everything is whole: the name, what it is, the path, the tags, each a filter as in the list. */}
                <div class="hvh">
                  <div class="hvh-t"><span class="nm">{it().name}</span><Badge>{ext(it().path)}</Badge><Show when={it().local}><Badge>LOCAL</Badge></Show></div>
                  <Show when={aboutOf(it())}>{(d) => <div class="hvh-d">{d()}</div>}</Show>
                  <div class="hvh-p">{it().path}</div>
                  <Show when={areaOf(current()!.server, it())}>{(r) => <div class="hvh-o">{r().name} · {nodeOf(current()!.server)}</div>}</Show>
                  <Show when={it().tags.length}><div class="hvh-tags"><For each={it().tags}>{(t) => <Tag selected={tags().has(t)} title={`show only #${t}`} onClick={() => toggleTag(t)}>#{t}</Tag>}</For></div></Show>
                </div>
                <Show when={!text.loading} fallback={<div class="chat-note">loading…</div>}>
                  <Show when={!text.error} fallback={<Notice tone="danger"><span role="alert">{String(text.error)}</span></Notice>}>
                    <Show when={fields().length}>
                      <dl class="hfm"><For each={fields()}>{(f) => <><dt>{f.key}</dt><dd>{f.value}</dd></>}</For></dl>
                    </Show>
                    <Show when={isMd()} fallback={<pre class="hraw">{doc().body}</pre>}>
                      <div class="mdtext hmd" innerHTML={md(doc().body)} />
                    </Show>
                  </Show>
                </Show>
                </div>
                </Region>
              </div>
            </>
          )}
        </Show>
      </div>
      </div>
      {fileTipView(tip)}
    </section>
    </Show>
  );
}
