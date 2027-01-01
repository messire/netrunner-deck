import { Show, children, splitProps, type JSX } from "solid-js";

/** What a row asks for: `attention` waits for the user, `success` goes on, `error` failed. The edge says it; the words beside it say why. */
export type RowTone = "attention" | "success" | "error";

interface RowProps extends Omit<JSX.ButtonHTMLAttributes<HTMLButtonElement>, "name"> {
  /** A glyph, a mark or a seal before the name. */
  mark?: JSX.Element;
  /** The name, cut with an ellipsis when it is too long. */
  name: JSX.Element;
  /** At the right, in small mono: a count, a time. */
  meta?: JSX.Element;
  selected?: boolean;
  tone?: RowTone;
  /** A run of the RUNS tree: selected, it is a whole plate. */
  run?: boolean;
}

/** An interactive row (level 2) as one native button. A row that holds buttons of its own is an element with class `ui-row` and `sel`. */
export function Row(props: RowProps) {
  const [own, rest] = splitProps(props, ["mark", "name", "meta", "selected", "tone", "run", "class", "children"]);
  const meta = children(() => own.meta);
  return (
    <button type="button" {...rest} aria-current={own.selected ? "true" : undefined}
      class={["ui-row", own.selected && "sel", own.tone && `is-${own.tone}`, own.run && "is-run", own.class].filter(Boolean).join(" ")}>
      {own.mark}<span class="ui-row-n">{own.name}</span>{own.children}<Show when={meta()}><span class="ui-row-m">{meta()}</span></Show>
    </button>
  );
}
