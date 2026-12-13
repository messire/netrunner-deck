import { For, Show, createSignal } from "solid-js";
import type { Update, UplinkCommit } from "../api";
import type { Source } from "../sources";
import ServerSections, { SourceTag } from "./ServerSections";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { Button, IconButton } from "../ui";

/**
 * UPLINK: what each `git pull` brought into which checkout — PR numbers
 * with links, titles, authors — for the server picked on the deck tab
 * (one section per server under ALL).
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
  const isNew = (u: Update) => !u.seen || !!p.fresh?.has(u.id);
  const total = () => p.sources.reduce((n, s) => n + (s.data ?? []).length, 0);
  return (
    <section class="archive uplink">
      <div class="arc-head">
        <span class="plate">{lexicon.sections.uplink}</span>
        <SourceTag sources={p.sources} />
        <span class="micro">{wording.uplink.summary(total())}</span>
        <input class="arc-q" placeholder="filter: repo, branch, #PR, words from a title…" value={query()} onInput={(e) => setQuery(e.currentTarget.value)} />
        <span class="sp" />
        <Show when={p.error}>{(m) => <span class="micro toast">✕ {m()}</span>}</Show>
        <Button onClick={p.onRefresh} icon="↻">REFRESH</Button>
      </div>
      <div class="ac-head upc">
        <span>PR / SHA</span><span>DESCRIPTION</span><span>AUTHOR</span><span class="r">DATE</span><span />
      </div>
      <ServerSections view="uplink" sources={p.sources} count={(s) => (s.data ?? []).length}>{(src) => (
      <Show when={matching(src.data ?? []).length} fallback={<div class="arc-empty">{query() ? wording.common.nothingMatches : wording.uplink.none}</div>}>
        <For each={matching(src.data ?? [])}>{(u) => (
          <div class={`upl ${isNew(u) ? "fresh" : ""}`}>
            {/* A pull: the repository frame of the session tree; branch on a worktree tab, the range on its own. */}
            <div class="rp-hd hrp upd-hd">
              <i class="rp-ac tl" /><i class="rp-ac br" /><i class="rp-dash t" /><i class="rp-dash b" />
              <span class="hrp-tx">
                <span class="upd-t">
                  <span class="nm" title={u.repo}>{u.repo}</span>
                  <span class="wt-tab upd-br" title={u.branch}><span class="nm">{u.branch}</span></span>
                  <Show when={isNew(u)}><span class="upd-new" title="not seen yet">NEW</span></Show>
                </span>
                <span class="hrp-path" title={u.path}>{u.path}</span>
              </span>
              <span class="upd-range" title={`${u.from} → ${u.to}`}><span class="f">{u.from}</span><i>→</i><span class="t">{u.to}</span></span>
              <span class="ac-cnt" title="commits">{u.commits.length}</span>
              <span class="ac-when">{when(u.at_ms)}</span>
              <IconButton variant="danger" label="forget this entry" onClick={() => p.onRemove(u.id)} title="forget this entry">✕</IconButton>
            </div>
            <div class="upd-list">
              <Show when={u.commits.length} fallback={<div class="hnone">already up to date — nothing came in</div>}>
                <For each={u.commits}>{(c) => <CommitRow c={c} />}</For>
              </Show>
            </div>
          </div>
        )}</For>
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
    <div class="ss as upc">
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
