import { For, Show, createEffect, createSignal, onMount } from "solid-js";
import { effectOn } from "../theme/engine";
import { createEntrance, type EntrancePhase } from "./entrance";
import { kept } from "../kept";
import Reveal from "./Reveal";
import { fmtTokens, type SubAgent } from "../subagents";
import { fmtDuration } from "../transcript";
import { lexicon, daemonState } from "../lexicon";
import { shortPaths } from "../paths";
import { wording } from "../lexicon/copy";
import { Icon, IconButton, StateIcon } from "../ui";

/**
 * The chat's right-hand AGENTS panel: every sub-agent (and background shell)
 * the session started, in three tabs (working, done, failed or stopped),
 * with what each is doing now. A row opens to show the task it was given
 * and what it reported.
 */
const FRESH_MS = 10_000;

type Tab = "working" | "done" | "fail";
const tabOf = (a: SubAgent): Tab => (a.state === "running" ? "working" : a.state === "done" ? "done" : "fail");
const [tab, setTab] = createSignal<Tab>("working");

export default function AgentsPanel(p: { agents: SubAgent[]; now: number; pinned: boolean; onPin: () => void; onClose: () => void }) {
  const [open, setOpen] = createSignal<string | null>(null);
  // A row that shows up while the panel is open plays its entrance: an empty
  // line, its edge blinking, a bar running across, "Initializing...", then it
  // opens to its two lines. Several at once queue up and come one by one
  // (a queued row is not shown yet). Rows that were already there before the
  // panel opened come without it.
  const [phase, setPhase] = createSignal<Record<string, EntrancePhase>>({});
  const known = new Set<string>();
  let primed = false;
  const setKey = (k: string, v: EntrancePhase | null) => setPhase((m) => { const n = { ...m }; if (v) n[k] = v; else delete n[k]; return n; });
  // The entrance is the theme's reveal effect (./entrance.ts): off, a new row is simply there.
  const entrance = createEntrance({ on: () => effectOn("reveal"), set: setKey });
  createEffect(() => {
    for (const a of p.agents) {
      if (known.has(a.key)) continue;
      known.add(a.key);
      const now = Date.now();
      // On opening, only what started just now (e.g. the batch that made the panel appear) comes in.
      if (!primed && !(a.since && now - a.since < FRESH_MS)) continue;
      entrance.enter(a.key, now);
    }
  });
  onMount(() => { primed = true; });

  const count = (t: Tab) => p.agents.filter((a) => tabOf(a) === t).length;
  const shown = kept(() => p.agents.filter((a) => tabOf(a) === tab() && phase()[a.key] !== "wait"), "key");
  const took = (a: SubAgent) => {
    const ms = a.state === "running" ? p.now - a.since : a.durationMs ?? (a.ended ? a.ended - a.since : null);
    return ms !== null && ms >= 0 && a.since ? fmtDuration(ms) : "";
  };
  const stats = (a: SubAgent) => [a.toolUses !== null ? `${a.toolUses} tools` : "", a.tokens !== null ? `${fmtTokens(a.tokens)} tok` : ""].filter(Boolean).join(" · ");
  // "Agent "x" finished" says nothing the row does not.
  const said = (a: SubAgent) => (/^Agent ".*" (finished|completed|failed|stopped|was stopped)\.?$/.test(a.summary.trim()) ? "" : a.summary.trim());
  /** The quiet line under its task: what it is doing, or what it reported. */
  const line = (a: SubAgent) => (a.state === "running" ? [a.lastTool, stats(a)].filter(Boolean).join(" · ") || said(a) : said(a).split("\n")[0] || stats(a));
  const TABS: [Tab, () => string][] = [["working", () => wording.daemons.executing], ["done", () => wording.daemons.complete], ["fail", () => wording.daemons.failed]];
  const empty = (t: Tab) => ({ working: wording.daemons.noneExecuting, done: wording.daemons.noneComplete, fail: wording.daemons.noneFailed })[t];
  return (
    <aside class="agents-side">
      <div class="ag-head">
        <b>{lexicon.sections.daemons}</b><span class="micro">{p.agents.length} total</span>
        <IconButton class="x" variant={p.pinned ? "secondary" : "quiet"} size="compact" aria-pressed={p.pinned} label={wording.dock.pin} title={wording.dock.pinDaemonsHint(p.pinned)} onClick={() => p.onPin()}><Icon name="action.pin" /></IconButton>
        <IconButton variant="quiet" size="compact" label="hide the panel" title="hide the panel" onClick={() => p.onClose()}><Icon name="action.hide" /></IconButton>
      </div>
      <div class="ag-tabs">
        <For each={TABS}>{([t, name]) => (
          <button type="button" class={`ag-tab t-${t}`} classList={{ cur: tab() === t, some: count(t) > 0 }} aria-pressed={tab() === t} onClick={() => setTab(t)}>{name()} <span class="n">{count(t)}</span></button>
        )}</For>
      </div>
      <div class="ag-list">
        <Show when={shown().length} fallback={<div class="ag-empty">{p.agents.length ? empty(tab()) : wording.daemons.none}</div>}>
          <For each={shown()}>{(a) => (
            <Show when={phase()[a.key] !== "init"} fallback={<div class="ag-row ui-row is-success ag-enter" style={{ "margin-left": `${Math.min(a.depth, 4) * 10}px` }}><span class="ag-init">{wording.daemons.initializing}</span></div>}>
            <div class={`ag-row ui-row st-${a.state}`} classList={{ open: open() === a.key, "is-tall": open() === a.key, "is-success": a.state === "running", "is-error": a.state === "failed", "ag-reveal": phase()[a.key] === "reveal" }} style={{ "margin-left": `${Math.min(a.depth, 4) * 10}px` }}>
              <button type="button" class="ag-main" aria-expanded={open() === a.key} title={a.label} onClick={() => setOpen(open() === a.key ? null : a.key)}>
                <StateIcon state={a.state} pulse={a.state === "running"} />
                <b class="ag-label">{open() === a.key ? a.label : shortPaths(a.label)}</b>
                <span class="ag-time">{took(a)}</span>
                <span class="ag-line">
                  <Show when={tab() === "fail"}><span class="ag-st">{daemonState(a.state)}</span></Show>
                  <span class="ag-did" title={line(a)}>{open() === a.key ? line(a) : shortPaths(line(a))}</span>
                  <span class="ag-type">{a.kind === "shell" ? "shell" : a.type}{a.background ? " · bg" : ""}</span>
                </span>
              </button>
              <Reveal when={open() === a.key}>
                <div class="ag-detail">
                  <Show when={a.state !== "running" && said(a) && stats(a)}><div class="micro">{stats(a)}</div></Show>
                  <Show when={a.prompt}><div class="ag-k">TASK</div><pre>{a.prompt.slice(0, 8000)}</pre></Show>
                  <Show when={said(a)}><div class="ag-k">{a.state === "running" ? "NOW" : "RESULT"}</div><pre>{said(a).slice(0, 8000)}</pre></Show>
                </div>
              </Reveal>
            </div>
            </Show>
          )}</For>
        </Show>
      </div>
    </aside>
  );
}
