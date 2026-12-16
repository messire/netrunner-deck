/**
 * A popup (menu, palette) closes when a mouse press starts outside it. A capture listener
 * on the window, so it runs before anything under the pointer can swallow the press.
 * Returns what removes it.
 */
export function listenOutsidePress(target: Pick<Window, "addEventListener" | "removeEventListener">, inside: (t: Element) => boolean, onOutside: () => void): () => void {
  const down = (e: Event) => { if (!inside(e.target as Element)) onOutside(); };
  target.addEventListener("mousedown", down, true);
  return () => target.removeEventListener("mousedown", down, true);
}
