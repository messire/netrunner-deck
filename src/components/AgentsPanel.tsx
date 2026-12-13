import { For, Show, createEffect, createSignal, onCleanup, onMount } from "solid-js";
import { kept } from "../kept";
import Reveal from "./Reveal";
import { fmtTokens, type SubAgent } from "../subagents";
import { fmtDuration } from "../transcript";
import { lexicon, daemonState } from "../lexicon";
import { wording } from "../lexicon/copy";
import { IconButton } from "../ui";

/**
 * The chat's right-hand AGENTS panel: every sub-agent (and background shell)
 * the session started, in three tabs (working, done, failed or stopped),
 * with what each is doing now. A row opens to show the task it was given
 * and what it reported.
 */
const INIT_MS = 1900;
const REVEAL_MS = 500;
/** Agents started together come in one after another, this far apart. */
const STAGGER_MS = 650;
const FRESH_MS = 10_000;

type Tab = "working" | "done" | "fail";
const tabOf = (a: SubAgent): Tab => (a.state === "running" ? "working" : a.state === "done" ? "done" : "fail");
const [tab, setTab] = createSignal<Tab>("working");

export default function AgentsPanel(p: { agents: SubAgent[]; now: number; onClose: () => void }) {
  const [open, setOpen] = createSignal<string | null>(null);
  // A row that shows up while the panel is open plays its entrance: an empty
  // line, its edge blinking, a bar running across, "Initializing...", then it
  // opens to its three lines. Several at once queue up and come one by one
  // (a queued row is not shown yet). Rows that were already there before the
  // panel opened come without it.
  const [phase, setPhase] = createSignal<Record<string, "wait" | "init" | "reveal">>({});
  const known = new Set<string>();
  let primed = false;
  let nextStart = 0;
  const timers: number[] = [];
  const later = (ms: number, f: () => void) => { timers.push(window.setTimeout(f, Math.max(0, ms))); };
  const setKey = (k: string, v: "wait" | "init" | "reveal" | null) => setPhase((m) => { const n = { ...m }; if (v) n[k] = v; else delete n[k]; return n; });
  createEffect(() => {
    for (const a of p.agents) {
      if (known.has(a.key)) continue;
      known.add(a.key);
      const now = Date.now();
      // On opening, only what started just now (e.g. the batch that made the panel appear) comes in.
      if (!primed && !(a.since && now - a.since < FRESH_MS)) continue;
      const start = Math.max(now, nextStart);
      nextStart = start + STAGGER_MS;
      setKey(a.key, "wait");
      later(start - now, () => setKey(a.key, "init"));
      later(start - now + INIT_MS, () => setKey(a.key, "reveal"));
      later(start - now + INIT_MS + REVEAL_MS, () => setKey(a.key, null));
    }
  });
  onMount(() => { primed = true; });
  onCleanup(() => timers.forEach(clearTimeout));

  const count = (t: Tab) => p.agents.filter((a) => tabOf(a) === t).length;
  const shown = kept(() => p.agents.filter((a) => tabOf(a) === tab() && phase()[a.key] !== "wait"), "key");
  const took = (a: SubAgent) => {
    const ms = a.state === "running" ? p.now - a.since : a.durationMs ?? (a.ended ? a.ended - a.since : null);
    return ms !== null && ms >= 0 && a.since ? fmtDuration(ms) : "";
  };
  const stats = (a: SubAgent) => [a.toolUses !== null ? `${a.toolUses} tools` : "", a.tokens !== null ? `${fmtTokens(a.tokens)} tok` : ""].filter(Boolean).join(" · ");
  // "Agent "x" finished" says nothing the row does not.
  const said = (a: SubAgent) => (/^Agent ".*" (finished|completed|failed|stopped|was stopped)\.?$/.test(a.summary.trim()) ? "" : a.summary.trim());
  /** The collapsed row's third line: what it is doing, or what it reported. */
  const third = (a: SubAgent) => {
    if (a.state === "running") return [a.lastTool && `▸ ${a.lastTool}`, stats(a)].filter(Boolean).join(" · ") || said(a);
    return said(a).split("\n")[0] || stats(a);
  };
  const TABS: [Tab, string][] = [["working", wording.daemons.executing], ["done", wording.daemons.complete], ["fail", wording.daemons.failed]];
  const EMPTY: Record<Tab, string> = { working: wording.daemons.noneExecuting, done: wording.daemons.noneComplete, fail: wording.daemons.noneFailed };
  return (
    <aside class="agents-side">
      <div class="ag-head">
        <b>{lexicon.sections.daemons}</b><span class="micro">{p.agents.length} total</span>
        <IconButton class="x" variant="quiet" size="compact" label="hide the panel" title="hide the panel" onClick={() => p.onClose()}>»</IconButton>
      </div>
      <div class="ag-tabs">
        <For each={TABS}>{([t, name]) => (
          <button class={`ag-tab t-${t}${tab() === t ? " cur" : ""}`} onClick={() => setTab(t)}>{name} <span class="n">{count(t)}</span></button>
        )}</For>
      </div>
      <div class="ag-list">
        <Show when={shown().length} fallback={<div class="ag-empty">{p.agents.length ? EMPTY[tab()] : wording.daemons.none}</div>}>
          <For each={shown()}>{(a) => (
            <Show when={phase()[a.key] !== "init"} fallback={<div class="ag-row ag-enter" style={{ "margin-left": `${Math.min(a.depth, 4) * 10}px` }}><span class="ag-init">{wording.daemons.initializing}</span></div>}>
            <div class={`ag-row st-${a.state}${open() === a.key ? " open" : ""}${phase()[a.key] === "reveal" ? " ag-reveal" : ""}`} style={{ "margin-left": `${Math.min(a.depth, 4) * 10}px` }}
              onClick={() => setOpen(open() === a.key ? null : a.key)}>
              <div class="ag-top">
                <span class="ag-st">{a.state === "running" ? <i class="ag-dot" /> : null}{daemonState(a.state)}</span>
                <span class="ag-type">{a.kind === "shell" ? "shell" : a.type}{a.background ? " · bg" : ""}</span>
                <span class="ag-time">{took(a)}</span>
              </div>
              <div class="ag-label">{a.label}</div>
              <Show when={open() !== a.key && third(a)}>{(t) => <div class={`ag-line${a.state === "running" ? " now" : ""}`}>{t()}</div>}</Show>
              <Reveal when={open() === a.key}>
                <div class="ag-detail" onClick={(e) => e.stopPropagation()}>
                  <Show when={stats(a) || a.lastTool}><div class="micro">{[a.state === "running" && a.lastTool ? `▸ ${a.lastTool}` : "", stats(a)].filter(Boolean).join(" · ")}</div></Show>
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
