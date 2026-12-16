import { getOwner, onCleanup } from "solid-js";

/** Something that takes the keyboard: an element, or a fake in the tests. */
export interface Focusable { focus(): void; select?: () => void }

/** Runs `f` once the current task is over; returns what cancels it. Passed in so the tests can run it by hand. */
export type Later = (f: () => void) => () => void;
export const nextTick: Later = (f) => { const t = setTimeout(f, 0); return () => clearTimeout(t); };

/** Focus `n` now; `select` also selects a field's text (a value to replace). */
export function focusNow(n: Focusable | undefined | null, select = false): void {
  n?.focus();
  if (select) n?.select?.();
}

/**
 * Focus an element once the current task is over: after the key press that opened it has
 * gone through every listener (xterm's textarea would otherwise take the focus back), or
 * once a child has rendered it. The element is read when it focuses, not before.
 * Called inside a component, a ref or `onMount`, the pending focus is dropped with that
 * scope (the element left before the tick); the returned function drops it too.
 * `then` runs right after the focus, in the same task.
 */
export function focusSoon(el: () => Focusable | undefined | null, opts: { select?: boolean; then?: () => void } = {}, later: Later = nextTick): () => void {
  const cancel = later(() => { focusNow(el(), !!opts.select); opts.then?.(); });
  if (getOwner()) onCleanup(cancel);
  return cancel;
}
