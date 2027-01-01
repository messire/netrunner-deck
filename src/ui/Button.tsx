import { Show, splitProps, type JSX } from "solid-js";

/** What the button does, never where it stands. */
export type ButtonVariant = "primary" | "secondary" | "quiet" | "danger" | "success" | "caution";
/** `compact` is for dense rows only. */
export type ControlSize = "normal" | "compact";

type Native = JSX.ButtonHTMLAttributes<HTMLButtonElement>;

interface ButtonProps extends Native {
  variant?: ButtonVariant;
  size?: ControlSize;
  /** A glyph before the label; decoration, not read out. */
  icon?: JSX.Element;
  /** The key that does the same here, drawn before the label: Esc, Enter, Ctrl+Enter. Only a key that works. */
  keyName?: string;
  /** Second step of a destructive action: shown in the label's place while `armed`, without changing the width. */
  confirm?: JSX.Element;
  armed?: boolean;
  /** Only the words, with no element of their own: for the many buttons of a long list that nobody has come to. */
  plain?: boolean;
}

const classes = (p: { variant?: ButtonVariant; size?: ControlSize; armed?: boolean; class?: string }, extra = "") =>
  ["ui-shape ui-btn", `v-${p.variant ?? "secondary"}`, p.size === "compact" && "ui-sm", p.armed && "is-armed", extra, p.class].filter(Boolean).join(" ");

/** The app's button: a native one, so events, keys, title and aria pass through. `class` is for placement only. */
export function Button(props: ButtonProps) {
  const [own, rest] = splitProps(props, ["variant", "size", "icon", "keyName", "confirm", "armed", "plain", "class", "children"]);
  // One choice, not a `<Show>` in a `<Show>`: a long chat has hundreds of buttons, and each `<Show>` keeps its own computations (#247).
  const label = () => (own.confirm
    ? <span class="ui-arm"><span classList={{ "is-off": !!own.armed }}>{own.children}</span><span classList={{ "is-off": !own.armed }}>{own.confirm}</span></span>
    : own.plain ? own.children : <span class="ui-tx">{own.children}</span>);
  return (
    <button type="button" aria-keyshortcuts={own.keyName?.replace("Esc", "Escape").replace("Ctrl+", "Control+")} {...rest} class={classes(own)}>
      <Show when={own.keyName}>{(k) => <kbd class="ui-kbd" aria-hidden="true">{k()}</kbd>}</Show>
      <Show when={own.icon}><span class="ui-ico" aria-hidden="true">{own.icon}</span></Show>
      {label()}
    </button>
  );
}

interface IconButtonProps extends Omit<Native, "aria-label"> {
  variant?: ButtonVariant;
  size?: ControlSize;
  /** The accessible name: a glyph alone says nothing. */
  label: string;
}

/** A square button with one glyph. The variant follows the action: ✕ that closes is `quiet`, ✕ that removes is `danger`. */
export function IconButton(props: IconButtonProps) {
  const [own, rest] = splitProps(props, ["variant", "size", "label", "class", "children"]);
  return (
    <button type="button" {...rest} aria-label={own.label} class={classes(own, "ui-sq")}>
      <span class="ui-ico" aria-hidden="true">{own.children}</span>
    </button>
  );
}
