import { For, Show, createEffect, createMemo, createSignal, onCleanup, onMount, type JSX } from "solid-js";
import { Row, focusSoon, listenOutsidePress } from "../ui";
import { fitSections, type SectionSizes } from "../titleFit";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { menuKeys } from "./menuKeys";
import Reveal from "./Reveal";
import { Warn } from "./RigControl";
import { Clock, Pulse, Sign } from "./TabBar";
import type { Tree } from "../api";

export type View = "deck" | "harness" | "uplink" | "archive" | "telemetry";

/** The bar's signs, one line each. */
const SIGN: Record<"gear" | "open" | "more" | "minimize" | "maximize" | "close", () => JSX.Element> = {
  gear: () => "⚙",
  open: () => "▾",
  more: () => "▾",
  minimize: () => "—",
  maximize: () => "▢",
  close: () => "✕",
};

/** `seal` names the theme's picture of a section. */
const SECTIONS: readonly { view: View; seal: string; name: () => string; title: () => string }[] = [
  { view: "deck", seal: "deck", name: () => lexicon.sections.app, title: () => wording.title.scope },
  { view: "harness", seal: "loadout", name: () => lexicon.sections.loadout, title: () => wording.title.loadout },
  { view: "uplink", seal: "uplink", name: () => lexicon.sections.uplink, title: () => wording.title.uplink },
  { view: "archive", seal: "archive", name: () => lexicon.sections.archives, title: () => wording.title.archives },
  { view: "telemetry", seal: "telemetry", name: () => lexicon.sections.telemetry, title: () => wording.title.telemetry },
];

/** At least so much of the bar stays bare, to drag the window by (`--title-grip` in titlebar.css). */
const GRIP = 56;

/**
 * The window's top bar. Its room goes, in this order, to the window buttons and a place to drag by,
 * the gear, the sections, then the clock, the pulse, the link and the sign (titleFit.ts; the last
 * four wrap out of the bar one by one in CSS). Sections without room stand in a menu.
 */
export default function TitleBar(p: {
  view: View;
  onView: (v: View) => void;
  counts: Partial<Record<View, number>>;
  /** What the deck shows, beside its name: every node, one, or that there is none. */
  scope: { text: string; bad: boolean } | null;
  scopeOpen: boolean;
  onScope: (open: boolean) => void;
  deckRef: (el: HTMLButtonElement) => void;
  link: { text: string; title: string; bad: boolean };
  /** What went wrong just now. */
  error: JSX.Element;
  tree?: Tree;
  gear: { label: string; warn: string; pip: "bad" | "new" | null };
  onGear: () => void;
  win: { minimize: () => void; toggleMaximize: () => void; close: () => void };
}) {
  let bar!: HTMLElement, fixed!: HTMLDivElement, more!: HTMLButtonElement;
  const tabs: HTMLButtonElement[] = [];
  const notes: (HTMLElement | undefined)[] = [];
  const [size, setSize] = createSignal<(SectionSizes & { room: number }) | null>(null);
  const fit = createMemo(() => {
    const s = size(), at = SECTIONS.findIndex((x) => x.view === p.view);
    return s ? fitSections(s.room, s, at) : { notes: true, shown: SECTIONS.map(() => true) };
  });
  const hidden = createMemo(() => SECTIONS.filter((_, i) => !fit().shown[i]));
  const [open, setOpen] = createSignal(false);
  createEffect(() => { if (!hidden().length) setOpen(false); });

  const noteOf = (v: View) => (v === "deck" ? p.scope?.text : p.counts[v] ? `· ${p.counts[v]}` : undefined);
  // A tab or a note that has no room keeps its size out of the flow, so one answer never changes the next question.
  onMount(() => {
    const ro = new ResizeObserver(() => {
      const out = bar.querySelector(".vtabs.brief") !== null;
      const note = tabs.map((_, i) => (notes[i]?.isConnected ? notes[i]!.offsetWidth + 6 : 0));
      setSize({ room: bar.clientWidth - fixed.offsetWidth - GRIP, tabs: tabs.map((t, i) => t.offsetWidth - (out ? 0 : note[i])), notes: note, more: more.offsetWidth });
    });
    for (const el of [bar, fixed, more, ...tabs]) ro.observe(el);
    createEffect(() => { SECTIONS.forEach((s, i) => { noteOf(s.view); const n = notes[i]; if (n?.isConnected) { ro.observe(n); onCleanup(() => ro.unobserve(n)); } }); });
    onCleanup(() => ro.disconnect());
  });

  const press = (v: View) => { if (v !== "deck") p.onView(v); else if (p.view === "deck") p.onScope(!p.scopeOpen); else p.onView("deck"); };
  const scoped = (v: View) => v === "deck" && p.view === "deck";
  const pick = (v: View) => { setOpen(false); p.onView(v); focusSoon(() => tabs[SECTIONS.findIndex((s) => s.view === v)]); };

  return (
    <header ref={bar} class="titlebar" data-tauri-drag-region>
      <div class="vtabs" classList={{ brief: !fit().notes }}>
        <For each={SECTIONS}>{(s, i) => (
          <button ref={(el) => { tabs[i()] = el; if (s.view === "deck") p.deckRef(el); }} type="button" class="vtab" classList={{ deck: s.view === "deck", on: p.view === s.view, out: !fit().shown[i()] }}
            aria-current={p.view === s.view ? "page" : undefined} title={s.view !== "deck" || scoped("deck") ? s.title() : undefined}
            aria-haspopup={scoped(s.view) ? "menu" : undefined} aria-expanded={scoped(s.view) ? p.scopeOpen : undefined} aria-controls={scoped(s.view) && p.scopeOpen ? "srv-menu" : undefined}
            onClick={() => press(s.view)}
            onKeyDown={(e) => { if (scoped(s.view) && (e.key === "ArrowDown" || e.key === "Enter" || e.key === " ")) { e.preventDefault(); p.onScope(true); } }}>
            <span class="vname"><i class="vseal" data-view={s.seal} aria-hidden="true" /> {s.name()}</span>
            <Show when={noteOf(s.view)}>{(n) => <span ref={(el) => (notes[i()] = el)} class={s.view === "deck" ? `vnote scope ${p.scope?.bad ? "bad" : ""}` : "vnote"}>{n()}</span>}</Show>
            <Show when={scoped(s.view)}><span class="car" aria-hidden="true">{SIGN.open()}</span></Show>
          </button>
        )}</For>
        <button ref={more} type="button" class="vtab vmore" classList={{ out: !hidden().length }} aria-haspopup="menu" aria-expanded={open()} aria-controls={open() ? "section-menu" : undefined}
          aria-label={wording.title.more} title={wording.title.more} onClick={() => setOpen(!open())}
          onKeyDown={(e) => { if (e.key === "ArrowDown") { e.preventDefault(); setOpen(true); } }}>
          <span class="vname">+{hidden().length}</span><span class="car" aria-hidden="true">{SIGN.more()}</span>
        </button>
      </div>
      <Reveal as="menu" when={open()}>
        <div class="srv-anchor" style={{ left: `${Math.min(more.getBoundingClientRect().left, window.innerWidth - 260)}px`, top: `${more.getBoundingClientRect().bottom}px` }}>
          <SectionMenu sections={hidden().map((s) => ({ ...s, note: p.counts[s.view] }))} onPick={pick} onClose={() => { setOpen(false); more.focus(); }} />
        </div>
      </Reveal>
      {p.error}
      {/* In the order they keep their room; drawn from the right. */}
      <div class="title-info" data-tauri-drag-region>
        <Clock />
        <Pulse tree={p.tree} />
        <span class="micro link" classList={{ bad: p.link.bad }} title={p.link.title} data-tauri-drag-region>{p.link.text}</span>
        <Sign />
      </div>
      <div ref={fixed} class="title-fixed">
        <button type="button" class="gear" title={wording.title.config} aria-label={p.gear.label} onClick={() => p.onGear()}>
          <span aria-hidden="true">{SIGN.gear()}</span>
          <Show when={p.gear.warn}>{(t) => <Warn title={t()} />}</Show>
          <Show when={p.gear.pip}>{(k) => <i class={`pip ${k()}`} />}</Show>
        </button>
        <div class="win">
          <button type="button" aria-label={wording.title.minimize} onClick={() => p.win.minimize()}>{SIGN.minimize()}</button>
          <button type="button" aria-label={wording.title.maximize} onClick={() => p.win.toggleMaximize()}>{SIGN.maximize()}</button>
          <button type="button" aria-label={wording.title.close} onClick={() => p.win.close()}>{SIGN.close()}</button>
        </div>
      </div>
    </header>
  );
}

/** The sections the bar has no room for. ↑↓ move, Enter opens one, Esc closes. */
function SectionMenu(p: { sections: { view: View; seal: string; name: () => string; title: () => string; note?: number }[]; onPick: (v: View) => void; onClose: () => void }) {
  let box!: HTMLDivElement;
  const keys = menuKeys(() => box, () => p.onClose());
  onMount(() => {
    focusSoon(() => keys.items()[0]);
    onCleanup(listenOutsidePress(window, (t) => !!t.closest(".section-menu,.vmore"), () => p.onClose()));
  });
  return (
    <div ref={box} class="section-menu ui-pop" id="section-menu" role="menu" aria-label={wording.title.more} onKeyDown={keys.onKey}>
      <For each={p.sections}>{(s) => (
        <Row role="menuitem" title={s.title()} mark={<i class="vseal" data-view={s.seal} aria-hidden="true" />} name={s.name()} meta={s.note || undefined} onClick={() => p.onPick(s.view)} />
      )}</For>
    </div>
  );
}
