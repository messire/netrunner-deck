import { cursorAfter } from "../ui";

/** The keyboard of a menu whose rows are buttons: ↑↓ go round, Esc and Tab close it (the caller gives the focus back to what opened it). */
export function menuKeys(box: () => HTMLElement, onClose: () => void) {
  const items = () => [...box().querySelectorAll<HTMLElement>("[role^=menuitem]:not([aria-disabled=true])")];
  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Tab") { onClose(); return; }
    if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); onClose(); return; }
    const xs = items();
    const to = cursorAfter(e.key, xs.indexOf(document.activeElement as HTMLElement), xs.length, "wrap");
    if (to === null) return;
    e.preventDefault();
    xs[to]?.focus();
  };
  return { items, onKey };
}
