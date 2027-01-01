import { focusNow, nextTick, type Focusable, type Later } from "./focus";

/**
 * The keyboard and pointer rules of a modal dialog, without the DOM: `Dialog.tsx`
 * wires them to the page, `dialogRules.test.ts` drives them with fakes.
 */

/** The part of a key event the rules read and act on. */
export type KeyLike = Pick<KeyboardEvent, "key" | "preventDefault" | "stopPropagation"> & Partial<Pick<KeyboardEvent, "shiftKey" | "ctrlKey" | "target" | "isComposing" | "keyCode" | "repeat">>;

/**
 * The key belongs to an input method (IME) that is composing text: its Enter commits the
 * composition and its Esc cancels it, so the dialog leaves them alone. Chrome and WebKit
 * report a key that the IME takes with `keyCode` 229, also on the keydown that ends it.
 */
export const composing = (e: KeyLike) => !!e.isComposing || e.keyCode === 229;

/**
 * The auto-repeat of a held Enter. It often began before the dialog opened (on the button
 * that opened it), so it must not confirm it or press its focused button. Newlines in a
 * text area go on repeating: Enter where the dialog has no Enter of its own, else Shift+Enter.
 */
const heldEnter = (e: KeyLike, r: DialogKeyRules) =>
  e.key === "Enter" && !!e.repeat && !((e.target as Element | null | undefined)?.tagName === "TEXTAREA" && !e.ctrlKey && (!r.enter || !!e.shiftKey));

/** Enter on a button or a link is that one's own: the keyboard went there to press it (CANCEL), not to confirm the dialog. */
const ownEnter = (e: KeyLike) => !e.ctrlKey && /^(?:BUTTON|A|SUMMARY)$/.test((e.target as Element | null | undefined)?.tagName ?? "");

/**
 * Where a dialog listens for keys.
 * - `window`: a capture listener on the window. It sees every key first, also while
 *   focus sits in the terminal (xterm would otherwise swallow Esc).
 * - `box`: the box's own keydown: keys reach it only while focus is inside the box.
 */
export type DialogKeyScope = "window" | "box";

/**
 * Which keys stop at the dialog.
 * - `all`: none goes on to the elements below (the dialog owns the keyboard).
 * - `handled`: only the keys it acts on; others go on (typing in the dialog's own
 *   fields, and the app's own keys, still work as if it were not there).
 */
export type DialogKeyStop = "all" | "handled";

export interface DialogKeyRules {
  close: () => void;
  /** While true, Esc and the backdrop do not close (work that must not be left half done). */
  busy?: () => boolean;
  /** Enter. Return `false` to leave this Enter alone (Shift+Enter in a text area, Enter on a checkbox). */
  enter?: (e: KeyLike) => boolean | void;
  /** Any other key (arrows, digits). Return `true` when it was acted on. */
  other?: (e: KeyLike) => boolean | void;
  stop: DialogKeyStop;
}

/**
 * One key press against a dialog's rules: at most one action, Esc first; none while an
 * input method composes, none for the repeats of a held Enter.
 * An acted-on key has its default prevented (a declined Enter keeps it). Returns whether it was acted on.
 */
export function dialogKey(e: KeyLike, r: DialogKeyRules): boolean {
  let acted = false;
  if (composing(e)) {
    // Not ours: the IME acts on it.
  } else if (heldEnter(e, r)) {
    e.preventDefault(); acted = true;
  } else if (e.key === "Escape") {
    if (!r.busy?.()) { e.preventDefault(); acted = true; r.close(); }
  } else if (e.key === "Enter" && r.enter) {
    // A declined Enter keeps its default (a newline, a press of the focused button).
    if (!ownEnter(e) && r.enter(e) !== false) { e.preventDefault(); acted = true; }
  } else if (r.other) {
    if (r.other(e) === true) { e.preventDefault(); acted = true; }
  }
  if (acted || r.stop === "all") e.stopPropagation();
  return acted;
}

/**
 * A listener that reads the rules on every press, so props that change while the
 * dialog stays open (a new step, a busy flag) are honoured without a remount.
 */
export function dialogKeyHandler(rules: () => DialogKeyRules): (e: KeyLike) => boolean {
  return (e) => dialogKey(e, rules());
}

/** The window side of the `window` scope: a capture listener, and the function that removes it. */
export function listenWindowKeys(target: Pick<Window, "addEventListener" | "removeEventListener">, handler: (e: KeyboardEvent) => void): () => void {
  target.addEventListener("keydown", handler, true);
  return () => target.removeEventListener("keydown", handler, true);
}

/**
 * How the backdrop closes the dialog.
 * - `click`: a click on the veil (a click inside the box stops at the box).
 * - `press`: a mouse press that starts on the veil itself, so a text selection dragged
 *   out of a field and released on the veil does not close it.
 */
export type DialogDismiss = "click" | "press";

/** Whether this pointer event on the veil closes the dialog. Not the second one of a double click: that was meant for what opened the box. */
export function backdropCloses(how: DialogDismiss, e: { type: string; target: unknown; currentTarget: unknown; detail?: number }, busy: boolean): boolean {
  if (busy || (e.detail ?? 0) > 1) return false;
  if (how === "press") return e.type === "mousedown" && e.target === e.currentTarget;
  return e.type === "click";
}

/**
 * Where the keyboard starts.
 * - `now`: focus when the dialog mounts;
 * - `select`: focus and select the field's text (a value to replace);
 * - `next-tick`: focus once the current task is over (an element a child renders late).
 */
export type DialogFocus = "now" | "select" | "next-tick";

/** Puts the focus on the dialog's first element; returns what cancels a pending focus. */
export function focusInitial(el: () => Focusable | undefined | null, how: DialogFocus, later: Later = nextTick): () => void {
  if (how === "next-tick") return later(() => focusNow(el()));
  focusNow(el(), how === "select");
  return () => {};
}

/**
 * The heading's text when it is plain text followed by a crumb: the heading and the space
 * before the crumb as one text, so they are one text node as when each dialog wrote its
 * own heading. `null`: the heading is built of elements, or there is no crumb, and it is
 * inserted as it is (the space, if any, stands apart). Text split differently moves the
 * crumb by a fraction of a pixel.
 */
export function joinedHeading(title: unknown, crumb: boolean): string | null {
  return typeof title === "string" && crumb ? `${title} ` : null;
}
