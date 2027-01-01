/**
 * The calendar a period is picked in (#263): which days a month has, what a press means, where a key goes.
 * Pure. A day is its name, `YYYY-MM-DD`, and is counted on the calendar alone (`Date.UTC` of year, month and
 * day): no local midnight, so no zone and no change of the clocks moves it.
 */

import { validPeriod, type Period } from "./telemetry";

const pad = (n: number, to = 2) => String(n).padStart(to, "0");
const parts = (day: string) => day.split("-").map(Number);
const nameOf = (d: Date) => `${pad(d.getUTCFullYear(), 4)}-${pad(d.getUTCMonth() + 1)}-${pad(d.getUTCDate())}`;

export const addDays = (day: string, n: number): string => { const [y, m, d] = parts(day); return nameOf(new Date(Date.UTC(y, m - 1, d + n))); };
/** 0 Monday … 6 Sunday: a week begins on Monday. */
export const weekdayOf = (day: string): number => { const [y, m, d] = parts(day); return (new Date(Date.UTC(y, m - 1, d)).getUTCDay() + 6) % 7; };

/** A month is `YYYY-MM`. */
export const monthOf = (day: string): string => day.slice(0, 7);
export const addMonths = (month: string, n: number): string => { const [y, m] = parts(month); return monthOf(nameOf(new Date(Date.UTC(y, m - 1 + n, 1)))); };
const lengthOf = (month: string): number => { const [y, m] = parts(month); return new Date(Date.UTC(y, m, 0)).getUTCDate(); };
/** The same day of another month, or that month's last one. */
const sameDay = (day: string, n: number): string => { const to = addMonths(monthOf(day), n); return `${to}-${pad(Math.min(parts(day)[2], lengthOf(to)))}`; };

/** The weeks of a month, from Monday; the days of its neighbours are left out. */
export function weeksOf(month: string): (string | null)[][] {
  const before = weekdayOf(`${month}-01`), days = lengthOf(month);
  return Array.from({ length: Math.ceil((before + days) / 7) }, (_, w) => Array.from({ length: 7 }, (_, i) => {
    const d = w * 7 + i - before + 1;
    return d >= 1 && d <= days ? `${month}-${pad(d)}` : null;
  }));
}

/** `count` months side by side that end with `last`. */
export const monthsTo = (last: string, count: number): string[] => Array.from({ length: count }, (_, i) => addMonths(last, i - count + 1));

/** Two days, whichever was taken first. */
export const between = (a: string, b: string): Period => (a <= b ? { from: a, to: b } : { from: b, to: a });

/** Why a day cannot be taken: it is not there yet, or it is too far from the first one. */
export type Barred = "future" | "length";
export const barred = (day: string, start: string | null, today: string): Barred | null =>
  day > today ? "future" : start !== null && !validPeriod(between(start, day)) ? "length" : null;

/** What a press does: the first is one end, the second the other and the period; a day that cannot be taken changes nothing. */
export function press(day: string, start: string | null, today: string): { start: string | null; period: Period | null } {
  if (barred(day, start, today)) return { start, period: null };
  return start === null ? { start: day, period: null } : { start: null, period: between(start, day) };
}

/** Where a key goes from a day, never beyond today; `null` for any other key. Home and End are the week's ends. */
export function dayAfter(key: string, day: string, today: string): string | null {
  const to = ((): string | null => {
    switch (key) {
      case "ArrowLeft": return addDays(day, -1);
      case "ArrowRight": return addDays(day, 1);
      case "ArrowUp": return addDays(day, -7);
      case "ArrowDown": return addDays(day, 7);
      case "PageUp": return sameDay(day, -1);
      case "PageDown": return sameDay(day, 1);
      case "Home": return addDays(day, -weekdayOf(day));
      case "End": return addDays(day, 6 - weekdayOf(day));
      default: return null;
    }
  })();
  return to !== null && to > today ? today : to;
}
