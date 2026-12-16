import { createSignal, getOwner, onCleanup, type Accessor } from "solid-js";
import { focusSoon, type Focusable, type Later } from "./focus";

/** Timers, passed in so the tests can run them by hand. */
export interface Timers { set: (f: () => void, ms: number) => unknown; clear: (t: unknown) => void }
const browser: Timers = { set: (f, ms) => setTimeout(f, ms), clear: (t) => clearTimeout(t as ReturnType<typeof setTimeout>) };

export interface Armed<K> {
  /** Which action waits for its confirmation, if any. */
  armed: Accessor<K | null>;
  is: (k: K) => boolean;
  /** First step: `k` now asks to be confirmed (the label turns into the question). */
  arm: (k: K) => void;
  /** Back to rest: Esc, focus leaving the confirm button, the action done elsewhere. */
  disarm: () => void;
  /** One button for both steps: the first press arms `k`, the second runs `fire` once and disarms. */
  press: (k: K, fire: () => void) => void;
  /**
   * Spread on the button that confirms. Focus leaving it disarms (a click elsewhere, Tab).
   * `takeFocus`: the CONFIRM button took the first button's place, so it takes the focus
   * once it is in place (Enter or Space confirms); the pending focus is dropped if the
   * button goes first.
   */
  confirm: (opts?: { takeFocus?: boolean }) => { ref?: (el: Focusable) => void; onBlur: () => void };
}

/**
 * The two-step destructive action (DELETE → CONFIRM). At most one action is armed at a
 * time. With `timeoutMs` it disarms by itself after that long; without, it waits for
 * `disarm` (Esc, blur). The pending timer is cleared when the owner is disposed.
 */
export function createArmed<K>(opts: { timeoutMs?: number } = {}, timers: Timers = browser, later?: Later): Armed<K> {
  const [armed, set] = createSignal<K | null>(null);
  let pending: unknown;
  const stop = () => { if (pending !== undefined) timers.clear(pending); pending = undefined; };
  const disarm = () => { stop(); set(null); };
  const arm = (k: K) => {
    set(() => k);
    stop();
    if (opts.timeoutMs) pending = timers.set(() => { pending = undefined; set(null); }, opts.timeoutMs);
  };
  if (getOwner()) onCleanup(stop);
  return {
    armed, arm, disarm,
    is: (k) => armed() === k,
    press: (k, fire) => { if (armed() === k) { disarm(); fire(); } else arm(k); },
    confirm: (o = {}) => ({
      ref: o.takeFocus ? (el: Focusable) => { focusSoon(() => el, {}, later); } : undefined,
      onBlur: disarm,
    }),
  };
}
