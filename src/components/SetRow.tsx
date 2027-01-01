import { Show, type JSX } from "solid-js";

/**
 * A line of DECK CONFIG on its one grid: the label's column, the field's, and what there is to know of it in prose
 * under the field. `for`: the id of a native field the label belongs to; the other controls name themselves.
 */
export default function SetRow(p: { label: JSX.Element; for?: string; hint?: JSX.Element; /** The hint changes with the choice: read out when it does. */ live?: boolean; children: JSX.Element }) {
  return (
    <div class="set-row">
      <Show when={p.for} fallback={<span class="set-l">{p.label}</span>}>{(id) => <label class="set-l" for={id()}>{p.label}</label>}</Show>
      <div class="set-f">{p.children}</div>
      <Show when={p.live || p.hint}><p class="set-h" aria-live={p.live ? "polite" : undefined}>{p.hint}</p></Show>
    </div>
  );
}
