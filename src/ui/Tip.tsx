import { Show, createEffect, createSignal, createUniqueId, on, onCleanup, type JSX } from "solid-js";
import { Portal } from "solid-js/web";
import { listenWindowKeys } from "./dialogRules";
import { placeTip, type TipSide } from "./tipPlace";

/** The pointer rests this long on a thing before its tip opens (ms); the keyboard focus opens it at once. */
const REST_MS = 350;

/**
 * One tooltip shared by a group of things (a list's rows, a chat's headers):
 * `on(value)` gives the handlers of one of them, `view` draws the open tip.
 * Opens on pointer rest and on keyboard focus; closes on leave, blur, a
 * press, scrolling and Esc. It is only read, never clicked: what can be done
 * with the thing is in its menu.
 */
export function createTip<T>() {
  const id = `tip-${createUniqueId()}`;
  const [open, setOpen] = createSignal<{ value: T; anchor: HTMLElement; focus: boolean } | null>(null);
  let timer: number | undefined;
  const hide = () => { clearTimeout(timer); setOpen(null); };
  const show = (value: T, anchor: HTMLElement, focus: boolean) => { clearTimeout(timer); setOpen({ value, anchor, focus }); };
  onCleanup(() => clearTimeout(timer));
  createEffect(on(open, (o) => {
    if (!o) return;
    onCleanup(listenWindowKeys(window, (e) => {
      if (e.key !== "Escape") return;
      // Under the pointer it only goes; opened by the focus, this Esc was for it.
      if (o.focus) { e.preventDefault(); e.stopPropagation(); }
      hide();
    }));
    const gone = () => hide();
    window.addEventListener("scroll", gone, true);
    window.addEventListener("resize", gone);
    onCleanup(() => { window.removeEventListener("scroll", gone, true); window.removeEventListener("resize", gone); });
  }));
  /** `wanted`: asked when it is about to open (a title that is not cut needs none). */
  const handlers = (value: T, wanted?: (el: HTMLElement) => boolean) => ({
    onPointerEnter: (e: PointerEvent & { currentTarget: HTMLElement }) => {
      const el = e.currentTarget;
      if (e.pointerType === "touch" || open()?.focus) return;
      clearTimeout(timer);
      timer = window.setTimeout(() => { if (el.isConnected && (!wanted || wanted(el))) show(value, el, false); }, REST_MS);
    },
    onPointerLeave: () => { if (!open()?.focus) hide(); },
    onPointerDown: hide,
    onContextMenu: hide,
    onFocusIn: (e: FocusEvent & { currentTarget: HTMLElement; target: Element }) => {
      if (e.target.matches(":focus-visible") && (!wanted || wanted(e.currentTarget))) show(value, e.currentTarget, true);
    },
    onFocusOut: (e: FocusEvent & { currentTarget: HTMLElement }) => { if (!e.currentTarget.contains(e.relatedTarget as Node | null)) hide(); },
  });
  return {
    id, show, hide, handlers,
    /** The id for `aria-describedby` while this value's tip is open. */
    describes: (value: T) => (open()?.value === value ? id : undefined),
    /** `beside`: the tip goes beside this block round the anchor (a grid), so it covers none of the anchor's neighbours. */
    view: (side: TipSide, body: (value: T) => JSX.Element, beside?: string) => (
      <Show when={open()} keyed>{(o) => (
        <Portal>
          <div id={id} role="tooltip" class="ui-tip ui-pop" ref={(el) => queueMicrotask(() => {
            const a = o.anchor.getBoundingClientRect();
            const block = (beside ? o.anchor.closest(beside) : null)?.getBoundingClientRect() ?? a;
            const at = placeTip({ left: block.left, width: block.width, top: a.top, height: a.height }, { width: el.offsetWidth, height: el.offsetHeight }, { width: window.innerWidth, height: window.innerHeight }, side);
            el.style.left = `${at.left}px`; el.style.top = `${at.top}px`; el.style.visibility = "visible";
          })}>{body(o.value)}</div>
        </Portal>
      )}</Show>
    ),
  };
}
