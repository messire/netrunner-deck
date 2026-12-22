import { For, onCleanup, type JSX } from "solid-js";
import type { ControlSize } from "./Button";
import { choiceAfter } from "./list";

/** One choice of a ChoiceGroup. `id` is stable: the button stays the same node while its label or state changes. */
export interface ChoiceItem<T extends string = string> {
  id: T;
  label: string;
  /** Drawn instead of the label, which stays the accessible name (and the title, when there is none). */
  glyph?: () => JSX.Element;
  /** Not available now: it cannot be picked, keyboard and pointer pass it by. */
  disabled?: boolean;
  /** Why it is disabled (its title and accessible description). */
  reason?: string;
  /** A title for an available choice. */
  title?: string;
}

/**
 * One value out of a few, all shown at once (a radio group drawn as a row of
 * buttons): a setting that takes effect at once. ARIA radio group: one tab
 * stop (the checked choice, else the first available one); arrows (and Home /
 * End) move to the next available choice and pick it; Space or Enter picks the
 * focused one. A disabled choice uses `aria-disabled`, not `disabled`, so it
 * keeps its title and a checked one can still hold the tab stop and say why it
 * is not shown. `value` may be checked yet disabled (a stored preference this
 * build cannot show), or match no choice at all.
 *
 * Buttons are keyed by `id`: new labels or states (a lexicon or a theme switch)
 * update them in place, so the focused one keeps the focus.
 */
export function ChoiceGroup<T extends string>(p: {
  /** The group's accessible name. */
  label: string;
  items: readonly ChoiceItem<T>[];
  value: T | null;
  onChange: (id: T) => void;
  size?: ControlSize;
  /** The checked value is only shown, not chosen (e.g. a family's own lexicon): picking it still calls onChange. */
  inherited?: boolean;
}) {
  const els = new Map<T, HTMLButtonElement>();
  const ids = () => p.items.map((i) => i.id);
  const item = (id: T) => p.items.find((i) => i.id === id);
  const usable = (id: T) => !item(id)?.disabled;
  const stop = () => (p.value !== null && ids().includes(p.value) ? p.value : ids().find(usable) ?? ids()[0]);
  const pick = (id: T) => { if (usable(id) && (id !== p.value || p.inherited)) p.onChange(id); };

  const onKey = (e: KeyboardEvent, id: T) => {
    if (e.altKey || e.ctrlKey || e.metaKey) return;
    const next = choiceAfter(e.key, id, ids(), usable);
    if (next === null) return;
    e.preventDefault();
    e.stopPropagation();
    els.get(next)?.focus();
    pick(next);
  };

  return (
    <div class="ui-choice" role="radiogroup" aria-label={p.label}>
      <For each={ids()}>{(id) => {
        const it = () => item(id);
        onCleanup(() => els.delete(id));
        return (
          <button ref={(el) => els.set(id, el)} type="button" role="radio" aria-checked={p.value === id} tabindex={stop() === id ? 0 : -1}
            aria-disabled={it()?.disabled ? "true" : undefined} aria-label={it()?.glyph ? it()?.label : undefined} title={(it()?.disabled ? it()?.reason : it()?.title ?? (it()?.glyph ? it()?.label : undefined)) || undefined}
            class={`ui-shape ui-btn v-secondary${p.size === "compact" ? " ui-sm" : ""}${it()?.glyph ? " ui-sq" : ""}`}
            onClick={() => pick(id)} onKeyDown={(e) => onKey(e, id)}>{it()?.glyph?.() ?? it()?.label}</button>
        );
      }}</For>
    </div>
  );
}
