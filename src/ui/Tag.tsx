import { Show, type JSX } from "solid-js";
import type { ControlSize } from "./Button";

const classes = (...c: (string | false | undefined)[]) => ["ui-shape ui-mark", ...c].filter(Boolean).join(" ");
const stateVar = (color?: string) => (color ? { "--ui-state": color } : undefined);

interface TagProps {
  children: JSX.Element;
  count?: number;
  title?: string;
  /** The colour of a domain state, from that domain's own table. */
  color?: string;
  /** With an action the tag is a native button; without one it is plain text. */
  onClick?: (e: MouseEvent) => void;
  /** A filter that can be on or off: read out as pressed. */
  selected?: boolean;
  disabled?: boolean;
}

/** A classification, and a filter by it where there is an action. */
export function Tag(p: TagProps) {
  const body = () => <><span class="ui-tx">{p.children}</span><Show when={p.count !== undefined}><span class="ui-n">{p.count}</span></Show></>;
  return (
    <Show when={p.onClick} fallback={<span class={classes("ui-tag", !!p.color && "is-state")} style={stateVar(p.color)} title={p.title}>{body()}</span>}>
      <button type="button" class={classes("ui-tag", !!p.color && "is-state")} style={stateVar(p.color)} title={p.title}
        aria-pressed={p.selected} disabled={p.disabled} onClick={(e) => p.onClick?.(e)}>{body()}</button>
    </Show>
  );
}

export type BadgeTone = "neutral" | "info" | "success" | "warning" | "danger";

interface BadgeProps {
  children: JSX.Element;
  tone?: BadgeTone;
  /** The colour of a domain state, from that domain's own table; wins over `tone`. */
  color?: string;
  /** Filled with `color`: the one state that must stand out. */
  solid?: boolean;
  size?: ControlSize;
  title?: string;
}

/** A passive sign or state: no pointer, no hover, no tab stop. */
export function Badge(p: BadgeProps) {
  return (
    <span class={classes("ui-badge", p.size === "compact" && "ui-sm", p.color ? "is-state" : `tone-${p.tone ?? "neutral"}`, p.solid && "is-solid")} style={stateVar(p.color)} title={p.title}>
      <span class="ui-tx">{p.children}</span>
    </span>
  );
}
