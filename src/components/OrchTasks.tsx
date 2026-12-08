import { For, Show, createResource, createSignal, onCleanup } from "solid-js";
import { api, type OrchTask } from "../api";
import { splitId } from "../servers";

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
  return (
    <>
      <div class="orch-sub">tasks</div>
      <Show when={list()?.halted}>{(h) => <div class="ag-empty">task store halted: {h()}</div>}</Show>
      <div class="orch-task-new">
        <textarea rows="3" placeholder="goal for a managed task in this session" value={goal()}
          onInput={(e) => setGoal(e.currentTarget.value)} />
        <button class="abtn" disabled={busy() || !goal().trim()} onClick={() => void create()}
          title="creates the task (queued); START sends it">NEW TASK</button>
      </div>
      <Show when={err()}><div class="ag-empty">{err()}</div></Show>
      <For each={tasks()}>{(t) => {
        const st = () => t.state.state;
        return (
          <div class={`orch-task t-${st()}`}>
            <div class="orch-task-stage">{STAGE[st()]}<span class="micro"> · turns {t.turns.length}/{t.spec.limits.max_turns}</span></div>
            <div class="orch-task-goal">{t.spec.goal}</div>
            <Show when={blocker(t)}>{(b) => <div class="orch-task-why">{b()}</div>}</Show>
            <Show when={t.state.state === "done" ? t.state : null}>{(d) => (
              <div class="orch-task-answer">
                <div class="micro">answer · {d().review === "unreviewed" ? "is the goal met? your review" : d().review}</div>
                <pre>{d().answer}</pre>
              </div>
            )}</Show>
            <Show when={t.events.length}>
              <ul class="orch-task-events">
                <For each={t.events.slice(-6)}>{(e) => <li><span>{e.kind}</span> {e.detail}</li>}</For>
              </ul>
            </Show>
            <div class="orch-task-acts">
              <Show when={st() === "queued" || st() === "waiting_subscription"}>
                <button class="abtn" disabled={busy()} onClick={() => on(t, "start")}>{st() === "queued" ? "START" : "TRY AGAIN"}</button>
              </Show>
              <Show when={["queued", "running", "waiting_permission", "waiting_subscription", "uncertain"].includes(st())}>
                <button class="abtn" disabled={busy()} onClick={() => on(t, "cancel")}>CANCEL</button>
              </Show>
              <Show when={st() === "uncertain"}>
                <button class="abtn" disabled={busy()} onClick={() => on(t, "recover", { action: "retry" })}
                  title="sends the last message again: the agent may do the work twice">SEND AGAIN</button>
              </Show>
              <Show when={st() === "uncertain" || st() === "recovering"}>
                <button class="abtn" disabled={busy()} onClick={() => on(t, "recover", { action: "abandon" })}>ABANDON</button>
              </Show>
              <Show when={t.state.state === "done" && t.state.review === "unreviewed"}>
                <button class="abtn" disabled={busy()} onClick={() => on(t, "review", { accepted: true })}>GOAL MET</button>
                <button class="abtn" disabled={busy()} onClick={() => on(t, "review", { accepted: false })}>NOT MET</button>
              </Show>
            </div>
          </div>
        );
      }}</For>
    </>
  );
}
