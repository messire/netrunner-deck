import { For, Show, createEffect, createSignal, on, onCleanup } from "solid-js";
import { kept } from "../kept";
import { wording } from "../lexicon/copy";
import { tagId } from "../servers";
import { TASK_GROUPS, placedTasks, standsText, type PlacedTask, type TaskGroup } from "../taskRules";
import type { Tasks as Store } from "../taskStore";
import type { TaskHold } from "../tasks";
import { Badge, Button, FoldIcon, Notice, StateIcon, TASK_STATE } from "../ui";
import type { CatalogPick } from "./CatalogView";
import { HoldBox } from "./HoldBox";
import { DockHead } from "./SideDock";
import TaskCard, { AT_TONE } from "./TaskCard";
import "../orch.css";

/** So many of the finished ones at a time. */
const PAGE = 40;

/** The tasks of every node that has them (#142): what needs the user first, each with its parts under it. */
export default function Tasks(p: { store: Store; /** The shown run. */ pane?: string; asked?: string | null; onAsked?: () => void; onItem: (x: CatalogPick) => void; onOpenPane: (pane: string) => void; hasPane: (pane: string) => boolean }) {
  const w = () => wording.work;
  const [now, setNow] = createSignal(Date.now());
  const clock = setInterval(() => setNow(Date.now()), 1000);
  onCleanup(() => clearInterval(clock));
  const all = kept(() => placedTasks(p.store.nodes()), "id");
  const [folded, setFolded] = createSignal<Partial<Record<TaskGroup, boolean>>>({ over: true });
  const [over, setOver] = createSignal(PAGE);
  const inGroup = (g: TaskGroup) => all().filter((x) => x.group === g);
  const rows = (g: TaskGroup) => { if (g !== "over") return inGroup(g); let n = 0; return inGroup(g).filter((x) => (x.depth ? n <= over() : ++n <= over())); };
  const roots = (g: TaskGroup) => inGroup(g).filter((x) => x.depth === 0).length;
  const lost = () => p.store.nodes().filter((n) => n.error !== null);

  const [open, setOpen] = createSignal<string | null>(null);
  const [hold, setHold] = createSignal<{ hold: TaskHold; of: Pick<PlacedTask, "node" | "nodeName" | "skew"> & { title: string } } | null>(null);
  const drafts = new Map<string, string>();
  /** A task the catalogue pointed at and the node does not list. */
  const [missing, setMissing] = createSignal(false);
  const opened = () => all().find((x) => x.id === open());
  createEffect(on(() => p.asked, (id) => { if (id) { setHold(null); setOpen(id); setMissing(!all().some((x) => x.id === id)); p.onAsked?.(); } }));

  const Row = (q: { x: PlacedTask }) => {
    const mine = () => { const a = q.x.t.attempt; return !!a && a.ended_ms === undefined && p.pane === tagId(q.x.node, a.pane); };
    const at = () => q.x.asks ? "now" : q.x.lost ? "lost" : q.x.t.at;
    return (
      <button type="button" class={`dc tk ui-row is-${at()}`} classList={{ "is-own": mine(), "is-attention": at() === "now", "is-error": at() === "failed", "is-success": at() === "running" || at() === "starting" }} data-task={q.x.id} style={{ "--tk-depth": Math.min(q.x.depth, 4) }} title={q.x.t.title} onClick={() => { setMissing(false); setOpen(q.x.id); }}>
        <span class="dc-h"><StateIcon state={q.x.asks ? "input" : q.x.lost ? "lost" : TASK_STATE[q.x.t.at]} /><b>{q.x.t.title}</b><Badge size="compact" tone={AT_TONE[q.x.t.at]}>{wording.tasks.states[q.x.t.at]}</Badge></span>
        <span class="dc-a">{q.x.asks ? `? ${w().nAsking(q.x.asks)} · ` : ""}{standsText(q.x.t, now(), q.x.skew)}</span>
        <Show when={!q.x.depth}><span class="dc-w">{[mine() && w().here, q.x.nodeName, q.x.t.attempt?.role?.id, q.x.t.children > 0 && w().parts(q.x.t.children)].filter(Boolean).join(" · ")}</span></Show>
      </button>
    );
  };
  return (
    <>
      <DockHead tab="tasks" />
      <div class="hk-list ct-list">
        <Show when={missing()}><Notice tone="warning"><span role="alert">{w().notHere}</span></Notice></Show>
        <For each={lost()}>{(n) => <Notice tone="warning"><span role="alert">{n.name}: {w().stale(n.error!)}</span></Notice>}</For>
        <For each={p.store.unheard()}>{(n) => <Notice tone="warning"><span role="alert">{n.name}: {w().noAnswer(n.why)}</span></Notice>}</For>
        <Show when={!all().length}><div class="hk-empty">{w().none}<br />{w().noneHint}</div></Show>
        <For each={TASK_GROUPS.filter((g) => roots(g) > 0)}>{(g) => (
          <section class="ct-group" aria-label={w().groups[g]} data-group={g}>
            <button type="button" class="ct-gh" aria-expanded={!folded()[g]} onClick={() => setFolded({ ...folded(), [g]: !folded()[g] })}><FoldIcon open={!folded()[g]} /> {w().groups[g]} <b>{roots(g)}</b></button>
            <Show when={!folded()[g]}>
              <For each={rows(g)}>{(x) => <Row x={x} />}</For>
              <Show when={g === "over" && roots(g) > over()}><Button size="compact" variant="quiet" onClick={() => setOver(over() + PAGE)}>{w().more(roots(g) - over())}</Button></Show>
            </Show>
          </section>
        )}</For>
      </div>
      <Show when={!hold() && opened()?.id} keyed>{(id) => <Show when={all().find((x) => x.id === id)}>{(x) => (
        <TaskCard x={x()} store={p.store} onItem={p.onItem} now={now()} onClose={() => setOpen(null)} onOpenPane={p.onOpenPane} hasPane={p.hasPane} onTask={(t) => setOpen(`${x().node}|${t}`)}
          onHold={(h) => setHold({ hold: h, of: { node: x().node, nodeName: x().nodeName, skew: x().skew, title: x().t.title } })} />
      )}</Show>}</Show>
      <Show when={hold()} keyed>{(h) => <HoldBox hold={h.hold} of={h.of} drafts={drafts} store={p.store} now={now()} onAgain={(again) => setHold({ ...h, hold: structuredClone(again) })} onClose={() => setHold(null)} />}</Show>
    </>
  );
}
