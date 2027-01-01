import { For, Show, createMemo, type JSX } from "solid-js";
import type { HarnessItem, HarnessRepo } from "../api";
import { equipment, kindLabel, untagged, type KindGroup } from "../harness";
import { wording } from "../lexicon/copy";
import { Badge, Button, FoldIcon, Icon, Tag } from "../ui";

export const kb = (n: number) => (n < 1024 ? `${n} B` : `${(n / 1024).toFixed(n < 10240 ? 1 : 0)} KB`);
export const when = (ms: number) => (ms ? new Date(ms).toLocaleString([], { day: "2-digit", month: "2-digit", hour: "2-digit", minute: "2-digit" }) : "");

/**
 * One area of LOADOUT with what it is equipped with (#240): its plate in the middle, over it what the agent
 * is told and how it is set up, under it what it can do. A kind without files is not drawn. The line from a
 * group to the plate says one thing: these files are the area's.
 */
export default function Equipment(p: {
  /** The area as it is shown (searched, narrowed to the chosen tags). */
  area: HarnessRepo;
  /** The whole area: what CLASSIFY takes. */
  full: HarnessRepo;
  node: string;
  /** One of several areas a search found: the plate is a line, and it comes first. */
  hit: boolean;
  /** Names this area among the boards of a search. */
  id: string;
  isOpen: (kind: string) => boolean;
  onFold: (kind: string) => void;
  isPicked: (it: HarnessItem) => boolean;
  onPick: (it: HarnessItem) => void;
  tags: ReadonlySet<string>;
  onTag: (tag: string) => void;
  onMenu?: (e: MouseEvent, it?: HarnessItem) => void;
  classifying: boolean;
  /** Absent: this node's files cannot be tagged from here. */
  onClassify?: () => void;
  /** The group it stands in, to change it; a personal one has none. */
  group?: JSX.Element;
}) {
  // The same files again (a node answered, a group changed) draw nothing again.
  const files = createMemo(() => p.area.items);
  const sets = createMemo(() => equipment(files()));
  const menu = (e: MouseEvent, it?: HarnessItem) => { if (!p.onMenu) return; e.preventDefault(); e.stopPropagation(); p.onMenu(e, it); };
  const Kind = (q: { g: KindGroup }) => {
    const open = () => p.isOpen(q.g.kind);
    return (
      <section class="eq-kind" data-kind={q.g.kind}>
        <button type="button" class="lo-hd" aria-expanded={open()} onClick={() => p.onFold(q.g.kind)}>
          <span class="nm">{kindLabel(q.g.kind)}</span><span class="lo-n">{q.g.items.length}</span><FoldIcon open={open()} />
        </button>
        <Show when={open()}><div class="eq-items"><For each={q.g.items}>{(it) => <Item it={it} />}</For></div></Show>
      </section>
    );
  };
  // The name is the button, as large as the row; the tags stand over it, so each is aimed at by itself.
  const Item = (q: { it: HarnessItem }) => (
    <div class="hf ui-row" classList={{ sel: p.isPicked(q.it), "has-about": !!q.it.description }} data-path={q.it.path}
      title={`${q.it.name}${q.it.description ? ` — ${q.it.description}` : ""}\n${q.it.path}`} onContextMenu={(e) => menu(e, q.it)}>
      <button type="button" class="hf-open" aria-current={p.isPicked(q.it) ? "true" : undefined} onClick={() => p.onPick(q.it)}>{q.it.name}</button>
      <Show when={q.it.local}><Badge size="compact">LOCAL</Badge></Show>
      <Show when={q.it.tags.length}><span class="hf-tags"><For each={q.it.tags}>{(t) => <Tag selected={p.tags.has(t)} title={`#${t}`} onClick={() => p.onTag(t)}>#{t}</Tag>}</For></span></Show>
      <Show when={q.it.description}>{(d) => <span class="hdesc">{d()}</span>}</Show>
      <span class="hf-when">{when(q.it.mtime_ms)}</span>
      <span class="hf-size">{kb(q.it.size)}</span>
    </div>
  );
  const Half = (q: { columns: KindGroup[][]; stacked: boolean; at: "over" | "under" }) => (
    <Show when={q.columns.length}>
      <div class={`eq-half is-${q.at}`} classList={{ "is-stacked": q.stacked, "is-pair": !q.stacked && q.columns.length > 1 }}>
        <For each={q.columns}>{(c) => <div class="eq-col"><For each={c}>{(g) => <Kind g={g} />}</For></div>}</For>
      </div>
    </Show>
  );
  const Plate = () => (
      <div class="eq-plate" classList={{ "ui-region": !p.hit, "ui-row": p.hit, personal: p.area.personal }} title={`${p.area.name}\n${p.area.root}`} onContextMenu={(e) => { if (p.area.personal) menu(e); }}>
        <Icon name="nav.loadout" size={24} />
        <span class="eq-who"><span class="eq-t"><b class="nm">{p.area.name}</b><Badge size="compact">{p.node}</Badge></span><span class="eq-path">{p.area.root}</span></span>
        <Show when={!p.area.exists}><Badge tone="warning">CHECKOUT MISSING</Badge></Show>
        <span class="eq-do">
          <Show when={p.onClassify && untagged(p.full.items)}>{(n) => (
            <Button size="compact" disabled={p.classifying} onClick={() => p.onClassify?.()} title={wording.loadout.classifyHint(n())}>{p.classifying ? "CLASSIFYING…" : `CLASSIFY ${n()}`}</Button>
          )}</Show>
          {p.group}
        </span>
        <span class="lo-n" title="files">{p.area.exists ? p.area.items.length : "—"}</span>
      </div>
  );
  return (
    <section class="eq" classList={{ "is-hit": p.hit }} data-area={p.id} aria-label={`${p.area.name} · ${p.node}`}>
      <Show when={p.hit}><Plate /></Show>
      <Half {...sets().setup} at="over" />
      <Show when={!p.hit}><Plate /></Show>
      <Half {...sets().skills} at="under" />
      <Show when={!p.area.items.length}><p class="hnone">no Claude Code configuration here</p></Show>
    </section>
  );
}
