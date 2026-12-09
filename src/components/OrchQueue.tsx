import { For, Show, createResource, createSignal, onCleanup } from "solid-js";
import { api, type OrchJob, type OrchQueueLimits, type OrchTask } from "../api";

/**
 * The server's queue (OR-06, opt-in): tasks that Deck starts in order of
 * priority and wait, within the limits per session, workspace, account and
 * server. A job shows why it waits (a busy session, a dependency, the
 * subscription's limit) and how it ended.
 */
type List = { jobs: OrchJob[]; limits: OrchQueueLimits; halted: string | null };

const STATE: Record<string, string> = { waiting: "WAITING", started: "RUNNING", ended: "ENDED" };

export default function OrchQueue(p: { server: string; pane: string }) {
  const [list, { refetch }] = createResource(() => p.pane, () => api.orchCall<List>(p.server, "queue.list"));
  const timer = setInterval(() => void refetch(), 2000);
  onCleanup(() => clearInterval(timer));
  const [goal, setGoal] = createSignal("");
  const [prio, setPrio] = createSignal(5);
  const [after, setAfter] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [err, setErr] = createSignal("");
  const run = async (f: () => Promise<unknown>) => {
    setBusy(true); setErr("");
    try { await f(); await refetch(); return true; } catch (e) { setErr(String(e)); return false; } finally { setBusy(false); }
  };
  const add = async () => {
    const g = goal().trim();
    if (!g) return;
    const ok = await run(async () => {
      const { task } = await api.orchCall<{ task: OrchTask }>(p.server, "task.create", { pane_id: p.pane, goal: g });
      try {
        await api.orchCall(p.server, "queue.enqueue", { task_id: task.spec.id, priority: prio(), after: after() ? [after()] : [] });
      } catch (e) {
        // Not queued: the new task is not left behind.
        await api.orchCall(p.server, "task.cancel", { task_id: task.spec.id, version: task.version }).catch(() => {});
        throw e;
      }
    });
    if (ok) { setGoal(""); setAfter(""); }
  };
  const open = () => (list()?.jobs ?? []).filter((j) => j.state.state !== "ended");
  const label = (j: OrchJob) => `${j.spec.id.split("-").pop()} · ${j.spec.pane}`;
  return (
    <div class="orch-queue">
      <div class="orch-sub">queue</div>
      <Show when={list()?.halted}>{(h) => <div class="ag-empty">queue store halted: {h()}</div>}</Show>
      <Show when={list()?.limits}>{(l) => (
        <div class="micro">at once: {l().per_server} on the server · {l().per_identity} per account · {l().per_workspace} per workspace · one per session</div>
      )}</Show>
      <div class="orch-task-new">
        <textarea rows="2" placeholder="goal for a task Deck starts when there is room" value={goal()} onInput={(e) => setGoal(e.currentTarget.value)} />
        <div class="orch-task-acts">
          <label class="micro">priority <input type="number" min="0" max="9" value={prio()} onInput={(e) => setPrio(Math.max(0, Math.min(9, Number(e.currentTarget.value) || 0)))} /></label>
          <select value={after()} onChange={(e) => setAfter(e.currentTarget.value)} title="starts only after this job ends done">
            <option value="">no dependency</option>
            <For each={open()}>{(j) => <option value={j.spec.id}>after {label(j)}</option>}</For>
          </select>
          <button class="abtn" disabled={busy() || !goal().trim()} onClick={() => void add()}
            title="creates the task in this session and puts it in the queue">QUEUE</button>
        </div>
      </div>
      <Show when={err()}><div class="ag-empty">{err()}</div></Show>
      <For each={list()?.jobs ?? []}>{(j) => (
        <div class={`orch-job j-${j.state.state}${j.state.state === "ended" ? ` e-${j.state.how}` : ""}`}>
          <span>{STATE[j.state.state]}{j.state.state === "ended" ? ` · ${j.state.how}` : ""}</span> {label(j)} · p{j.spec.priority}
          {j.spec.after.length ? ` · after ${j.spec.after.map((a) => a.split("-").pop()).join(", ")}` : ""}
          <Show when={j.state.state === "waiting" && j.why}><div class="micro">{j.why}</div></Show>
          <Show when={j.state.state === "ended" && j.state}>{(s) => <div class="micro">{(s() as { reason: string }).reason}</div>}</Show>
          <Show when={j.state.state !== "ended"}>
            <button class="xbtn" disabled={busy()} title="cancel the job and its task"
              onClick={() => void run(() => api.orchCall(p.server, "queue.cancel", { job_id: j.spec.id, version: j.version }))}>×</button>
          </Show>
        </div>
      )}</For>
    </div>
  );
}
