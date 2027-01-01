import { createSignal, onCleanup } from "solid-js";
import { nextTick, type Later } from "./focus";
import { listenWindowKeys } from "./dialogRules";

/**
 * The keyboard's place in a modal surface (Dialog, the palette, Deck Config): Tab stays in the
 * box on top, and when the box goes the focus returns to what had it before (#36). The rules
 * take the page as arguments, so `modalFocus.test.ts` drives them with fakes.
 */

/** Something that had the focus and may get it back. */
export interface Holder { focus(): void; isConnected: boolean }

/**
 * Where Tab goes among `count` stops, from the one at `at` (-1: the focus is outside them).
 * `null`: the next stop is in the box, the browser moves there itself.
 */
export function tabTo(count: number, at: number, back: boolean): number | null {
  if (!count) return -1;
  if (at < 0) return back ? count - 1 : 0;
  if (back) return at === 0 ? count - 1 : null;
  return at === count - 1 ? 0 : null;
}

/**
 * The open modal surfaces, the last opened on top. `active` is what has the focus now
 * (`null`: nothing, it was lost with the element that had it).
 */
export function modalStack<T extends Holder>(active: () => T | null, later: Later = nextTick) {
  const open: object[] = [];
  /** Who a surface closed in this very task owes the focus to: the one opened in its place owes it on. */
  let owed: T | null = null;
  return {
    /** Call before the surface takes the focus. */
    enter() {
      const me = {};
      const opener = active() ?? owed;
      open.push(me);
      return {
        onTop: () => open[open.length - 1] === me,
        /** Later, and only when nothing else took the focus: what the closing did (a command, another box) wins. */
        leave() {
          const i = open.indexOf(me);
          if (i < 0) return;
          const under = open[i - 1];
          open.splice(i, 1);
          if (!opener) return;
          owed = opener;
          later(() => {
            if (owed === opener) owed = null;
            if ((!open.length || open[open.length - 1] === under) && active() === null && opener.isConnected) opener.focus();
          });
        },
      };
    },
  };
}

const focused = (): HTMLElement | null => {
  const el = document.activeElement;
  return el instanceof HTMLElement && el !== document.body && el.isConnected ? el : null;
};
const stack = modalStack(focused);

const STOPS = "a[href],button,input,select,textarea,summary,[tabindex],[contenteditable=true]";
/** What Tab stops at in `box`, in page order (of a radio group its checked button alone, as in the browser). */
function stopsIn(box: HTMLElement): HTMLElement[] {
  const all = [...box.querySelectorAll<HTMLElement>(STOPS)].filter((el) =>
    el.tabIndex >= 0 && !el.matches(":disabled") && !el.closest("[inert]") && el.getClientRects().length > 0 && getComputedStyle(el).visibility !== "hidden");
  const checked = new Set(all.filter((el): el is HTMLInputElement => el instanceof HTMLInputElement && el.type === "radio" && el.checked).map((el) => el.name));
  return all.filter((el) => !(el instanceof HTMLInputElement && el.type === "radio" && !el.checked && checked.has(el.name)));
}

const [surfaces, setSurfaces] = createSignal(0);
/** Whether a dialog, the palette or Deck Config lies over the page. */
export const modalOpen = () => surfaces() > 0;

/** Keeps the keyboard in a modal surface while its component lives. Call in the component's body. */
export function holdFocus(box: () => HTMLElement | undefined): void {
  // Compiled to strings in the tests: no page, nothing to hold.
  if (typeof document === "undefined") return;
  const me = stack.enter();
  setSurfaces((n) => n + 1);
  const off = listenWindowKeys(window, (e) => {
    const el = box();
    if (e.key !== "Tab" || e.defaultPrevented || e.ctrlKey || e.altKey || e.metaKey || !el || !me.onTop()) return;
    const now = focused();
    // A menu opened from the box lies beside it in the page.
    if (now && !el.contains(now) && now.closest(".menu,[role=menu]")) return;
    const stops = stopsIn(el);
    const to = tabTo(stops.length, now ? stops.indexOf(now) : -1, e.shiftKey);
    if (to === null) return;
    e.preventDefault();
    // What has the focus behind the box, a terminal for one, must not take the Tab too.
    e.stopPropagation();
    stops[to]?.focus();
  });
  onCleanup(() => { off(); me.leave(); setSurfaces((n) => n - 1); });
}
