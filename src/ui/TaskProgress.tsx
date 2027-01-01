import type { JSX } from "solid-js";
import { Scale } from "./Scale";

/**
 * How far a running job is (a clone, a transfer): a thin scale and the phase in words, with its
 * figure when it is known. The screen places it by its container; it has one look everywhere.
 */
export function TaskProgress(p: { /** 0..100; null: the job does not say. */ percent: number | null; label: JSX.Element }) {
  return (
    <div class="task-progress" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={p.percent ?? undefined}>
      <Scale pct={p.percent} size="compact" />
      <span class="micro">{p.label}</span>
    </div>
  );
}
