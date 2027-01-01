import { Show, children, createUniqueId, onCleanup, onMount, type JSX } from "solid-js";
import type { IconKey } from "../theme/icons";
import { Icon } from "./Icon";
import { backdropCloses, dialogKeyHandler, focusInitial, joinedHeading, listenWindowKeys, type DialogDismiss, type DialogFocus, type DialogKeyScope, type DialogKeyStop, type KeyLike } from "./dialogRules";
import { holdFocus } from "./modalFocus";

/** `wide`: the wizard form (lists, several fields). `auto`: as wide as its content. */
export type DialogSize = "auto" | "wide";
/** `over-panel`: above a full-window panel (Deck Config) that is itself over the app. */
export type DialogLayer = "app" | "over-panel";
/** What its answer means: `warning` ends or changes something that can be brought back, or waits for the user's decision; `danger` destroys. */
export type DialogTone = "neutral" | "warning" | "danger";
/** `split`: hint side and buttons side, even with no hint; `auto`: split only by a hint. */
export type DialogFooter = "auto" | "split";

export interface DialogProps {
  onClose: () => void;
  size?: DialogSize;
  layer?: DialogLayer;
  /**
   * The box's own layout class (its width, how its blocks stack). Placement only: never
   * colour, frame or font; those belong to the dialog.
   */
  class?: string;
  /** Colours the bar at the left and the sign. `danger` starts the keyboard on the button that does nothing. */
  tone?: DialogTone;
  /** The sign before the heading: what it is about. Left out: none, or the tone's triangle. */
  icon?: IconKey;
  /** Its name for assistive tech; left out, the heading names it. */
  label?: string;
  /** Closing is held off (Esc, backdrop) while true. */
  busy?: boolean;
  dismiss?: DialogDismiss;
  keys?: DialogKeyScope;
  keyStop?: DialogKeyStop;
  /** Enter; return `false` to leave this Enter alone. */
  onEnter?: (e: KeyLike) => boolean | void;
  /** Other keys (arrows, digits); return `true` when acted on. */
  onKey?: (e: KeyLike) => boolean | void;
  initialFocus?: () => HTMLElement | undefined;
  focus?: DialogFocus;
  /**
   * The heading (`.dlgt`). Plain text (a string) and the space before the crumb are written
   * as one text; anything else (elements, a list of parts) is inserted as it is, and the
   * space after it. The two split the text differently, which moves the crumb by a
   * fraction of a pixel: a dialog keeps the form it was drawn with.
   */
  title?: JSX.Element;
  /** Where it acts, after the heading, in small type. */
  crumb?: JSX.Element;
  /** Small text at the left of the footer (keys, what closing does). */
  hint?: JSX.Element;
  /**
   * `split`: the footer keeps its two sides (a spacer before the buttons) also without a
   * hint. A hint always splits it; without one and without `split` the buttons stand alone.
   */
  footer?: DialogFooter;
  /** The footer's buttons. Without them there is no footer. */
  actions?: JSX.Element;
  children?: JSX.Element;
}

/**
 * The app's modal dialog: the veil, the box with the bar of its tone, its heading over a divider,
 * its body, which scrolls when the window is too low for it, and its footer, and how it closes (Esc, backdrop) and takes the keyboard: Tab stays in it, and the focus
 * returns to what had it before (modalFocus.ts). Mount it through
 * `<Reveal as="window">`: the veil is the root and the box its first child.
 */
export function Dialog(p: DialogProps) {
  const busy = () => !!p.busy;
  const onKey = dialogKeyHandler(() => ({ close: () => p.onClose(), busy, enter: p.onEnter, other: p.onKey, stop: p.keyStop ?? "handled" }));
  const keys = p.keys ?? "window";
  const dismiss = p.dismiss ?? "click";
  let box: HTMLDivElement | undefined;
  const heading = createUniqueId();
  const tone = () => p.tone ?? "neutral";
  /** In the footer, the first that does not destroy. */
  const safe = () => box?.querySelector<HTMLElement>(":scope > .dlga .ui-btn:not(.v-danger):not(:disabled)");
  holdFocus(() => box);
  onMount(() => {
    if (keys === "window") onCleanup(listenWindowKeys(window, onKey));
    const first = p.initialFocus ?? (tone() === "danger" ? safe : null);
    if (first) onCleanup(focusInitial(first, p.focus ?? "now"));
  });
  const close = (e: MouseEvent) => { if (backdropCloses(dismiss, e, busy())) p.onClose(); };
  const hint = children(() => p.hint);
  const title = children(() => p.title);
  const crumb = children(() => p.crumb);
  const actions = children(() => p.actions);
  const joined = () => joinedHeading(p.title, crumb() !== undefined);
  const head = () => joined() ?? title();
  const sign = (): IconKey | undefined => p.icon ?? (tone() === "neutral" ? undefined : "state.warning");
  return (
    <div class={p.layer === "over-panel" ? "veil addhost-veil" : "veil"} onClick={dismiss === "click" ? close : undefined} onMouseDown={dismiss === "press" ? close : undefined}>
      <div ref={box} class={["dlgbox", `t-${tone()}`, p.size === "wide" && "wiz", p.class].filter(Boolean).join(" ")} role={tone() === "danger" ? "alertdialog" : "dialog"} aria-modal="true" aria-label={p.label} aria-labelledby={p.label ? undefined : heading}
        onClick={dismiss === "click" ? (e) => e.stopPropagation() : undefined} onKeyDown={keys === "box" ? onKey : undefined}>
        <Show when={title() !== undefined}><div class="dlgt"><Show when={sign()}>{(k) => <Icon name={k()} />}</Show><div id={heading}>{head()}<Show when={crumb() !== undefined}><Show when={joined() === null}>{" "}</Show><span class="crumb">{crumb()}</span></Show></div></div></Show>
        <div class="dlgb">{p.children}</div>
        <Show when={actions() !== undefined}>
          <div class="dlga"><Show when={hint() !== undefined}><span class="micro">{hint()}</span></Show><Show when={hint() !== undefined || p.footer === "split"}><span class="sp" /></Show>{actions()}</div>
        </Show>
      </div>
    </div>
  );
}
