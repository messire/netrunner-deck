import { For, Show, createEffect, createSignal, on, onCleanup } from "solid-js";
import { chosenTags, findTags } from "../harness";
import { wording } from "../lexicon/copy";
import { Button, FoldIcon, Icon, Tag, focusSoon, gridAfter, listenOutsidePress } from "../ui";

interface TagCount { tag: string; n: number }

/**
 * The tags of LOADOUT as a filter that opens (#260): a field that finds a tag, every tag with the number of
 * its files, in columns. Any number can be on; a file is shown when it carries one of them. Arrows go
 * between the tags, Enter in the field takes the first one found, Esc closes and gives the focus back.
 */
export function TagFilter(p: { tags: readonly TagCount[]; chosen: ReadonlySet<string>; onToggle: (tag: string) => void; onReset: () => void }) {
  const [open, setOpen] = createSignal(false), [typed, setTyped] = createSignal("");
  let box!: HTMLDivElement, field!: HTMLInputElement, list!: HTMLDivElement;
  createEffect(on(open, (is) => { if (is) onCleanup(listenOutsidePress(window, (t) => box.contains(t), () => setOpen(false))); }));
  /** Under its button, and as far to the left as the window needs. */
  const place = (pop: HTMLElement) => { pop.style.left = `${Math.min(0, window.innerWidth - 12 - pop.offsetWidth - box.getBoundingClientRect().left)}px`; };
  const placed = (pop: HTMLElement) => {
    const again = () => place(pop);
    queueMicrotask(again);
    window.addEventListener("resize", again);
    onCleanup(() => window.removeEventListener("resize", again));
  };
  const found = () => findTags(p.tags, typed());
  const show = () => { setTyped(""); setOpen(true); };
  const leave = () => { setOpen(false); box.querySelector<HTMLElement>(".tf-open")?.focus(); };
  const onKey = (e: KeyboardEvent) => {
    if (!open()) return;
    if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); leave(); return; }
    const chips = [...list.querySelectorAll<HTMLElement>("button")], at = chips.indexOf(document.activeElement as HTMLElement);
    if (e.target === field) {
      if (e.key === "ArrowDown") { e.preventDefault(); chips[0]?.focus(); }
      if (e.key === "Enter" && typed().trim() && found()[0]) { e.preventDefault(); p.onToggle(found()[0].tag); }
      return;
    }
    if (at < 0) return;
    const columns = getComputedStyle(list).gridTemplateColumns.split(" ").filter(Boolean).length || 1;
    if (e.key === "ArrowUp" && at < columns) { e.preventDefault(); field.focus(); return; }
    const to = gridAfter(e.key, at, chips.length, columns);
    if (to !== null) { e.preventDefault(); chips[to]?.focus(); }
  };
  return (
    <div class="tf" ref={box} onKeyDown={onKey}>
      <Button class="tf-open" aria-haspopup="dialog" aria-expanded={open()} title={wording.loadout.tagsHint} onClick={() => (open() ? leave() : show())}>
        {wording.loadout.tags} <span class="tf-n">{p.chosen.size ? `${p.chosen.size}/${p.tags.length}` : p.tags.length}</span> <FoldIcon open />
      </Button>
      <Show when={open()}>
        <div ref={placed} class="tf-pop ui-pop" role="dialog" aria-label={wording.loadout.tags}>
          <div class="tf-hd">
            <input ref={(el) => { field = el; focusSoon(() => el); }} class="ui-field arc-q" placeholder={wording.loadout.findTag} aria-label={wording.loadout.findTag} value={typed()} onInput={(e) => setTyped(e.currentTarget.value)} />
            <span class="tf-n" role="status">{found().length}/{p.tags.length}</span>
            <Button variant="quiet" disabled={!p.chosen.size} onClick={() => { p.onReset(); field.focus(); }}>{wording.loadout.resetTags}</Button>
          </div>
          <div class="tf-list" role="group" aria-label={wording.loadout.tags} ref={list}>
            <For each={found()}>{(t) => <Tag selected={p.chosen.has(t.tag)} count={t.n} title={`#${t.tag}`} onClick={() => p.onToggle(t.tag)}>#{t.tag}</Tag>}</For>
          </div>
          <Show when={!found().length}><p class="hnone">{wording.common.nothingMatches}</p></Show>
        </div>
      </Show>
    </div>
  );
}

/** The chosen tags in sight while the filter is closed: a press takes one off, the last button all of them. */
export function ChosenTags(p: { tags: readonly TagCount[]; chosen: ReadonlySet<string>; onToggle: (tag: string) => void; onReset: () => void }) {
  let line!: HTMLDivElement;
  /** The focus stays in the line, and once it is gone goes to what opens the filter. */
  const off = (tag: string, i: number) => {
    p.onToggle(tag);
    const left = [...line?.querySelectorAll<HTMLElement>(".ui-tag") ?? []];
    (left[i] ?? left[left.length - 1] ?? document.querySelector<HTMLElement>(".tf-open"))?.focus();
  };
  const reset = () => { p.onReset(); document.querySelector<HTMLElement>(".tf-open")?.focus(); };
  return (
    <Show when={p.chosen.size}>
      <div class="tf-on" role="group" aria-label={wording.loadout.chosenTags} ref={line}>
        <span class="tf-k">{wording.loadout.chosenTags}</span>
        <For each={chosenTags(p.chosen, p.tags).map((t) => t.tag)}>{(tag, i) => (
          <Tag selected count={chosenTags(p.chosen, p.tags).find((t) => t.tag === tag)?.n} title={wording.loadout.dropTag(tag)} onClick={() => off(tag, i())}><Icon name="action.close" /> #{tag}</Tag>
        )}</For>
        <Button variant="quiet" size="compact" onClick={reset}>{wording.loadout.resetTags}</Button>
      </div>
    </Show>
  );
}
