import { For, Index, Show, createComputed, createEffect, createMemo, createSignal, onCleanup, onMount, untrack } from "solid-js";
import type { AgentStatus, Pane, Tab, Tree } from "../api";
import Glitch from "./Glitch";
import { kept } from "../kept";
import { revealAt } from "../nav";
import { stateOf } from "../orchestra";
import { choiceAfter, focusSoon, Icon, RUN_STATE, StateIcon } from "../ui";
import { lexicon, runState } from "../lexicon";
import { wording } from "../lexicon/copy";

/** One tab as the strip shows it. */
interface TabItem { tab_id: string; pane?: string; label: string; agent: string; name: string; status: AgentStatus; on: boolean }
const EDGE = { l: "‹", r: "›" };
/** A state's sign on a tab and in the pulse. */
const markOf = (s: AgentStatus) => RUN_STATE[stateOf(s, false)];
type Press = MouseEvent & { currentTarget: HTMLElement };

/** How much of the strip's end fades where more is hidden (`--tab-fade` in tabs.css), px. */
const FADE = 28;
/** The longest name a tab shows whole (tabs.css), px. */
const NAME_MAX = 236;

/** A mouse press leaves no focus behind: a later Space or Enter must not press the tab again. */
const letGo = (e: Press) => e.currentTarget.blur();

export default function TabBar(p: {
  tree?: Tree;
  selectedPane: string | null;
  onSelectPane: (id: string) => void;
  onTabMenu: (e: MouseEvent, tab: Tab) => void;
  /** A context menu is open: the keyboard is the menu's. */
  menuOpen: boolean;
  onNewTab: (workspaceId: string) => void;
  /** The session on screen is bookmarked. */
  marked: boolean;
  onMark: (id: string) => void;
  /** Name of the session shown before this one; null: there is none. */
  back: string | null;
  onBack: () => void;
  /** Another session that finished or waits for the user. */
  offer: { pane: string; kind: "done" | "request"; name: string } | null;
  onOffer: (id: string) => void;
  onDropOffer: () => void;
}) {
  const workspaceId = () => p.tree?.panes.find((x) => x.pane_id === p.selectedPane)?.workspace_id ?? null;
  // Kept between refreshes: the focus and the scroll offset are on these nodes.
  const tabs = kept<TabItem>(() => {
    const t = p.tree;
    const ws = workspaceId();
    if (!t || !ws) return [];
    const inTab = new Map<string, Pane[]>();
    for (const x of t.panes) if (x.workspace_id === ws) (inTab.get(x.tab_id) ?? inTab.set(x.tab_id, []).get(x.tab_id)!).push(x);
    return t.tabs
      .filter((tab) => tab.workspace_id === ws)
      .map((tab) => {
        const panes = inTab.get(tab.tab_id) ?? [];
        const agent = panes.find((x) => x.agent);
        const kind = agent ? `${(agent.display_agent ?? agent.agent ?? "").toUpperCase()}` : "";
        return { tab_id: tab.tab_id, pane: (agent ?? panes[0])?.pane_id, label: kind ? `${kind} · ${tab.label}` : tab.label, name: tab.label, agent: kind, status: tab.agent_status, on: panes.some((x) => x.pane_id === p.selectedPane) };
      });
  }, "tab_id");
  const ids = createMemo(() => tabs().map((t) => t.tab_id));
  const active = createMemo(() => tabs().find((t) => t.on)?.tab_id ?? null);

  let strip!: HTMLDivElement, bar!: HTMLDivElement, nav!: HTMLDivElement;
  // The whole tabs do not fit together: only then are their names cut. Asked of the whole sizes, which the
  // answer does not change (a hidden agent's word keeps its own), so it never flips back by itself.
  const [tight, setTight] = createSignal(false);
  const fit = () => {
    const all = [...strip.children] as HTMLElement[];
    const whole = all.reduce((sum, el) => {
      const n = el.querySelector<HTMLElement>(".tab-n")!;
      return sum + el.offsetWidth - n.offsetWidth + Math.min(NAME_MAX, [...n.children].reduce((w, x) => w + x.scrollWidth, 0)) + parseFloat(getComputedStyle(el).marginRight);
    }, 0);
    const beside = [...bar.children].filter((el) => el !== strip).reduce((w, el) => w + (el as HTMLElement).offsetWidth, 0);
    setTight(whole > bar.clientWidth - beside - parseFloat(getComputedStyle(bar).paddingLeft));
  };
  // More tabs before or after what is seen: that side fades and has its arrow.
  const [more, setMore] = createSignal({ l: false, r: false }, { equals: (a, b) => a.l === b.l && a.r === b.r });
  const edges = () => setMore({ l: strip.scrollLeft > 1, r: strip.scrollLeft < strip.scrollWidth - strip.clientWidth - 1 });
  const els = new Map<string, HTMLElement>();
  /** Scrolls the strip, and nothing else, to a tab. */
  const reveal = (id: string | null) => {
    const el = id === null ? undefined : els.get(id);
    if (!el) return;
    const a = el.getBoundingClientRect(), b = strip.getBoundingClientRect();
    const left = a.left - b.left + strip.scrollLeft;
    // With room for the fade beside it, unless it is the last one there.
    const wide = a.width + 2 * FADE > strip.clientWidth ? 0 : FADE;
    strip.scrollLeft = Math.max(0, revealAt(left - wide, a.width + 2 * wide, strip.scrollLeft, strip.clientWidth));
    edges();
  };
  const focusTab = (id: string) => { els.get(id)?.focus({ preventScroll: true }); reveal(id); };

  // The shown session's tab comes into view when it changes, when the list does (a tab before it
  // came, went or was renamed) and when the room or its own size does (the window, BACK, an offer,
  // a theme's type). A refresh that changes nothing leaves the strip where the user scrolled it.
  const names = createMemo(() => JSON.stringify(tabs().map((t) => [t.tab_id, t.label])));
  createEffect(() => { names(); fit(); });
  createEffect(() => { names(); tight(); reveal(active()); });
  onMount(() => {
    const ro = new ResizeObserver(() => { fit(); reveal(active()); });
    for (const el of [strip, bar, nav]) ro.observe(el);
    createEffect(() => {
      const el = els.get(active() ?? "");
      if (!el) return;
      ro.observe(el);
      onCleanup(() => ro.unobserve(el));
    });
    onCleanup(() => ro.disconnect());
  });

  // One Tab stop: the tab the arrows are on, else the shown session's.
  const [focused, setFocused] = createSignal<string | null>(null);
  const stop = () => focused() ?? active();
  // The focused tab was closed: the keyboard goes on to the one beside it (read before its node leaves).
  createComputed<string[]>((was) => {
    const now = ids();
    const at = was.indexOf(untrack(focused) ?? "");
    if (at >= 0 && !now.includes(was[at])) {
      const near = [...was.slice(at + 1), ...was.slice(0, at).reverse()].find((id) => now.includes(id));
      setFocused(null);
      if (near) queueMicrotask(() => { if (document.activeElement === document.body) focusTab(near); });
    }
    return now;
  }, []);

  const onKey = (e: KeyboardEvent) => {
    const press = e.key === "Enter" || e.key === " ";
    // A held key presses once; under an open menu nothing here is pressed.
    if (press && (e.repeat || p.menuOpen)) e.preventDefault();
    const at = focused();
    if (press || at === null || p.menuOpen || e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || e.key === "ArrowUp" || e.key === "ArrowDown") return;
    const next = choiceAfter(e.key, at, ids(), () => true);
    if (next === null) return;
    e.preventDefault();
    focusTab(next);
  };
  const onWheel = (e: WheelEvent) => {
    if (e.ctrlKey) return;
    const was = strip.scrollLeft;
    strip.scrollLeft += Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY;
    if (strip.scrollLeft !== was) e.preventDefault();
  };
  const menu = (e: Press, id: string) => {
    e.preventDefault();
    if (e.button === 2) letGo(e);
    const tab = p.tree?.tabs.find((t) => t.tab_id === id);
    if (tab) p.onTabMenu(e, tab);
  };

  return (
    <div class="tabs" classList={{ tight: tight() }} ref={bar} onKeyDown={onKey}>
      <i class="tab-edge l" classList={{ on: more().l }} aria-hidden="true">{EDGE.l}</i>
      <div class="tab-list" classList={{ "more-l": more().l, "more-r": more().r }} ref={strip} role="tablist" aria-label={wording.nav.tabs} onWheel={onWheel} onScroll={edges}>
        <For each={tabs()}>{(t) => {
          const name = () => `${t.label} · ${runState(t.status)}`;
          onCleanup(() => els.delete(t.tab_id));
          return (
            <button type="button" role="tab" ref={(el) => els.set(t.tab_id, el)} class={`tab ${t.on ? "on" : ""}`}
              aria-selected={t.on} aria-label={name()} title={`${name()}\n${wording.nav.tabHint}`} tabindex={stop() === t.tab_id ? 0 : -1}
              onFocus={() => setFocused(t.tab_id)} onBlur={() => setFocused(null)}
              onClick={(e) => { if (e.detail > 0) letGo(e); if (t.pane) p.onSelectPane(t.pane); }}
              onContextMenu={(e) => menu(e, t.tab_id)}>
              <i class="tab-seal" aria-hidden="true" /><Show when={t.on} fallback={<StateIcon state={markOf(t.status)} />}><Icon name={`state.${markOf(t.status)}`} /></Show><span class="tab-n"><Show when={t.agent}><span class="tab-a">{t.agent}</span><span class="tab-sep"> · </span></Show><span class="tab-w">{t.name.toUpperCase()}</span></span>
            </button>
          );
        }}</For>
      </div>
      <i class="tab-edge r" classList={{ on: more().r }} aria-hidden="true">{EDGE.r}</i>
      <Show when={workspaceId()}>{(id) => (
        <button type="button" class="tab add" aria-label={wording.nav.newTab} title={wording.nav.newTabHint}
          onClick={(e) => { if (e.detail > 0) letGo(e); p.onNewTab(id()); }}><Icon name="action.add" /></button>
      )}</Show>
      <div class="tab-nav" ref={nav}>
        <Show when={p.offer}>{(o) => (
          <span class={`nav-offer ${o().kind}`}>
            <button class="nav-b" title={wording.nav.offerHint(o().name)} aria-label={wording.nav.offerHint(o().name)} onClick={() => p.onOffer(o().pane)}><StateIcon state={o().kind === "request" ? "input" : "done"} /><span class="nm">{o().name}</span><Icon name="action.right" /></button>
            <button class="nav-b x" title={wording.nav.dropOffer} aria-label={wording.nav.dropOffer} onClick={(e) => { p.onDropOffer(); if (e.detail === 0) focusSoon(() => els.get(active() ?? "")); }}><Icon name="action.close" /></button>
          </span>
        )}</Show>
        <Show when={p.back !== null}>
          <button class="nav-b" title={wording.nav.backHint(p.back!)} onClick={() => p.onBack()}><Icon name="action.left" />{wording.nav.back} <span class="nm">{p.back}</span></button>
        </Show>
        <Show when={p.selectedPane}>{(id) => (
          <button class={`nav-b star ${p.marked ? "on" : ""}`} aria-pressed={p.marked} aria-label={wording.nav.mark} title={p.marked ? wording.nav.unmark : `${wording.nav.mark}: ${wording.nav.markHint}`} onClick={() => p.onMark(id())}><Icon name={p.marked ? "action.bookmarked" : "nav.bookmark"} /></button>
        )}</Show>
      </div>
    </div>
  );
}

/** How many agents work, wait and rest: each state that is there, its sign and its count. */
export function Pulse(p: { tree?: Tree }) {
  const pulse = createMemo(() => {
    const all = (p.tree?.agents ?? []).map((a) => markOf(a.agent_status));
    return { all: all.length, each: PULSE.map((state) => ({ state, n: all.filter((x) => x === state).length })) };
  });
  return (
    <span class="pulse-strip r" title={`${wording.title.pulse} · ${pulse().each[0].n}/${pulse().all}`} data-tauri-drag-region>
      <Index each={pulse().each}>{(x) => <Show when={x().n}><StateIcon state={x().state} />{x().n}</Show>}</Index>
    </span>
  );
}
const PULSE = ["running", "input", "idle", "unknown"] as const;

/** AFTER LIFE, the bar's decoration; a set without the sign draws nothing. */
export const Sign = () => <Show when={wording.title.afterlife(lexicon.flavor.afterlife)}>{(text) => <span class="title-sign"><Glitch text={text()} /></span>}</Show>;

export function Clock() {
  const fmt = () => new Date().toTimeString().slice(0, 5);
  const [now, setNow] = createSignal(fmt());
  const timer = setInterval(() => setNow(fmt()), 10000);
  onCleanup(() => clearInterval(timer));
  return <span class="clock" data-tauri-drag-region>{now()}</span>;
}
