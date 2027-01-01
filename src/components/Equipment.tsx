import { For, Show, createMemo, type JSX } from "solid-js";
import type { HarnessItem, HarnessRepo } from "../api";
import { aboutOf, byKind, kindLabel, untagged, type KindGroup } from "../harness";
import { wording } from "../lexicon/copy";
import { Badge, Button, Icon, RegionHead, createTip } from "../ui";

export const kb = (n: number) => (n < 1024 ? `${n} B` : `${(n / 1024).toFixed(n < 10240 ? 1 : 0)} KB`);
export const when = (ms: number) => (ms ? new Date(ms).toLocaleString([], { day: "2-digit", month: "2-digit", hour: "2-digit", minute: "2-digit" }) : "");

/** What a row had no room for: the whole name, what it is, its tags, its path. By the pointer and by the keyboard. */
export const createFileTip = () => createTip<HarnessItem>();
export type FileTip = ReturnType<typeof createFileTip>;
export const fileTipView = (tip: FileTip) => tip.view("bottom", (it) => (
  <div class="hf-tip">
    <b>{it.name}</b>
    <Show when={aboutOf(it)}>{(d) => <span>{d()}</span>}</Show>
    <Show when={it.tags.length}><span class="t">{it.tags.map((t) => `#${t}`).join(" ")}</span></Show>
    <code>{it.path}</code>
  </div>
));
/** Something of this row is cut or has given way. */
export const isCut = (row: HTMLElement) => [...row.querySelectorAll<HTMLElement>(".hf-open,.hdesc")].some((x) => !x.clientWidth || x.scrollWidth > x.clientWidth);

/**
 * One area of LOADOUT with its files (#260): one heading over everything, under it a group for each kind
 * that folds, in a group a line for each file. The name has the room first; what it is, its tags and the
 * date give way before it (loadout.css) and are read whole in the tip and in the file's own view.
 */
export default function Equipment(p: {
  /** The area as it is shown (searched, narrowed to the chosen tags). */
  area: HarnessRepo;
  /** The whole area: what CLASSIFY takes. */
  full: HarnessRepo;
  node: string;
  /** One of several areas a search found: its heading is a line. */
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
  tip: FileTip;
}) {
  // The same files again (a node answered, a group changed) draw nothing again.
  const files = createMemo(() => p.area.items);
  const kinds = createMemo(() => byKind(files()));
  const menu = (e: MouseEvent, it?: HarnessItem) => { if (!p.onMenu) return; e.preventDefault(); e.stopPropagation(); p.onMenu(e, it); };
  const Kind = (q: { g: KindGroup }) => {
    const open = () => p.isOpen(q.g.kind);
    return (
      <section class="eq-kind" data-kind={q.g.kind}>
        <RegionHead class="eq-hd" title={kindLabel(q.g.kind)} open={open()} onFold={() => p.onFold(q.g.kind)} meta={<b class="eq-n">{q.g.items.length}</b>} />
        <Show when={open()}><div class="eq-items"><For each={q.g.items}>{(it) => <Item it={it} />}</For></div></Show>
      </section>
    );
  };
  // The name is the button, as large as the row; a tag stands over it, so each is aimed at by itself (Tab finds the tags in the filter).
  const Item = (q: { it: HarnessItem }) => (
    <div class="hf ui-row" classList={{ sel: p.isPicked(q.it) }} data-path={q.it.path} {...p.tip.handlers(q.it, isCut)} onContextMenu={(e) => { p.tip.hide(); menu(e, q.it); }}>
      <span class="hf-name">
        <button type="button" class="hf-open" aria-current={p.isPicked(q.it) ? "true" : undefined} aria-describedby={p.tip.describes(q.it)} onClick={() => p.onPick(q.it)}>{q.it.name}</button>
        <Show when={q.it.local}><Badge size="compact">LOCAL</Badge></Show>
      </span>
      <Show when={aboutOf(q.it)}>{(d) => <span class="hdesc">{d()}</span>}</Show>
      <Show when={q.it.tags.length}><span class="hf-tags"><For each={q.it.tags}>{(t) => <button type="button" tabIndex={-1} aria-pressed={p.tags.has(t)} title={`show only #${t}`} onClick={() => p.onTag(t)}>#{t}</button>}</For></span></Show>
      <span class="hf-when">{when(q.it.mtime_ms)}</span>
      <span class="hf-size">{kb(q.it.size)}</span>
    </div>
  );
  return (
    <section class="eq" classList={{ "is-hit": p.hit }} data-area={p.id} aria-label={`${p.area.name} · ${p.node}`}>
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
      <For each={kinds()}>{(g) => <Kind g={g} />}</For>
      <Show when={!p.area.items.length}><p class="hnone">no Claude Code configuration here</p></Show>
    </section>
  );
}
