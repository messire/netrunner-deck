import { Show, children, type JSX } from "solid-js";
import { FoldIcon } from "./Icon";

interface RegionHeadProps {
  /** The name on the ledge. */
  title: JSX.Element;
  /** The seal a theme may draw after the name (Zen). */
  seal?: "runs" | "identities" | "map";
  /** What is said of the region, in small type at the right; it gives way before the actions. */
  meta?: JSX.Element;
  /** Buttons at the right (compact ones); a press on them does not fold. */
  actions?: JSX.Element;
  /** With `onFold` the head folds the region and shows its arrow; `open` is the caller's state. */
  open?: boolean;
  onFold?: () => void;
  /** The head's tooltip. */
  hint?: string;
  /** Placement only. */
  class?: string;
}

/** The ledge with the words on it: a region's title, or a whole screen's, outside a region's head. */
export function RegionTitle(p: { children: JSX.Element }) {
  return <span class="ui-region-t"><span>{p.children}</span></span>;
}

/** The head of a region by itself, where the region's frame is the screen's own element. */
export function RegionHead(p: RegionHeadProps) {
  const meta = children(() => p.meta), actions = children(() => p.actions);
  const fold = () => p.onFold !== undefined;
  // The whole head answers the pointer; the title is the button the keyboard and a screen reader meet.
  return (
    <div class={["ui-region-hd", fold() && "is-click", p.class].filter(Boolean).join(" ")} title={p.hint} onClick={() => p.onFold?.()}>
      <Show when={fold()} fallback={<RegionTitle>{p.title}</RegionTitle>}>
        <button type="button" class="ui-region-t" aria-expanded={p.open !== false}><span>{p.title}</span></button>
      </Show>
      <i class={`ui-region-rule${p.seal ? ` seal-${p.seal}` : ""}`} aria-hidden="true" />
      <Show when={meta()}><span class="ui-region-m">{meta()}</span></Show>
      <Show when={actions()}><span class="ui-region-a" onClick={(e) => e.stopPropagation()}>{actions()}</span></Show>
      <Show when={fold()}><FoldIcon open={p.open !== false} /></Show>
    </div>
  );
}

/**
 * A large area of a screen (level 1): a contour with one cut corner, the title on its ledge,
 * then the body. Rows, tables and dividers stand in it, never another region. The fold's state
 * is the caller's; folded, only the head is drawn.
 */
export function Region(p: RegionHeadProps & { label?: string; children?: JSX.Element }) {
  return (
    <section class={["ui-region", p.open === false && "is-folded", p.class].filter(Boolean).join(" ")} aria-label={p.label}>
      <RegionHead title={p.title} seal={p.seal} meta={p.meta} actions={p.actions} open={p.open} onFold={p.onFold} hint={p.hint} />
      <Show when={p.open !== false}>{p.children}</Show>
    </section>
  );
}
