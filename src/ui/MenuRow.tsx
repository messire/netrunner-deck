import { Show, children, type JSX } from "solid-js";

/**
 * Which list the row is in. `menu`: a menu of actions, whose rows can be off, armed (asking
 * to confirm) or have their submenu open. `filter`: the results of a filter box, which are
 * never off or armed. The class attribute keeps the exact form each list always had.
 */
export type MenuRowList = "menu" | "filter";

/** `cursor`: the keyboard's row, or the row whose submenu is open; `armed`: asks to confirm. */
export type MenuRowState = "cursor" | "armed";

/**
 * One row of a popup list (`.menu-item`): the label and, at the right, a hint. Pointing at
 * it calls `onPoint` (the cursor follows, a submenu opens), a click `onPick`; both get the row.
 */
export function MenuRow(p: {
  list: MenuRowList;
  label: JSX.Element;
  hint?: JSX.Element;
  danger?: boolean;
  /** `menu` only: shown, but does nothing. */
  disabled?: boolean;
  state?: MenuRowState;
  onPoint?: (row: HTMLElement) => void;
  onPick: (row: HTMLElement) => void;
}) {
  const hint = children(() => p.hint);
  const cls = () => {
    const danger = p.danger ? "danger" : "", cur = p.state === "cursor" ? "cur" : "";
    return p.list === "menu" ? `menu-item ${danger} ${p.disabled ? "off" : ""} ${p.state === "armed" ? "armed" : ""} ${cur}` : `menu-item ${danger} ${cur}`;
  };
  return (
    <div class={cls()} onMouseEnter={(e) => p.onPoint?.(e.currentTarget)} onClick={(e) => p.onPick(e.currentTarget)}>
      <span>{p.label}</span><Show when={hint()}><span class="hint">{hint()}</span></Show>
    </div>
  );
}
