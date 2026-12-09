import { For, Show, createResource, createSignal, onCleanup } from "solid-js";
import { api, type OrchContextView, type OrchSource, type OrchTask } from "../api";
import { splitId } from "../servers";
import { OrchTools, TaskTools } from "./OrchTools";
import OrchWorkflows from "./OrchWorkflows";
import OrchQueue from "./OrchQueue";
import OrchMemory from "./OrchMemory";

/**
 * Tasks in the ORCH panel (opt-in, OR-02): the user writes a goal, starts
 * it, and sees its stage, what blocks it, what the orchestrator observed,
 * and the answer, which the user accepts or rejects. The server runs the
 * task; this only shows it and sends the user's commands (each names the
 * task version it acts on).
 */
const STAGE: Record<OrchTask["state"]["state"], string> = {
  queued: "QUEUED",
  running: "RUNNING",
  waiting_permission: "WAITING · permission in the chat",
  waiting_subscription: "WAITING · subscription",
  cancelling: "CANCELLING",
  done: "ANSWERED",
  failed: "FAILED",
  cancelled: "CANCELLED",
  uncertain: "UNCERTAIN · outcome unknown",
  recovering: "RECOVERING · checking the session",
};

const answered = (t: OrchTask) => (t.state.state === "done" ? t.state : null);

const blocker = (t: OrchTask): string | null => {
  const s = t.state;
  switch (s.state) {
    case "waiting_subscription":
      return s.reasons.join("; ") + (s.resets_at_ms ? ` · resets ${new Date(s.resets_at_ms).toLocaleString()}` : "");
    case "failed": return s.reason;
    case "uncertain": return s.detail + " · nothing is sent again by itself";
    case "cancelled": return s.confirmed ? null : "the interrupt was not confirmed";
    default: return null;
  }
};

const who = (s: OrchSource) => s.kind === "agent" ? "agent" : s.kind === "tool" ? `tool ${s.name}` : s.kind;
const kb = (n: number) => n < 1024 ? `${n} B` : `${(n / 1024).toFixed(1)} KB`;
const tally = (t: { known: number; complete: boolean }) => t.complete ? String(t.known) : t.known ? `≥${t.known}` : "unknown";

/**
 * A task's context (OR-03): what the user fixed (constraints, decisions),
 * where the work stands and who said so, linked files by reference, and the
 * compact handoff a follow-up task starts from. Every edit names the
 * revision it was made on.
 */
function TaskContext(p: { server: string | null; pane: string; task: OrchTask; refresh: () => void }) {
  const [view, { refetch, mutate }] = createResource(() => p.task.version, () =>
    api.orchCall<OrchContextView>(p.server, "context.get", { task_id: p.task.spec.id }));
  // The server writes the answer into the context just after the task's
  // state: poll while open, not only on a new task version.
  const timer = setInterval(() => { if (!busy()) void refetch(); }, 3000);
  onCleanup(() => clearInterval(timer));
  const [text, setText] = createSignal("");
  const [err, setErr] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const run = async (f: () => Promise<unknown>) => {
    setBusy(true); setErr("");
    try { await f(); await refetch(); return true; } catch (e) { setErr(String(e)); return false; } finally { setBusy(false); }
  };
  const edit = (changes: Record<string, unknown>[]) => run(async () => {
    const v = await api.orchCall<OrchContextView>(p.server, "context.edit", { task_id: p.task.spec.id, base: view()!.context.revision, changes });
    mutate(v);
  });
  const add = async (op: "add_constraint" | "add_decision") => {
    const t = text().trim();
    if (t && (await edit([{ op, text: t }]))) setText("");
  };
  const link = async () => {
    const path = text().trim();
    if (path && (await run(() => api.orchCall(p.server, "artifact.register", { task_id: p.task.spec.id, path })))) setText("");
  };
  const handoff = async () => {
    const goal = text().trim();
    if (goal && (await run(() => api.orchCall(p.server, "task.create", { pane_id: p.pane, goal, handoff_from: p.task.spec.id })))) {
      setText(""); p.refresh();
    }
  };
  return (
    <div class="orch-ctx">
      <Show when={view()} fallback={<div class="micro">{view.error ? String(view.error) : "loading…"}</div>}>{(v) => {
        const c = () => v().context;
        const m = () => v().metrics;
        return (<>
          <div class="micro">revision {c().revision} · handoff {kb(m().handoff_bytes)} · files {m().artifacts} ({kb(m().artifact_bytes)}) · tokens in {tally(m().input_tokens)} / out {tally(m().output_tokens)}</div>
          <Show when={c().state}>{(n) => <div class="orch-ctx-state"><span>state · {who(n().source)}</span><pre>{n().text}</pre></div>}</Show>
          <For each={[["constraint", c().constraints, "remove_constraint"], ["decision", c().decisions, "remove_decision"]] as const}>{([label, notes, op]) => (
            <For each={notes}>{(n) => (
              <div class="orch-ctx-note"><span>{label}</span> {n.text}
                <button class="xbtn" disabled={busy()} title={`remove this ${label}`} onClick={() => void edit([{ op, id: n.id }])}>×</button></div>
            )}</For>
          )}</For>
          <For each={c().questions}>{(n) => <div class="orch-ctx-note"><span>question · {who(n.source)}</span> {n.text}</div>}</For>
          <For each={c().artifacts}>{(a) => (
            <div class="orch-ctx-note" title={`sha256 ${a.sha256}`}><span>file</span> {a.path} · {kb(a.size)}
              <button class="xbtn" disabled={busy()} title="unlink this file" onClick={() => void edit([{ op: "unlink_artifact", id: a.id }])}>×</button></div>
          )}</For>
          <div class="orch-ctx-add">
            <input placeholder="constraint, decision, file path in the workspace, or the next task's goal" value={text()}
              onInput={(e) => setText(e.currentTarget.value)} />
            <div class="orch-task-acts">
              <button class="abtn" disabled={busy() || !text().trim()} onClick={() => void add("add_constraint")}>+ CONSTRAINT</button>
              <button class="abtn" disabled={busy() || !text().trim()} onClick={() => void add("add_decision")}>+ DECISION</button>
              <button class="abtn" disabled={busy() || !text().trim()} onClick={() => void link()} title="links the file by path, size and hash; its content is not copied">+ FILE</button>
              <button class="abtn" disabled={busy() || !text().trim()} onClick={() => void handoff()}
                title="creates a new task in this session that starts from this task's compact handoff">NEXT TASK</button>
            </div>
          </div>
          <TaskTools server={p.server} task={p.task.spec.id} />
          <details class="orch-ctx-handoff"><summary class="micro">handoff text</summary><pre>{v().handoff.text}</pre></details>
        </>);
      }}</Show>
      <Show when={err()}><div class="ag-empty">{err()}</div></Show>
    </div>
  );
}

export default function OrchTasks(p: { paneId: string }) {
  const { server, id: pane } = splitId(p.paneId);
  const [goal, setGoal] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [err, setErr] = createSignal("");
  const [list, { refetch }] = createResource(() => p.paneId, () =>
    api.orchCall<{ tasks: OrchTask[]; halted: string | null }>(server, "task.list", { pane_id: pane }));
  const timer = setInterval(() => void refetch(), 2000);
  onCleanup(() => clearInterval(timer));
  const call = async (method: string, params: Record<string, unknown>) => {
    setBusy(true); setErr("");
    try { await api.orchCall(server, `task.${method}`, params); await refetch(); return true; }
    catch (e) { setErr(String(e)); return false; }
    finally { setBusy(false); }
  };
  const on = (t: OrchTask, method: string, extra: Record<string, unknown> = {}) =>
    void call(method, { task_id: t.spec.id, version: t.version, ...extra });
  const create = async () => {
    const g = goal().trim();
    if (g && (await call("create", { pane_id: pane, goal: g }))) setGoal("");
  };
  const tasks = () => [...(list()?.tasks ?? [])].sort((a, b) => b.spec.created_ms - a.spec.created_ms);
  const ids = () => tasks().map((t) => t.spec.id);
  const byId = (id: string) => list()?.tasks.find((t) => t.spec.id === id);
  return (
    <>
      <OrchTools server={server} pane={pane} />
      <OrchQueue server={server} pane={pane} />
      <OrchMemory server={server} pane={pane} />
      <OrchWorkflows server={server} pane={pane} />
      <div class="orch-sub">tasks</div>
      <Show when={list()?.halted}>{(h) => <div class="ag-empty">task store halted: {h()}</div>}</Show>
      <div class="orch-task-new">
        <textarea rows="3" placeholder="goal for a managed task in this session" value={goal()}
          onInput={(e) => setGoal(e.currentTarget.value)} />
        <button class="abtn" disabled={busy() || !goal().trim()} onClick={() => void create()}
          title="creates the task (queued); START sends it">NEW TASK</button>
      </div>
      <Show when={err()}><div class="ag-empty">{err()}</div></Show>
      <For each={ids()}>{(id) => {
        // Keyed by id: a poll brings new objects, the card (and its open
        // context) stays.
        const t = () => byId(id)!;
        const st = () => t().state.state;
        const [open, setOpen] = createSignal(false);
        return (
          <div class={`orch-task t-${st()}`}>
            <div class="orch-task-stage">{STAGE[st()]}<span class="micro"> · turns {t().turns.length}/{t().spec.limits.max_turns}</span></div>
            <div class="orch-task-goal">{t().spec.goal}</div>
            <Show when={blocker(t())}>{(b) => <div class="orch-task-why">{b()}</div>}</Show>
            <Show when={answered(t())}>{(d) => (
              <div class="orch-task-answer">
                <div class="micro">answer · {d().review === "unreviewed" ? "is the goal met? your review" : d().review}</div>
                <pre>{d().answer}</pre>
              </div>
            )}</Show>
            <Show when={t().events.length}>
              <ul class="orch-task-events">
                <For each={t().events.slice(-6)}>{(e) => <li><span>{e.kind}</span> {e.detail}</li>}</For>
              </ul>
            </Show>
            <div class="orch-task-acts">
              <Show when={st() === "queued" || st() === "waiting_subscription"}>
                <button class="abtn" disabled={busy()} onClick={() => on(t(), "start")}>{st() === "queued" ? "START" : "TRY AGAIN"}</button>
              </Show>
              <Show when={["queued", "running", "waiting_permission", "waiting_subscription", "uncertain"].includes(st())}>
                <button class="abtn" disabled={busy()} onClick={() => on(t(), "cancel")}>CANCEL</button>
              </Show>
              <Show when={st() === "uncertain"}>
                <button class="abtn" disabled={busy()} onClick={() => on(t(), "recover", { action: "retry" })}
                  title="sends the last message again: the agent may do the work twice">SEND AGAIN</button>
              </Show>
              <Show when={st() === "uncertain" || st() === "recovering"}>
                <button class="abtn" disabled={busy()} onClick={() => on(t(), "recover", { action: "abandon" })}>ABANDON</button>
              </Show>
              <Show when={answered(t())?.review === "unreviewed"}>
                <button class="abtn" disabled={busy()} onClick={() => on(t(), "review", { accepted: true })}>GOAL MET</button>
                <button class="abtn" disabled={busy()} onClick={() => on(t(), "review", { accepted: false })}>NOT MET</button>
              </Show>
              <button class="abtn" onClick={() => setOpen(!open())}>{open() ? "HIDE CONTEXT" : "CONTEXT"}</button>
            </div>
            <Show when={open()}><TaskContext server={server} pane={pane} task={t()} refresh={() => void refetch()} /></Show>
          </div>
        );
      }}</For>
    </>
  );
}
