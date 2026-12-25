import type { CellState } from "../orchestra";

/**
 * A run's state as a mark class (`.oc-mk`), told apart by shape too: run filled, input an
 * exclamation mark, failed a cross, idle hollow, unknown dashed.
 */
export const RUN_MARK: Record<CellState, string> = { run: "w", input: "b", failed: "f", idle: "i", unknown: "u" };

/** The mark beside a state's word; the control it stands in says the word. */
export function RunMark(p: { state: CellState }) {
  return <i class={`oc-mk ${RUN_MARK[p.state]}`} aria-hidden="true" />;
}
