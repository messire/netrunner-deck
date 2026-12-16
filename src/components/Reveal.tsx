import { Show, children, createComputed, createEffect, createMemo, createRoot, on, type Accessor, type JSX } from "solid-js";
import { effectOn, reducedMotion } from "../theme/engine";

/**
 * `<Show>` that opens and closes smoothly:
 * - `fold` (default): grows to its height, its children fade in;
 * - `menu` / `up`: a popup unrolls from its top / bottom edge;
 * - `veil`: a full-window backdrop fades, the box in it unrolls;
 * - `window`: a dialog boots up: dot, line, rectangle, flicker, its blocks, its text;
 * - `side`: a side panel slides out of its right edge.
 *
 * Only a change of `when` is animated, never the first render. The content is
 * disposed at once on closing (no key handlers linger); only its dead, inert
 * DOM stays on screen until the closing animation ends.
 *
 * Motion policy: reduced motion (read live from the engine) animates nothing.
 * The `window` boot (beam, flicker, scan) is the theme's `reveal` effect: without
 * it a window opens and closes like `veil`, and if it goes off while a window is
 * booting, that boot ends at once (its beam removed, its animations finished).
 */
type Motion = "fold" | "menu" | "up" | "veil" | "window" | "side";

const OPEN = "cubic-bezier(.2,.7,.2,1)";
const CLOSE = "cubic-bezier(.4,0,.2,1)";

/** A window's phases, ms from its opening. */
const BOOT = { line: 260, wide: 400, flicker: 540, blocks: 660, text: 860, scan: 300 };
const CLOSE_MS = 420;

/** The glowing dot that becomes a line, then the window's rectangle (and back on closing), and the line that scans its text. */
function beam(veil: HTMLElement, win: HTMLElement, closing: boolean) {
  veil.querySelector(":scope > .rv-beam")?.remove();
  const box = document.createElement("div");
  box.className = "rv-beam";
  const r = win.getBoundingClientRect();
  Object.assign(box.style, { left: `${r.left}px`, top: `${r.top}px`, width: `${r.width}px`, height: `${r.height}px` });
  const shape = box.appendChild(document.createElement("i"));
  veil.append(box);
  const dot = "inset(calc(50% - 3px) calc(50% - 3px))", line = "inset(0 calc(50% - 1px))", full = "inset(0 0)";
  if (closing) {
    shape.animate([
      { clipPath: full, opacity: 0 }, { clipPath: full, opacity: 0.25, offset: 0.25 }, { clipPath: line, opacity: 1, offset: 0.5 },
      { clipPath: dot, opacity: 1, offset: 0.8 }, { clipPath: dot, opacity: 0 },
    ], { duration: CLOSE_MS, fill: "forwards" });
    return;
  }
  const end = BOOT.blocks;
  shape.animate([
    ...[1, 0.1, 1, 0.1].map((opacity, i) => ({ clipPath: dot, opacity, offset: (i * 65) / end, easing: "steps(1)" })),
    { clipPath: dot, opacity: 1, offset: BOOT.line / end, easing: OPEN },
    { clipPath: line, opacity: 1, offset: BOOT.wide / end, easing: OPEN },
    { clipPath: full, opacity: 0.25, offset: BOOT.flicker / end },
    { clipPath: full, opacity: 0 },
  ], { duration: end, fill: "forwards" });
  const scan = box.appendChild(document.createElement("b"));
  scan.animate([{ top: "0", opacity: 0.8 }, { top: "100%", opacity: 0.8 }], { delay: BOOT.text, duration: BOOT.scan + 60 }).onfinish = () => box.remove();
}

/** Veils that have played a window boot (or shutdown); forgotten once out of the page. */
const booting = new Set<HTMLElement>();
/** Ends every window boot now: the beam goes, the animations jump to their end (a closing one then removes its window). */
function settleWindows() {
  for (const veil of [...booting]) {
    booting.delete(veil);
    if (!veil.isConnected) continue;
    veil.querySelector(":scope > .rv-beam")?.remove();
    for (const a of veil.getAnimations({ subtree: true })) a.finish();
  }
}
if (typeof window !== "undefined") {
  const dispose = createRoot((d) => { createEffect(on(() => effectOn("reveal"), (v) => { if (!v) settleWindows(); }, { defer: true })); return d; });
  if (import.meta.hot) import.meta.hot.dispose(dispose);
}

function playWindow(veil: HTMLElement, closing: boolean): Animation {
  for (const v of booting) if (!v.isConnected) booting.delete(v);
  booting.add(veil);
  const win = veil.firstElementChild as HTMLElement;
  beam(veil, win, closing);
  if (closing) {
    // The content blinks out, the frame follows the rectangle down to the line.
    for (const c of win.children) c.animate([{ opacity: 1 }, { opacity: 0.2 }, { opacity: 0.8 }, { opacity: 0 }], { duration: CLOSE_MS / 4, easing: "steps(1)", fill: "forwards" });
    win.animate([{ clipPath: "inset(0 0)" }, { clipPath: "inset(0 50%)" }], { delay: CLOSE_MS / 4, duration: CLOSE_MS / 4, fill: "forwards" });
    return veil.animate([{ opacity: 1 }, { opacity: 1, offset: 0.8 }, { opacity: 0 }], { duration: CLOSE_MS, fill: "forwards" });
  }
  const late = (n: Element, frames: Keyframe[], delay: number, duration: number, easing = "linear") => n.animate(frames, { delay, duration, easing, fill: "backwards" });
  // The frame: opens with the rectangle, then flickers.
  late(win, [{ clipPath: "inset(0 50%)" }, { clipPath: "inset(0 0)" }], BOOT.wide, BOOT.flicker - BOOT.wide, OPEN);
  late(win, [0.3, 1, 0.2, 0.9, 0.5, 1].map((opacity) => ({ opacity })), BOOT.flicker, BOOT.blocks - BOOT.flicker, "steps(1)");
  // Its blocks, one after another (those of a column inside it too).
  const blocks = [...win.children].flatMap((c) => (c.matches(".pnav,.pbody") ? [c, ...c.children] : [c])).filter((c) => c.getClientRects().length);
  blocks.forEach((c, i) => late(c, [{ opacity: 0 }, { opacity: 1 }], BOOT.blocks + (i / blocks.length) * (BOOT.text - BOOT.blocks), 90));
  // Text and controls: a stepped scan from the top down.
  const r = win.getBoundingClientRect();
  const leaf = (n: Element): Element[] =>
    n.matches("button,input,textarea,select,img,svg") || [...n.childNodes].some((t) => t.nodeType === Node.TEXT_NODE && t.textContent?.trim()) ? [n] : [...n.children].flatMap(leaf);
  for (const n of leaf(win)) {
    const y = (n.getBoundingClientRect().top - r.top) / r.height;
    late(n, [{ clipPath: "inset(0 100% 0 0)" }, { clipPath: "inset(0 0 0 0)" }], BOOT.text + Math.min(1, Math.max(0, y)) * BOOT.scan, 180, "steps(6)");
  }
  return veil.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 120 });
}

function play(el: HTMLElement, as: Motion, closing: boolean): Animation {
  if (as === "window") {
    if (effectOn("reveal")) return playWindow(el, closing);
    as = "veil";
  }
  const ms = as === "fold" || as === "side" ? [450, 300] : [250, 180];
  const run = (n: Element, from: Keyframe, to: Keyframe = {}) =>
    n.animate(closing ? [to, from] : [from, to], { duration: ms[closing ? 1 : 0], easing: closing ? CLOSE : OPEN, fill: closing ? "forwards" : "none" });
  if (as === "side") return run(el, { clipPath: "inset(0 0 0 100%)", opacity: 0 }, { clipPath: "inset(0)" });
  if (as === "veil") {
    if (el.firstElementChild) run(el.firstElementChild, { scale: "1 .9" });
    return run(el, { opacity: 0 });
  }
  if (as !== "fold") {
    const transformOrigin = as === "up" ? "bottom" : "top";
    return run(el, { opacity: 0, scale: "1 .8", transformOrigin }, { transformOrigin });
  }
  // Something that scrolls by itself keeps its own overflow.
  const clip: Keyframe = getComputedStyle(el).overflowY === "visible" ? { overflowY: "clip" } : {};
  const height = `${el.offsetHeight}px`;
  for (const c of el.children) run(c, { opacity: 0, translate: "0 3px" });
  return run(el, {
    height: "0px", minHeight: "0px", opacity: 0, marginTop: "0px", marginBottom: "0px",
    paddingTop: "0px", paddingBottom: "0px", borderTopWidth: "0px", borderBottomWidth: "0px", ...clip,
  }, { height, minHeight: "0px", ...clip });
}

export default function Reveal<T>(p: {
  when: T | undefined | null | false;
  as?: Motion;
  /** True while a change must not be animated (data still loading). */
  still?: () => boolean;
  children: JSX.Element | ((item: Accessor<NonNullable<T>>) => JSX.Element);
}) {
  const open = createMemo(() => !!p.when);
  const nodes = children(() => <Show when={p.when}>{p.children as JSX.Element}</Show>);
  const as = () => p.as ?? "fold";
  const quiet = () => p.still?.() || reducedMotion();
  let live: HTMLElement[] = [];
  let leaving: HTMLElement[] = [];
  let was = open();

  // Runs before Solid takes the closed content out of the page: remember where it was, put it back to fade out.
  createComputed(on(open, (o) => {
    if (o || quiet()) return;
    const spots = live.filter((el) => el.parentElement).map((el) => ({
      el, parent: el.parentElement!, next: el.nextSibling, box: el.getBoundingClientRect(),
      scrolled: [el, ...el.querySelectorAll("*")].filter((n) => n.scrollTop).map((n) => [n, n.scrollTop] as const),
    }));
    queueMicrotask(() => {
      for (const { el, parent, next, box, scrolled } of spots.reverse()) {
        if (!parent.isConnected || el.isConnected) continue;
        parent.insertBefore(el, next?.parentNode === parent ? next : null);
        el.inert = true;
        // A side panel's room is already given away: it leaves from above.
        if (as() === "side") Object.assign(el.style, { position: "fixed", left: `${box.left}px`, top: `${box.top}px`, width: `${box.width}px`, height: `${box.height}px` });
        for (const [n, top] of scrolled) n.scrollTop = top;
        leaving.push(el);
        play(el, as(), true).onfinish = () => { el.remove(); leaving = leaving.filter((x) => x !== el); };
      }
    });
  }, { defer: true }));

  createEffect(() => {
    live = nodes.toArray().filter((n): n is HTMLElement => n instanceof HTMLElement);
    const opened = open() && !was;
    was = open();
    if (!opened) return;
    leaving.forEach((el) => el.remove());
    leaving = [];
    // After the content's own onMount (menus measure themselves there).
    if (!quiet()) queueMicrotask(() => live.forEach((el) => el.isConnected && play(el, as(), false)));
  });

  return nodes as unknown as JSX.Element;
}
