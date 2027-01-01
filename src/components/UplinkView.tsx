import { For, Show, createMemo, createSignal } from "solid-js";
import type { Update, UplinkCommit } from "../api";
import type { Source } from "../sources";
import ServerSections, { SourceTag } from "./ServerSections";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { entryKey, loadFolded, saveFolded, toggled, withAll, type Folded } from "../uplinkFold";
import { Button, FoldIcon, IconButton, Notice, RegionTitle, Icon } from "../ui";

/**
 * UPLINK: what each `git pull` brought into which checkout — PR numbers
 * with links, titles, authors — for the server picked on the deck tab
 * (one section per server under ALL). Each pull folds to its heading (src/uplinkFold.ts).
 */
interface Props {
  sources: Source<Update[]>[];
  /** Pulls that were unseen when the tab opened (it marks them seen at once): still shown as NEW here. */
  fresh?: ReadonlySet<string>;
  error: string | null; onRemove: (id: string) => void; onRefresh: () => void }

const when = (ms: number) => new Date(ms).toLocaleString([], { day: "2-digit", month: "2-digit", hour: "2-digit", minute: "2-digit" });

export default function UplinkView(p: Props) {
  const [query, setQuery] = createSignal("");
  const matching = (all: Update[]) => {
    const words = query().toLowerCase().split(/\s+/).filter(Boolean);
    if (!words.length) return all;
    return all.filter((u) => words.every((w) => `${u.repo} ${u.branch} ${u.path} ${u.commits.map((c) => `#${c.pr ?? ""} ${c.title} ${c.author}`).join(" ")}`.toLowerCase().includes(w)));
  };
  const [kept, setKept] = createSignal<Folded>(loadFolded());
  /** A search opens what it found. What is folded then is the search's own, and goes with it. */
  const [searched, setSearched] = createSignal<Folded | null>(null);
  const folded = () => searched() ?? kept();
  const setFolded = (next: Folded) => { if (searched()) setSearched(next); else { setKept(next); saveFolded(next); } };
  const search = (text: string) => { setQuery(text); setSearched(text.trim() ? new Set<string>() : null); };
  const turn = (e: MouseEvent, key: string) => {
    const on = (e.target as Element).closest("a,button");
    if ((on && !on.hasAttribute("aria-expanded")) || (!on && getSelection()?.type === "Range")) return;
    setFolded(toggled(folded(), key));
  };
  /** The entries on screen: what the filter leaves, without the nodes that are folded. */
  const [shut, setShut] = createSignal<Record<string, boolean>>({});
  const shown = createMemo(() => p.sources.filter((s) => !shut()[s.id]).flatMap((s) => matching(s.data ?? []).map((u) => entryKey(s.id, u.id))));
  const isNew = (u: Update) => !u.seen || !!p.fresh?.has(u.id);
  const total = () => p.sources.reduce((n, s) => n + (s.data ?? []).length, 0);
  return (
    <section class="archive uplink">
      <div class="arc-head">
        <RegionTitle>{lexicon.sections.uplink}</RegionTitle>
        <SourceTag sources={p.sources} />
        <span class="micro" title={wording.uplink.summary(total())}>{wording.uplink.summary(total())}</span>
        <input class="ui-field arc-q" placeholder="filter: repo, branch, #PR, words from a title…" value={query()} onInput={(e) => search(e.currentTarget.value)} />
        <span class="sp" />
        <Show when={shown().length}>
          <Button size="compact" variant="quiet" icon={<FoldIcon open={false} />} aria-disabled={shown().every((k) => folded().has(k)) || undefined} title={wording.uplink.foldHint} onClick={() => setFolded(withAll(folded(), shown(), true))}>{wording.uplink.fold}</Button>
          <Button size="compact" variant="quiet" icon={<FoldIcon open />} aria-disabled={!shown().some((k) => folded().has(k)) || undefined} title={wording.uplink.unfoldHint} onClick={() => setFolded(withAll(folded(), shown(), false))}>{wording.uplink.unfold}</Button>
        </Show>
        <Button onClick={p.onRefresh} icon={<Icon name="action.refresh" />}>{lexicon.verbs.refresh}</Button>
      </div>
      <Show when={p.error}>{(m) => <div class="arc-err" role="alert"><Notice tone="danger">{m()}</Notice></div>}</Show>
      <div class="ac-head upc">
        <span>PR / SHA</span><span>DESCRIPTION</span><span>AUTHOR</span><span class="r">DATE</span><span />
      </div>
      <ServerSections view="uplink" onFolds={setShut} onRetry={p.onRefresh} sources={p.sources} count={(s) => (s.data ?? []).length}>{(src) => (
      <Show when={matching(src.data ?? []).length} fallback={<div class="arc-empty">{query() ? wording.common.nothingMatches : wording.uplink.none}</div>}>
        <For each={matching(src.data ?? [])}>{(u) => {
          const key = entryKey(src.id, u.id), open = () => !folded().has(key);
          return (
          <div class={`upl ${isNew(u) ? "fresh" : ""}`}>
            {/* A pull, one line: the repository, its branch, where it lies, the range. The arrow and the name are its button; the line answers the pointer as they do. */}
            <div class="rp-hd upd-hd ui-row" onClick={(e) => turn(e, key)}>
              <button type="button" class="rn upd-tg" aria-expanded={open()} title={`${u.repo} · ${u.path}`}><FoldIcon open={open()} /><span class="nm">{u.repo}</span></button>
              <span class="wt-tab upd-br" title={u.branch}><span class="nm">{u.branch}</span></span>
              <Show when={isNew(u)}><span class="upd-new" title="not seen yet">NEW</span></Show>
              <span class="awt-path" title={u.path}>{u.path}</span>
              <span class="wt-line" />
              <span class="upd-range" title={`${u.from} → ${u.to}`}><span class="f">{u.from}</span><i><Icon name="action.right" /></i><span class="t">{u.to}</span></span>
              <span class="ac-cnt" title="commits">{u.commits.length}</span>
              <span class="ac-when">{when(u.at_ms)}</span>
              <IconButton variant="quiet" size="compact" label="forget this entry" onClick={() => p.onRemove(u.id)} title="forget this entry"><Icon name="action.remove" /></IconButton>
            </div>
            <Show when={open()}>
              <div class="upd-list">
                <Show when={u.commits.length} fallback={<div class="hnone">already up to date — nothing came in</div>}>
                  <For each={u.commits}>{(c) => <CommitRow c={c} />}</For>
                </Show>
              </div>
            </Show>
          </div>
          );
        }}</For>
      </Show>
      )}</ServerSections>
    </section>
  );
}

function CommitRow(p: { c: UplinkCommit }) {
  const c = p.c;
  const ref = () => (c.pr ? `#${c.pr}` : c.sha.slice(0, 7));
  return (
    // A commit: the archive's session row, on the PR / DESCRIPTION / AUTHOR / DATE grid.
    <div class="ss as upc ui-row">
      <span class="ac-id upc-ref">
        <Show when={c.url} fallback={<span title={c.sha}>{ref()}</span>}>{(u) => <a href={u()} title={u()}>{ref()}</a>}</Show>
      </span>
      <span class="desc">{c.title}</span>
      <span class="upc-author" title={c.author}>{c.author}</span>
      <span class="ac-when">{when(c.at_ms)}</span>
      <span />
    </div>
  );
}
