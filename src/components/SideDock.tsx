import { For, Show, createEffect, onCleanup, type JSX } from "solid-js";
import { dock, dockTabs, pressedOutside, setDock, togglePin, toggleTab, type DockTab } from "../dock";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { Icon, IconButton, RegionHead, listenOutsidePress } from "../ui";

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
export default function SideDock(p: { width: number; over: boolean; /** resizes the open panel */ grip: JSX.Element; notes: Record<DockTab, TabNote>; children: (tab: DockTab) => JSX.Element }) {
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
        <section id="dock-panel" class="dock-panel hacks" aria-label={name(t)} style={{ width: `${p.width}px` }} onKeyDown={onKey}><div class="ui-region is-bare dock-region">{p.children(t)}<i class="dock-rest" aria-hidden="true" /></div></section>
      )}</Show>
      <Show when={dock().open}>{p.grip}</Show>
      <nav class="dock-strip" aria-label={wording.dock.strip}>
        <For each={dockTabs()}>{(t) => (
          <button ref={(el) => (tabs[t] = el)} type="button" class="dock-tab" classList={{ on: dock().open === t }} data-tab={t}
            aria-expanded={dock().open === t} aria-controls={dock().open === t ? "dock-panel" : undefined} aria-label={label(t)} title={label(t)}
            onClick={() => setDock(toggleTab(dock(), t))}>
            <Icon name={`nav.${t}`} />
            <span class="dock-name">{name(t)}</span>
            <b class="dock-n">{p.notes[t].count}</b>
            <For each={p.notes[t].alarms}>{(a) => <b class={`dock-alarm ${a.kind}`}><Icon name={`state.${a.kind}`} />{a.count > 99 ? "99+" : a.count}</b>}</For>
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
    <RegionHead title={<><Icon name={`nav.${p.tab}`} /> {lexicon.sections[p.tab]}</>} actions={<>
      {p.children}
      <IconButton size="compact" variant={pinned() ? "secondary" : "quiet"} class="dock-pin" aria-pressed={pinned()} label={wording.dock.pin} title={pinned() ? wording.dock.unpinHint : wording.dock.pinHint}
        onClick={() => setDock(togglePin(dock(), p.tab))}><Icon name="action.pin" /></IconButton>
      <IconButton size="compact" variant="quiet" label={wording.dock.close} title={wording.dock.close}
        onClick={closePanel}><Icon name="action.hide" /></IconButton>
    </>} />
  );
}
