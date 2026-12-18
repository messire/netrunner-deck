import { splitProps, type JSX } from "solid-js";

type Native = Omit<JSX.ButtonHTMLAttributes<HTMLButtonElement>, "aria-label" | "children">;

interface KeyButtonProps extends Native {
  /** The key that does the same, shown as a key cap: ENTER. */
  keyName: string;
  /** The action, shown beside the cap and read out as the button's name: SEND. */
  label: string;
  /** What `aria-keyshortcuts` says: the key as the platform names it (Enter). */
  shortcut?: string;
}

/**
 * A button that names its keyboard twin: a key cap and the action beside it, one click
 * area and one focus ring. The look is the theme's (the `key` token group); `class` is
 * for placement only. Pressing the key and clicking must run the same handler.
 */
export function KeyButton(props: KeyButtonProps) {
  const [own, rest] = splitProps(props, ["keyName", "label", "shortcut", "class"]);
  return (
    <button type="button" {...rest} aria-label={own.label} aria-keyshortcuts={own.shortcut}
      class={["ui-shape ui-key", own.class].filter(Boolean).join(" ")}>
      <span class="ui-key-cap" aria-hidden="true">{own.keyName}</span>
      <span class="ui-key-label" aria-hidden="true">{own.label}</span>
    </button>
  );
}
