import { Show, children, type JSX } from "solid-js";

/**
 * Why an option stands out: `cursor`, where the keyboard is (Enter picks it);
 * `selected`, the value that holds now (the CLI's current choice, a ticked answer).
 * Netrunner Dark draws both with `cur`; the selected value also says so to assistive tech
 * (`aria-current="true"`: `aria-selected` is not allowed on a button), so the two differ
 * in the DOM and a theme can draw them apart.
 */
export type OptionState = "cursor" | "selected";

/**
 * One option of a pick list in a dialog or a card: a mark (its digit, a tick box, ↵),
 * the label and a hint under it. Native button: one press picks once.
 */
export function Option(p: {
  mark: JSX.Element;
  label: JSX.Element;
  hint?: JSX.Element;
  state?: OptionState;
  disabled?: boolean;
  onPick: () => void;
  /** The pointer over it moves the keyboard cursor here. */
  onPoint?: () => void;
}) {
  const hint = children(() => p.hint);
  return (
    <button class={`cm-opt ${p.state ? "cur" : ""}`} aria-current={p.state === "selected" ? "true" : undefined} disabled={p.disabled} onMouseMove={p.onPoint ? () => p.onPoint?.() : undefined} onClick={() => p.onPick()}>
      <span class="n">{p.mark}</span><span class="lb">{p.label}<Show when={hint()}><span class="hint">{hint()}</span></Show></span>
    </button>
  );
}
