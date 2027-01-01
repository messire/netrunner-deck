import { For, Show, createMemo, createSignal } from "solid-js";
import Reveal from "./Reveal";
import PromptBox from "./PromptBox";
import type { ArchiveEntry, RepoGroup } from "../api";
import type { Source } from "../sources";
import ServerSections, { SourceTag } from "./ServerSections";
import { describe, resumable, sessionNames, shortId, when } from "../archive";
import { buildArchiveTree, deletePlan, groupRepos, groupShownHere, hiddenGroups, moveRepo, storedHiddenGroups, toggleHiddenGroup, type RepoNode, type WorktreeNode } from "../archive-tree";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { Button, IconButton, Notice, createArmed, RegionTitle, FoldIcon, Icon, StateIcon } from "../ui";

/**
 * ARCHIVE — cold storage as a tree, like the Sessions tree: repository ›
 * worktree › session. Every Claude session on the picked server's machine
 * that is not open on that server (one section per server under ALL). Sessions: RESTORE / DELETE / WRITE. A worktree row deletes all
 * its sessions and, for a linked worktree, the checkout; a repository row
 * deletes every worktree under it (the repository's own checkout stays).
 * Where the filter hides some of a row's sessions, the row deletes the ones
 * shown and no checkout, and its button says so.
 * Repositories can be sorted into user groups (drag a repo onto a group
 * header, or use its MOVE menu); a group folds on its head.
 * Each level stands one step (16px) in from what holds it, at the left alone: the arrow is before the name, the guides
 * end at the last child (`.arc-kids`, `.arc-node`), the columns at the right are common to all levels.
 * One line a row: a run that is clicked, or whose description is pressed from the keyboard, is the chosen one and shows
 * its whole description and its path. Where the window is narrow the second actions are signs with names (archives.css).
 * Destructive buttons arm on the first click and fire on the second (3 s).
 */
const OPEN_KEY = "deck.archive.open";
function loadOpen(): Record<string, boolean> {
  try { return JSON.parse(localStorage.getItem(OPEN_KEY) ?? "{}"); } catch { return {}; }
}

export default function ArchiveView(p: {
  sources: Source<ArchiveEntry[]>[];
  /** `<server>|<entry id>` of the action in flight. */
  busy: string | null;
  error: string | null;
  onRestore: (server: string, id: string) => void;
  onDeleteMany: (server: string, plan: { id: string; removeWorktree: boolean }[]) => void;
  onSummarize: (server: string, id: string) => void;
  onRefresh: () => void;
  groups: RepoGroup[];
  onGroups: (groups: RepoGroup[]) => void;
}) {
  const [query, setQuery] = createSignal("");
  const [open, setOpen] = createSignal<Record<string, boolean>>(loadOpen());
  // Repos start open, worktrees closed; a search opens everything that matched.
  const isOpen = (id: string, kind: "repo" | "worktree") => (query() ? true : open()[id] ?? kind === "repo");
  const toggle = (id: string, kind: "repo" | "worktree") => {
    const next = { ...open(), [id]: !isOpen(id, kind) };
    setOpen(next);
    try { localStorage.setItem(OPEN_KEY, JSON.stringify(next)); } catch { /* per-viewer convenience only */ }
  };
  /** The chosen run, `<server>|<entry id>`: shown whole. */
  const [full, setFull] = createSignal<string | null>(null);
  const arming = createArmed<string>({ timeoutMs: 3000 });
  const armed = arming.armed;
  const arm = arming.press;
  const treeOf = (entries: ArchiveEntry[] | undefined) => buildArchiveTree(entries ?? [], query());
  const trees = createMemo(() => p.sources.map((s) => treeOf(s.data)));
  // Two servers may hold the same repository: under ALL its fold state is per server.
  const keyOf = (server: string, id: string) => (p.sources.length > 1 ? `${server}:${id}` : id);
  const [dragging, setDragging] = createSignal<string | null>(null); // repo key being dragged
  const [over, setOver] = createSignal<string | null>(null); // group id (or "main") under the pointer
  const dropOn = (groupId: string | null) => {
    const key = dragging();
    setDragging(null); setOver(null);
    if (key) p.onGroups(moveRepo(p.groups, key, groupId));
  };
  // In-app prompt (the browser's window.prompt is the OS dialog, off-style).
  const [ask, setAsk] = createSignal<{ title: string; value: string; ok: (v: string) => void } | null>(null);
  const newGroup = () => setAsk({ title: "NEW GROUP", value: "", ok: (name) => p.onGroups([...p.groups, { id: `g${Date.now().toString(36)}`, name, repos: [], hidden: false }]) });
  const renameGroup = (g: RepoGroup) => setAsk({ title: `RENAME ${g.name.toUpperCase()}`, value: g.name, ok: (name) => { if (name !== g.name) p.onGroups(p.groups.map((x) => (x.id === g.id ? { ...x, name } : x))); } });
  // This tab's own hidden groups (HARNESS keeps its own).
  const [hidOwn, setHidOwn] = createSignal(storedHiddenGroups("archive"));
  const hiddenSet = () => hiddenGroups(hidOwn(), p.groups);
  const toggleHidden = (g: RepoGroup) => setHidOwn(toggleHiddenGroup("archive", hiddenSet(), g.id));
  const removeGroup = (g: RepoGroup) => p.onGroups(p.groups.filter((x) => x.id !== g.id)); // its repos fall back to main
  const total = () => p.sources.reduce((n, s) => n + (s.data ?? []).length, 0);
  const shown = () => trees().reduce((n, t) => n + t.reduce((m, r) => m + r.sessions, 0), 0);
  const repoCount = () => trees().reduce((n, t) => n + t.length, 0);
  const busy = () => p.busy !== null;
  // A repository's own checkout, shown under its name (none when only linked worktrees were seen).
  const repoPath = (r: RepoNode) => r.worktrees.find((w) => w.root)?.path ?? "";

  /** What an armed DELETE was pressed for: another filter or list makes it another one, to be pressed again. */
  const scope = (at: string, n: RepoNode | WorktreeNode, shown: number) => `${at}:${n.id}:${shown}:${n.hidden}`;

  const Danger = (q: { k: string; label: string; size?: "compact"; title?: string; onFire: () => void }) => (
    <Button class="ac-b" icon={<Icon name="action.remove" />} aria-label={armed() === q.k ? `${lexicon.verbs.confirm}: ${q.label}` : q.label} variant="danger" size={q.size} confirm={<>{lexicon.verbs.confirm}<span class="what">: {q.label}</span></>} armed={armed() === q.k} disabled={busy()} title={q.title ?? q.label} onClick={(e) => { e.stopPropagation(); arm(q.k, q.onFire); }}>{q.label}</Button>
  );

  /** Before the name: the arrow, its button as high as the row's controls. What a row cuts short is in its tip too. */
  const Fold = (q: { id: string; kind: "repo" | "worktree"; name: string; path: string }) => (
    <button type="button" class="arc-fold" aria-expanded={isOpen(q.id, q.kind)} aria-label={q.name} title={[isOpen(q.id, q.kind) ? "collapse" : "expand", q.name, q.path].filter(Boolean).join("\n")} onClick={(e) => { e.stopPropagation(); toggle(q.id, q.kind); }}><FoldIcon open={isOpen(q.id, q.kind)} /></button>
  );

  const SessionRow = (q: { e: ArchiveEntry; src: string }) => {
    const d = describe(q.e);
    const key = `${q.src}|${q.e.id}`;
    const own = () => p.busy === key;
    const isFull = () => full() === key;
    const open = () => setFull(isFull() ? null : key);
    const write = () => (q.e.summary_state === "ready" ? "REWRITE" : "WRITE");
    return (
      // A run: a leaf, its mark where the others have their arrow, then the archive's column grid.
      <div class="arc-node">
        <div class="ss as ui-row" classList={{ sel: isFull(), "is-full": isFull(), back: q.e.status === "restored" }} onClick={open}>
          <i class="arc-leaf" aria-hidden="true" />
          <span class="ac-id" title={q.e.id}>{shortId(q.e)}</span>
          <span class={`ac-name ${sessionNames(q.e) ? "" : "none"}`} title={sessionNames(q.e) || undefined}>{sessionNames(q.e) || wording.archives.unnamed}</span>
          <button type="button" class={`desc ac-more ${d.state}`} aria-expanded={isFull()} title={isFull() ? undefined : `${d.text}\n${q.e.cwd}`} onClick={(e) => { e.stopPropagation(); open(); }}>
            <span class="ac-text"><Show when={d.mark}>{(m) => <><StateIcon state={m()} /> </>}</Show>{d.text}</span><Show when={isFull()}><span class="ac-where">{q.e.cwd}</span></Show>
          </button>
          <span class="ac-cnt" title="resumable / panes">{resumable(q.e)}<span class="m">/{q.e.sessions.length}</span></span>
          <span class="ac-when">{when(q.e.last_active_ms)}</span>
          {(() => { const st = () => (q.e.status === "restored" ? wording.archives.restored(q.e.restored_workspace_id) : wording.archives.archived); return <span class={`ac-stat ${q.e.status}`} title={st()}>{st()}</span>; })()}
          <span class="ac-acts" onClick={(e) => e.stopPropagation()}>
            <Button variant="success" size="compact" disabled={busy()} onClick={() => p.onRestore(q.src, q.e.id)} title={resumable(q.e) ? `workspace + claude --resume ×${resumable(q.e)}` : "reopen the folder only"}>{own() ? "…" : lexicon.actions.run.restore}</Button>
            <Danger size="compact" k={`s:${q.src}:${q.e.id}`} label={lexicon.actions.run.delete} title={wording.archives.deleteRunHint} onFire={() => p.onDeleteMany(q.src, [{ id: q.e.id, removeWorktree: false }])} />
            <Show when={q.e.summary_state !== "pending"}>
              <Button class="ac-b" icon={<Icon name="action.edit" />} aria-label={write()} size="compact" disabled={busy()} onClick={() => p.onSummarize(q.src, q.e.id)} title={`${write()}: shadow claude -p writes a 1–2 sentence description`}>{write()}</Button>
            </Show>
          </span>
        </div>
      </div>
    );
  };

  const WorktreeRow = (q: { r: RepoNode; w: WorktreeNode; src: string }) => {
    const k = () => keyOf(q.src, q.w.id);
    return (
    <div class="arc-node">
      {/* A worktree: its tab, where it lies, a rule, then the archive's columns. */}
      <div class="awt ui-row" onClick={() => toggle(k(), "worktree")}>
        <Fold id={k()} kind="worktree" name={q.w.name} path={q.w.path} />
        <span class="awt-tab" title={q.w.linked ? `linked worktree\n${q.w.name}` : q.w.name}>
          <Icon name={q.w.linked ? "nav.branch" : "nav.folder"} />
          <span class="nm">{q.w.name}</span>
        </span>
        <span class="awt-path" title={q.w.path}>{q.w.path}</span>
        <span class="arc-line" />
        <span class="ac-cnt" title={lexicon.entities.run.words}>{q.w.sessions.length}</span>
        <span class="ac-when">{when(q.w.lastActive)}</span>
        <span class="ac-stat" />
        <span class="ac-acts" onClick={(e) => e.stopPropagation()}>
          <Danger size="compact" k={scope(`w:${q.src}`, q.w, q.w.sessions.length)} label={q.w.linked && !q.w.hidden ? "DELETE WORKTREE" : lexicon.actions.runs.delete}
                  title={q.w.hidden ? wording.archives.deleteShownHint(q.w.sessions.length, q.w.hidden) : q.w.linked ? wording.archives.deleteWorktreeHint(q.w.sessions.length, q.w.path) : wording.archives.deleteRunsHint(q.w.sessions.length)}
                  onFire={() => p.onDeleteMany(q.src, deletePlan(q.w))} />
        </span>
      </div>
      <Reveal when={isOpen(k(), "worktree")}>
        <div class="arc-kids"><For each={q.w.sessions}>{(s) => <SessionRow e={s.entry} src={q.src} />}</For></div>
      </Reveal>
    </div>
    );
  };

  return (
    <section class="archive">
      <Reveal as="window" when={ask()}>{(q) => <PromptBox title={q().title} value={q().value} placeholder="group name" ok={q().ok} onClose={() => setAsk(null)} />}</Reveal>
      <div class="arc-head">
        <RegionTitle>{lexicon.sections.archives}</RegionTitle>
        <SourceTag sources={p.sources} />
        <span class="micro">{wording.archives.summary(shown(), query() ? total() : null, repoCount())}</span>
        <input class="ui-field arc-q" placeholder="filter: repo, branch, words from the prompt…" value={query()} onInput={(e) => setQuery(e.currentTarget.value)} />
        <span class="sp" />
        <Button onClick={newGroup} title="a group of repositories; drag repos onto its header" icon="+">GROUP</Button>
        <Button onClick={p.onRefresh} icon={<Icon name="action.refresh" />}>{lexicon.verbs.refresh}</Button>
      </div>
      <Show when={p.error}>{(m) => <div class="arc-err" role="alert"><Notice tone="danger">{m()}</Notice></div>}</Show>
      <div class="ac-head arc">
        <span>ID</span><span>NAME</span><span>DESCRIPTION</span><span class="r">{wording.archives.columnRuns}</span><span class="r">LAST ACTIVE</span><span>STATUS</span><span class="r">ACTIONS</span>
      </div>
      <ServerSections view="archive" onRetry={p.onRefresh} sources={p.sources} count={(s) => (s.data ?? []).filter((e) => e.status === "closed").length}>{(src) => {
      const tree = createMemo(() => treeOf(src.data));
      const sections = createMemo(() => groupRepos(tree(), p.groups));
      return (
      <Show when={src.data} fallback={<div class="arc-empty">{wording.common.scanning}</div>}>
      <Show when={tree().length} fallback={<div class="arc-empty">{query() ? wording.common.nothingMatches : wording.archives.none}</div>}>
        <For each={sections()}>
          {(sec) => {
            const gid = () => sec.group?.id ?? "main";
            const hidden = () => !!sec.group && hiddenSet().has(sec.group.id);
            const dropZone = {
              onDragOver: (e: DragEvent) => { if (dragging()) { e.preventDefault(); setOver(gid()); } },
              onDragLeave: () => { if (over() === gid()) setOver(null); },
              onDrop: (e: DragEvent) => { e.preventDefault(); dropOn(sec.group?.id ?? null); },
            };
            return (
              <Show when={sec.group ? groupShownHere(sec.group, sec.repos.length) : sec.repos.length || p.groups.length}>
                {/* A group inside the screen: its name and a line, not a region's head; it folds (per tab), MAIN does not. */}
                <div class="agrp" classList={{ over: over() === gid(), hid: hidden() }} {...dropZone}>
                  <Show when={sec.group} fallback={<span class="agrp-t"><i class="arc-leaf" aria-hidden="true" /><span>MAIN</span></span>}>{(g) => (
                    <button type="button" class="agrp-t" aria-expanded={!hidden()} title={hidden() ? "hidden on this tab · click to show" : "click to hide on this tab"} onClick={() => toggleHidden(g())}>
                      <FoldIcon open={!hidden()} /><span>{g().name}</span></button>
                  )}</Show>
                  <span class="arc-line" />
                  <span class="agrp-m">{`${sec.repos.length} repo${sec.repos.length === 1 ? "" : "s"}${hidden() ? " · hidden" : ""}${dragging() ? " · drop here" : ""}`}</span>
                  <Show when={sec.group}>{(g) => <>
                    <Button size="compact" variant="quiet" title="rename" onClick={() => renameGroup(g())}>{lexicon.verbs.rename}</Button>
                    <IconButton variant="quiet" size="compact" label="remove the group" title="remove the group; its repos go back to MAIN" onClick={() => removeGroup(g())}><Icon name="action.remove" /></IconButton>
                  </>}</Show>
                </div>
                <Reveal when={!hidden()}>
                  <div class="arc-kids"><For each={sec.repos}>
                    {(r) => (
                      <div class="arc-node">
                        {/* Repository: the theme's card, its name, its path, then the archive's columns. */}
                        <div class={`arp ui-row is-card ${dragging() === r.id ? "drag" : ""}`} onClick={() => toggle(keyOf(src.id, r.id), "repo")}
                             draggable="true" onDragStart={(e) => { setDragging(r.id); e.dataTransfer?.setData("text/plain", r.id); }} onDragEnd={() => { setDragging(null); setOver(null); }}>
                          <Fold id={keyOf(src.id, r.id)} kind="repo" name={r.name} path={repoPath(r)} />
                          <span class="nm" title={r.name}>{r.name}</span>
                          <span class="awt-path" title={repoPath(r)}>{r.worktrees.length} worktree{r.worktrees.length === 1 ? "" : "s"}{repoPath(r) ? ` · ${repoPath(r)}` : ""}</span>
                          <span class="arc-line" />
                          <span class="ac-cnt" title={lexicon.entities.run.words}>{r.sessions}</span>
                          <span class="ac-when">{when(r.lastActive)}</span>
                          <span class="ac-stat" />
                          <span class="ac-acts" onClick={(e) => e.stopPropagation()}>
                            <select class="ui-field asel" title="move to a group" value={sec.group?.id ?? ""} onChange={(e) => p.onGroups(moveRepo(p.groups, r.id, e.currentTarget.value || null))}>
                              <option value="">MAIN</option>
                              <For each={p.groups}>{(g) => <option value={g.id}>{g.name.toUpperCase()}</option>}</For>
                            </select>
                            <Danger size="compact" k={scope(`r:${src.id}`, r, r.sessions)} label={r.hidden ? lexicon.actions.runs.delete : "DELETE REPO"} title={r.hidden ? wording.archives.deleteShownHint(r.sessions, r.hidden) : wording.archives.deleteRepoHint(r.name)} onFire={() => p.onDeleteMany(src.id, deletePlan(r))} />
                          </span>
                        </div>
                        <Reveal when={isOpen(keyOf(src.id, r.id), "repo")}>
                          <div class="arc-kids"><For each={r.worktrees}>{(w) => <WorktreeRow r={r} w={w} src={src.id} />}</For></div>
                        </Reveal>
                      </div>
                    )}
                  </For></div>
                </Reveal>
              </Show>
            );
          }}
        </For>
      </Show>
      </Show>
      );
      }}</ServerSections>
    </section>
  );
}
