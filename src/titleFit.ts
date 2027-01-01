/**
 * The title bar's sections in the room they have (#216). Pure, covered by `titleFit.test.ts`.
 * The window buttons, the gear and a place to drag the window by are taken off before; what is
 * secondary (the clock, the pulse, the link) has only what the sections leave.
 */
export interface SectionSizes {
  /** Each section's tab without its secondary text, in order. */
  tabs: readonly number[];
  /** Each section's secondary text (a count, the scope), 0 without one. */
  notes: readonly number[];
  /** The button of the menu. */
  more: number;
}
export interface SectionFit {
  /** The secondary texts are shown. */
  notes: boolean;
  /** Which sections stand in the bar; the others are in the menu. */
  shown: boolean[];
}

const sum = (xs: readonly number[]) => xs.reduce((n, x) => n + x, 0);

/** The secondary texts go first; then the last sections go into the menu, never the active one. */
export function fitSections(room: number, size: SectionSizes, active: number): SectionFit {
  const all = sum(size.tabs);
  if (all + sum(size.notes) <= room) return { notes: true, shown: size.tabs.map(() => true) };
  if (all <= room) return { notes: false, shown: size.tabs.map(() => true) };
  let left = room - size.more - (size.tabs[active] ?? 0), full = false;
  return {
    notes: false,
    shown: size.tabs.map((w, i) => {
      if (i === active) return true;
      full ||= w > left;
      if (!full) left -= w;
      return !full;
    }),
  };
}
