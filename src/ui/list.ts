/** Keyboard moves in a pick list (a dialog's options): no DOM, so the tests drive it directly. */

/**
 * The cursor after an arrow key, or `null` for any other key.
 * `wrap`: past the last option comes the first (a short fixed list);
 * `clamp`: it stops at either end (a long or filtered list).
 */
export function cursorAfter(key: string, at: number, count: number, ends: "wrap" | "clamp"): number | null {
  if (key !== "ArrowDown" && key !== "ArrowUp") return null;
  const step = key === "ArrowDown" ? 1 : -1;
  if (ends === "wrap") return count ? (at + step + count) % count : at;
  // As the lists always did: down stops at the last option, up at the first.
  return step > 0 ? Math.min(count - 1, at + 1) : Math.max(0, at - 1);
}

/**
 * Where the cursor is in a list that changes under it: on the option it was put on, wherever
 * that is now, or on none (-1) once that is gone, so that Enter never runs another one.
 * `null`: nobody moved it, it is on the first.
 */
export const cursorOn = (options: readonly { id: string }[], id: string | null): number =>
  id === null ? (options.length ? 0 : -1) : options.findIndex((x) => x.id === id);

/** The option a digit picks (1 → the first), or `null`: not a digit 1–9, or past the end. */
export function digitPick(key: string, count: number): number | null {
  if (!/^[1-9]$/.test(key)) return null;
  const n = Number(key);
  return n <= count ? n - 1 : null;
}

/**
 * The choice a key moves to in a radio group (ChoiceGroup), or `null` for any other key.
 * Arrows go to the next / previous available choice, wrapping; Home and End to the first and
 * last. From a choice that is not available (a checked one this build cannot show) the next
 * is the first available one, the previous the last.
 */
export function choiceAfter<T>(key: string, at: T, ids: readonly T[], usable: (id: T) => boolean): T | null {
  const list = ids.filter(usable);
  if (!list.length) return null;
  const i = list.indexOf(at);
  if (key === "ArrowRight" || key === "ArrowDown") return list[(i + 1) % list.length];
  if (key === "ArrowLeft" || key === "ArrowUp") return list[i < 0 ? list.length - 1 : (i - 1 + list.length) % list.length];
  if (key === "Home") return list[0];
  if (key === "End") return list[list.length - 1];
  return null;
}

/** The cell a key moves to in a grid `columns` wide, or `null` for any other key: arrows stop at the edges, Home and End go to the first and last. */
export function gridAfter(key: string, at: number, count: number, columns: number): number | null {
  const step = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -columns, ArrowDown: columns }[key];
  if (step !== undefined) return at + step >= 0 && at + step < count ? at + step : at;
  if (key === "Home") return 0;
  return key === "End" ? count - 1 : null;
}
