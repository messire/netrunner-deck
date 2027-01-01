import { For, Show, createEffect, onCleanup, type JSX } from "solid-js";
import { dock, dockTabs, pressedOutside, setDock, togglePin, toggleTab, type DockTab } from "../dock";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { IconButton, RegionHead, listenOutsidePress } from "../ui";

/** What a tab says besides its name: a plain count, and a mark with its words for each thing that needs the user. */
export interface TabNote { count: number; alarms?: { kind: "failed" | "input"; count: number; text: string }[] }

/** A press here is not "outside the panel": the strip and its grip, and what opens over the window. */
const INSIDE = ".dock,.side-grip,.notices,.veil,.menu,.ui-tip,[role=dialog],[role=menu]";

const tabs: Partial<Record<DockTab, HTMLButtonElement>> = {};
/** Closes the open panel; the focus goes back to its tab. */
function closePanel() {
  const t = dock().open;
  setDock({ ...dock(), open: null });
  if (t) tabs[t]?.focus();
}

/**
 * The window's right side (#74): the strip with its tabs, always there, and the open
 * panel at its left. `over`: the panel lies over the chat (no room beside it).
 */
export default function SideDock(p: { width: number; over: boolean; notes: Record<DockTab, TabNote>; children: (tab: DockTab) => JSX.Element }) {
  const name = (t: DockTab) => lexicon.sections[t];
  createEffect(() => {
    if (!dock().open) return;
    onCleanup(listenOutsidePress(window, (t) => !!t.closest?.(INSIDE), () => setDock(pressedOutside(dock(), p.over))));
  });
  const onKey = (e: KeyboardEvent) => {
    if (e.key !== "Escape" || e.defaultPrevented || (e.target as Element).closest("[role=dialog],[role=menu]")) return;
    e.preventDefault();
    e.stopPropagation();
    closePanel();
  };
  const label = (t: DockTab) => { const n = p.notes[t]; return `${name(t)} · ${[n.count, ...(n.alarms ?? []).map((a) => a.text)].join(" · ")}`; };
  return (
    <aside class="dock" classList={{ over: p.over && !!dock().open }}>
      <Show when={dock().open} keyed>{(t) => (
        <section id="dock-panel" class="dock-panel hacks" aria-label={name(t)} style={{ width: `${p.width}px` }} onKeyDown={onKey}><div class="ui-region dock-region">{p.children(t)}</div></section>
      )}</Show>
      <nav class="dock-strip" aria-label={wording.dock.strip}>
        <For each={dockTabs()}>{(t) => (
          <button ref={(el) => (tabs[t] = el)} type="button" class="dock-tab" classList={{ on: dock().open === t }} data-tab={t}
            aria-expanded={dock().open === t} aria-controls={dock().open === t ? "dock-panel" : undefined} aria-label={label(t)} title={label(t)}
            onClick={() => setDock(toggleTab(dock(), t))}>
            <DockGlyph tab={t} />
            <span class="dock-name">{name(t)}</span>
            <b class="dock-n">{p.notes[t].count}</b>
            <For each={p.notes[t].alarms}>{(a) => <b class={`dock-alarm ${a.kind}`}>{a.kind === "failed" ? "!" : "?"}{a.count > 99 ? "99+" : a.count}</b>}</For>
          </button>
        )}</For>
      </nav>
    </aside>
  );
}

/** The head of an open panel: its sign and name, the panel's own controls, pin and close. */
export function DockHead(p: { tab: DockTab; children?: JSX.Element }) {
  const pinned = () => dock().pinned[p.tab];
  return (
    <RegionHead title={<><DockGlyph tab={p.tab} /> {lexicon.sections[p.tab]}</>} actions={<>
      {p.children}
      <IconButton size="compact" variant={pinned() ? "secondary" : "quiet"} class="dock-pin" aria-pressed={pinned()} label={wording.dock.pin} title={pinned() ? wording.dock.unpinHint : wording.dock.pinHint}
        onClick={() => setDock(togglePin(dock(), p.tab))}><PinGlyph /></IconButton>
      <IconButton size="compact" variant="quiet" label={wording.dock.close} title={wording.dock.close}
        onClick={closePanel}>▶</IconButton>
    </>} />
  );
}

const GLYPHS: Record<DockTab, string> = {
  quickhacks: "M9.5 1 3 9h4l-1 6 7-8.5H8.8z",
  constructs: "M8 1.5 14 5v6l-6 3.5L2 11V5zM2 5l6 3.4L14 5M8 8.4v6.1",
  tasks: "M2 3.5 3.2 4.7 5.2 2.4M7.5 3.6H14M2 8.3 3.2 9.5 5.2 7.2M7.5 8.4H14M2 13.1 3.2 14.3 5.2 12M7.5 13.2H14",
};
/** QUICKHACKS a bolt, CONSTRUCTS a cube, tasks a list with ticks, in the text's colour. */
export function DockGlyph(p: { tab: DockTab }) {
  return (
    <svg class="dock-glyph" viewBox="0 0 16 16" width="16" height="16" fill={p.tab === "quickhacks" ? "currentColor" : "none"} stroke={p.tab === "quickhacks" ? "none" : "currentColor"} stroke-width="1.4" stroke-linejoin="round" aria-hidden="true">
      <path d={GLYPHS[p.tab]} />
    </svg>
  );
}

export function PinGlyph() {
  return <svg viewBox="0 0 12 12" width="12" height="12" fill="currentColor" aria-hidden="true"><path d="M3.5 1h5v1l-.8.6v2.6L9.5 7v1h-3v3L6 11.8 5.5 11V8h-3V7l1.8-1.8V2.6L3.5 2z" /></svg>;
}
