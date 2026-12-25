import { For, Show, createEffect, createMemo, createSignal, onCleanup } from "solid-js";
import type { Tab, Tree } from "../api";
import Glitch from "./Glitch";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";

export default function TabBar(p: {
  tree?: Tree;
  selectedPane: string | null;
  onSelectPane: (id: string) => void;
  onTabMenu: (e: MouseEvent, tab: Tab) => void;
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
  const tabs = createMemo(() => {
    const t = p.tree;
    const ws = workspaceId();
    if (!t || !ws) return [];
    return t.tabs
      .filter((tab) => tab.workspace_id === ws)
      .map((tab) => {
        const panes = t.panes.filter((x) => x.tab_id === tab.tab_id);
        const agent = panes.find((x) => x.agent);
        const label = agent ? `${(agent.display_agent ?? agent.agent ?? "").toUpperCase()} · ${tab.label}` : tab.label;
        return { tab, pane: agent ?? panes[0], label, on: panes.some((x) => x.pane_id === p.selectedPane) };
      });
  });
  // Many tabs: the shown session's one is scrolled into the strip.
  let strip!: HTMLDivElement;
  createEffect(() => {
    tabs();
    queueMicrotask(() => {
      const el = strip?.querySelector<HTMLElement>(".tab.on");
      if (!el) return;
      const a = el.getBoundingClientRect(), b = strip.getBoundingClientRect();
      if (a.right > b.right) strip.scrollLeft += a.right - b.right;
      if (a.left < b.left) strip.scrollLeft -= b.left - a.left;
    });
  });
  return (
    <div class="tabs">
      <div class="tab-list" ref={strip}>
      <For each={tabs()}>
        {(t) => (
          <div class={`tab ${t.on ? "on" : ""}`} onClick={() => t.pane && p.onSelectPane(t.pane.pane_id)}
               onContextMenu={(e) => { e.preventDefault(); p.onTabMenu(e, t.tab); }} title="right-click: tab actions">
            {t.tab.agent_status === "working" ? "◆" : t.tab.agent_status === "blocked" ? "◈" : "◇"} {t.label.toUpperCase()}
          </div>
        )}
      </For>
      {workspaceId() ? <div class="tab add" title="new tab in this space (tab.create)" onClick={() => p.onNewTab(workspaceId()!)}>+</div> : null}
      </div>
      <div class="tab-nav">
        <Show when={p.offer}>{(o) => (
          <span class={`nav-offer ${o().kind}`}>
            <button class="nav-b" title={wording.nav.offerHint(o().name)} onClick={() => p.onOffer(o().pane)}>{o().kind === "request" ? "▲" : "✓"} <span class="nm">{o().name}</span> →</button>
            <button class="nav-b x" title={wording.nav.dropOffer} aria-label={wording.nav.dropOffer} onClick={() => p.onDropOffer()}>×</button>
          </span>
        )}</Show>
        <Show when={p.back !== null}>
          <button class="nav-b" title={wording.nav.backHint(p.back!)} onClick={() => p.onBack()}>← {wording.nav.back} <span class="nm">{p.back}</span></button>
        </Show>
        <Show when={p.selectedPane}>{(id) => (
          <button class={`nav-b star ${p.marked ? "on" : ""}`} aria-pressed={p.marked} aria-label={wording.nav.mark} title={p.marked ? wording.nav.unmark : `${wording.nav.mark}: ${wording.nav.markHint}`} onClick={() => p.onMark(id())}>{p.marked ? "★" : "☆"}</button>
        )}</Show>
      </div>
    </div>
  );
}

/** Agent pulse · AFTER LIFE · clock — the titlebar's right-hand strip, next to the zone. */
export function Pulse(p: { tree?: Tree }) {
  const pulse = createMemo(() => {
    const agents = p.tree?.agents ?? [];
    const order: Record<string, number> = { working: 0, blocked: 1 };
    const glyph: Record<string, string> = { working: "◆", blocked: "◈" };
    const states = agents.map((a) => a.agent_status).sort((a, b) => (order[a] ?? 2) - (order[b] ?? 2));
    const busy = states.filter((s) => s === "working").length;
    return `${states.slice(0, 8).map((s) => glyph[s] ?? "◇").join("")} ${busy}/${states.length}`;
  });
  return (
    <div class="pulse-strip">
      <span class="r" title={wording.title.pulse}>{pulse()}</span><span class="m">▕</span>
      {/* The decoration stays in every set; a set without the sign leaves only its phrase out. */}
      <Glitch text={wording.title.afterlife(lexicon.flavor.afterlife)} />
    </div>
  );
}

export function Clock() {
  const fmt = () => new Date().toTimeString().slice(0, 5);
  const [now, setNow] = createSignal(fmt());
  const timer = setInterval(() => setNow(fmt()), 10000);
  onCleanup(() => clearInterval(timer));
  return <span class="clock">{now()}</span>;
}
