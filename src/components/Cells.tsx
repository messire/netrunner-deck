import { For, Show, createMemo, createSignal } from "solid-js";
import { Rows } from "../rows";
import { createTip, StateIcon } from "../ui";
import type { StateName } from "../theme/icons";

/** What is said of a run where only its name and its state fit: its tip, and its name for a screen reader. */
export interface About { name: string; state?: StateName; word?: string; /** Owner, place, folder: what there is. */ lines: (string | null | undefined | false)[] }
const linesOf = (a: About) => a.lines.filter((x): x is string => !!x);
export const spoken = (a: About) => [a.name, a.word, ...linesOf(a)].filter(Boolean).join(" · ");

/** The sidebar's one tip: a run's state, owner and place, by pointer and by keyboard. */
export const createRunTip = () => createTip<() => About>();
export type RunTip = ReturnType<typeof createRunTip>;
export const runTipView = (tip: RunTip) => tip.view("right", (about) => (
  <div class="run-tip">
    <b>{about().name}</b>
    <Show when={about().word}><span class="st"><Show when={about().state}>{(s) => <StateIcon state={s()} />}</Show>{about().word}</span></Show>
    <For each={linesOf(about())}>{(l) => <span>{l}</span>}</For>
  </div>
), ".side");

export interface Cell { id: string; state: StateName; about: () => About }

/** More cells than this stand close together, without frames and still. */
const MANY = 48;

/**
 * A cell per run: the matrix of a MAIN and the map of all tabs. One stop for Tab, arrows go between the cells;
 * the pointer or the focus on one opens the tip, Enter opens the run.
 */
export function CellGrid(p: { cells: readonly Cell[]; /** Of them all, whatever a filter shows now. */ total: number; label: string; selected: string | null; tip: RunTip; onSelect: (id: string) => void; onMenu?: (e: MouseEvent, id: string) => void }) {
  let grid!: HTMLDivElement;
  const [at, setAt] = createSignal<string | null>(null);
  const dense = () => p.total > MANY;
  const here = createMemo(() => {
    const i = p.cells.findIndex((c) => c.id === at());
    return i >= 0 ? i : Math.max(0, p.cells.findIndex((c) => c.id === p.selected));
  });
  const stop = createMemo(() => p.cells[here()]?.id);
  const focusCell = (i: number) => {
    const c = p.cells[Math.max(0, Math.min(p.cells.length - 1, i))];
    const el = c && grid.children[p.cells.indexOf(c)];
    if (!(el instanceof HTMLElement)) return;
    el.focus({ preventScroll: true });
    el.scrollIntoView({ block: "nearest" });
    // Scrolling closes a tip: once it is over the tip of the cell opens again.
    requestAnimationFrame(() => { if (document.activeElement === el) p.tip.show(c.about, el, true); });
  };
  const onKey = (e: KeyboardEvent) => {
    const row = getComputedStyle(grid).gridTemplateColumns.split(" ").filter(Boolean).length || 1;
    const to: Record<string, number> = { ArrowRight: here() + 1, ArrowLeft: here() - 1, ArrowDown: here() + row, ArrowUp: here() - row, Home: 0, End: p.cells.length - 1 };
    if (e.key in to) { e.preventDefault(); focusCell(to[e.key]); }
  };
  return (
    <div class="cells-box">
      <div class="cells" classList={{ "is-dense": dense() }} role="grid" aria-label={p.label} ref={grid} onKeyDown={onKey}>
        <Rows each={p.cells}>{(c) => {
          const about = () => c().about();
          return (
            <button role="gridcell" type="button" class="cell" classList={{ cur: c().id === p.selected }} tabIndex={c().id === stop() ? 0 : -1}
                    aria-label={spoken(about())} aria-selected={c().id === p.selected} {...p.tip.handlers(about)}
                    onFocus={() => setAt(c().id)} onClick={() => p.onSelect(c().id)}
                    onContextMenu={(e) => { p.tip.hide(); if (p.onMenu) { e.preventDefault(); p.onMenu(e, c().id); } }}>
              <StateIcon state={c().state} pulse={c().state === "input" && !dense()} />
            </button>
          );
        }}</Rows>
      </div>
    </div>
  );
}

export interface LegendItem<S extends string> { key: S; state: StateName; count: number; word: string }

/** The signs of a grid with how many there are; with `onPick` each filters it. What there is none of is not said. */
export function Legend<S extends string>(p: { items: LegendItem<S>[]; hint?: string; picked?: S | null; onPick?: (s: S | null) => void }) {
  const shown = createMemo(() => p.items.filter((x) => x.count > 0 || x.key === p.picked).map((x) => x.key));
  return (
    <div class="cells-lg" title={p.hint}>
      <For each={shown()}>{(key) => {
        const item = createMemo<LegendItem<S>>((was) => p.items.find((x) => x.key === key) ?? was, p.items.find((x) => x.key === key)!);
        const text = () => <><StateIcon state={item().state} /><b>{item().count}</b> {item().word}</>;
        return (
          <Show when={p.onPick} fallback={<span>{text()}</span>}>
            <button type="button" aria-pressed={p.picked === key} onClick={() => p.onPick!(p.picked === key ? null : key)}>{text()}</button>
          </Show>
        );
      }}</For>
    </div>
  );
}
