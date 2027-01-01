import { For, Show, createMemo, createSignal, onCleanup, onMount } from "solid-js";
import { wording } from "../lexicon/copy";
import { MAX_DAYS, daysIn, periodLabel, type Period } from "../telemetry";
import { addMonths, barred, between, dayAfter, monthOf, monthsTo, press, weekdayOf, weeksOf, type Barred } from "../calendarRange";
import { Icon, IconButton, RegionHead, focusSoon } from "../ui";

/** What two months need beside each other; with less room there is one. */
const TWO = 600;
/** Monday … Sunday in the lexicon's list, which begins on Sunday. */
const WEEK = [1, 2, 3, 4, 5, 6, 0];

/**
 * The calendar of a period (#263): the first press is one end, the pointer or the keyboard shows what it
 * would become, the second press takes it. The caller opens and closes it, and asks for nothing before
 * `onPick`; what was begun is this component's own and is gone with it.
 */
export default function RangeCalendar(p: { value: Period; today: string; onPick: (at: Period) => void; onCancel: () => void }) {
  const [start, setStart] = createSignal<string | null>(null);
  /** The other end as it would be: the day under the pointer or the focus. */
  const [over, setOver] = createSignal<string | null>(null);
  const [denied, setDenied] = createSignal<Barred | null>(null);
  const [at, setAt] = createSignal(p.value.to);
  const [last, setLast] = createSignal(monthOf(p.value.to));
  const [count, setCount] = createSignal(2);
  const [aside, setAside] = createSignal(0);
  const months = createMemo(() => monthsTo(last(), count()));
  const atEnd = () => last() >= monthOf(p.today);
  /** What is marked: the period that is there, or the one that is being picked. */
  const marked = createMemo((): Period => { const s = start(); return s === null ? p.value : between(s, over() ?? s); });
  /** The one day Tab stops at; where its month was paged away, the nearest one shown. */
  const stop = createMemo(() => {
    const all = months(), day = at();
    if (all.includes(monthOf(day))) return day;
    const days = weeksOf(monthOf(day) < all[0] ? all[0] : all[all.length - 1]).flat().filter((d): d is string => d !== null && d <= p.today);
    return monthOf(day) < all[0] ? days[0] : days[days.length - 1];
  });
  const w = () => wording.telemetry;
  const why = (b: Barred) => (b === "future" ? w().noFuture : w().longest(MAX_DAYS));
  const monthName = (m: string) => `${w().months[Number(m.slice(5)) - 1]} ${m.slice(0, 4)}`;
  const dayName = (day: string) => `${w().weekdays[WEEK[weekdayOf(day)]]} ${periodLabel({ from: day, to: day })}`;

  let box!: HTMLDivElement;
  const show = (day: string) => {
    const m = monthOf(day), all = months();
    if (m < all[0]) setLast(addMonths(m, count() - 1)); else if (m > last()) setLast(m);
    setAt(day);
    box.querySelector<HTMLElement>(`[data-day="${day}"]`)?.focus();
  };
  const reach = (day: string) => {
    const b = barred(day, start(), p.today);
    setDenied(b);
    if (start() !== null) setOver(b ? null : day);
  };
  const take = (day: string) => {
    const next = press(day, start(), p.today);
    setAt(day);
    setDenied(barred(day, start(), p.today));
    if (next.period) return p.onPick(next.period);
    setStart(next.start);
  };
  const keys = (e: KeyboardEvent) => {
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    // The Enter that opened it may still be held: it takes no day.
    if (e.key === "Enter" && e.repeat) return e.preventDefault();
    const day = (e.target as HTMLElement).dataset.day, to = day ? dayAfter(e.key, day, p.today) : null;
    if (to === null) return;
    e.preventDefault();
    show(to);
  };
  // The page moves under a pointer that rests: only one that moved points at a day.
  let was = "";
  const point = (e: MouseEvent) => {
    const now = `${e.screenX},${e.screenY}`, day = (e.target as HTMLElement).closest<HTMLElement>("[data-day]")?.dataset.day;
    if (now !== was && day) reach(day);
    was = now;
  };

  onMount(() => {
    const view = box.closest<HTMLElement>(".telemetry")!;
    const fit = () => {
      setCount(view.clientWidth >= TWO ? 2 : 1);
      // It hangs from the right end of the period; where that stands at the left, it moves to stay in the view.
      const out = view.getBoundingClientRect().left + 8 - (box.getBoundingClientRect().left - aside());
      setAside(Math.max(0, out));
    };
    fit();
    const size = new ResizeObserver(fit);
    size.observe(view);
    onCleanup(() => size.disconnect());
  });
  focusSoon(() => box.querySelector<HTMLElement>(`[data-day="${stop()}"]`));

  return (
    <div class="tm-cal ui-pop is-ask" ref={box} role="dialog" aria-label={w().period} tabindex="-1" style={{ right: `${-aside()}px` }} onKeyDown={keys}
      onFocusOut={(e) => { const to = e.relatedTarget as Element | null; if (to && !box.contains(to) && !to.matches(".tm-range")) p.onCancel(); }}>
      <RegionHead title={w().period} meta={w().extent(daysIn(marked()), periodLabel(marked()))} />
      <div class="tm-months" onMouseMove={point}>
        {/* Not in a month: that one goes with a page, and the focus with it. */}
        <IconButton size="compact" variant="quiet" class="tm-back" label={w().earlier} onClick={() => setLast(addMonths(last(), -1))}><Icon name="action.left" /></IconButton>
        <For each={months()}>{(m) => (
          <div class="tm-month">
            <b class="tm-month-hd">{monthName(m)}</b>
            <table class="tm-days" role="grid" aria-label={monthName(m)}>
              <thead><tr><For each={WEEK}>{(d) => <th scope="col">{w().weekdays[d]}</th>}</For></tr></thead>
              <tbody><For each={weeksOf(m)}>{(week) => (
                <tr><For each={week}>{(day) => (
                  <Show when={day} fallback={<td />}>{(d) => {
                    const no = () => barred(d(), start(), p.today), has = () => marked().from <= d() && d() <= marked().to;
                    return (
                      <td role="gridcell" aria-selected={has()} classList={{ in: has(), from: marked().from === d(), to: marked().to === d(), next: start() !== null && start() !== d(), now: d() === p.today }}>
                        <button type="button" data-day={d()} tabindex={stop() === d() ? 0 : -1} aria-label={dayName(d())} aria-current={d() === p.today ? "date" : undefined}
                          aria-disabled={no() !== null} title={no() ? why(no()!) : undefined} onFocus={() => { setAt(d()); reach(d()); }} onClick={() => take(d())}>{Number(d().slice(8))}</button>
                      </td>
                    );
                  }}</Show>
                )}</For></tr>
              )}</For></tbody>
            </table>
          </div>
        )}</For>
        <IconButton size="compact" variant="quiet" class="tm-on" label={w().later} aria-disabled={atEnd()} title={atEnd() ? w().noFuture : undefined} onClick={() => { if (!atEnd()) setLast(addMonths(last(), 1)); }}><Icon name="action.right" /></IconButton>
      </div>
      <div class="tm-cal-ft"><span role="status">{start() === null ? w().pickFirst : w().pickLast}</span><span classList={{ on: denied() !== null }}>{w().longest(MAX_DAYS)} · {w().noFuture}</span></div>
    </div>
  );
}
