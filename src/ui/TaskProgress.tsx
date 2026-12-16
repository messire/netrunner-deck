import type { JSX } from "solid-js";

/**
 * How far a running job is (a clone, a transfer): a thin bar and the phase in words. A
 * task meter, not a level: the quota gauge is `QuotaBar`. The screen places it by its
 * container; the bar has one look everywhere.
 */
export function TaskProgress(p: { percent: number; label: JSX.Element }) {
  return (
    <div class="task-progress">
      <div class="seg"><i style={{ width: `${p.percent}%` }} /></div>
      <span class="micro">{p.label}</span>
    </div>
  );
}
