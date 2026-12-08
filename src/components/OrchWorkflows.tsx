import { For, Show, createResource, createSignal, onCleanup } from "solid-js";
import { api, type OrchProfile, type OrchRole, type OrchRound, type OrchWorkflow } from "../api";

/**
 * Workflows in the ORCH panel (OR-05, opt-in): the executor works in this
 * session; Deck runs the required checks; when orchestrated, a critic and a
 * judge, each in its own session, review the result. Deck decides: a finding
 * counts only with evidence Deck checked, and an approval only for the files
 * as they are now. This shows the stage, rounds, checks, findings and
 * verdict, and sends the user's commands.
 */
type Active = { id: string; pane: string; state: string };
type View = { workflow: OrchWorkflow; turns: Partial<Record<OrchRole, number>>; active: Active | null };

const OUTCOME: Record<string, string> = {
  answered: "ANSWERED · your review",
  approved: "APPROVED",
  partial: "PARTIAL · budget used, not approved",
  blocked: "BLOCKED · needs you",
  failed: "FAILED",
  cancelled: "CANCELLED",
};

const stageText = (w: OrchWorkflow): string => {
  const s = w.stage;
  switch (s.stage) {
    case "role": return `${s.role.toUpperCase()} ${s.task ? "working" : "starting"}`;
    case "checking": return "CHECKING";
    case "waiting": return `WAITING · subscription (${s.role})`;
    case "finished": return OUTCOME[s.outcome] ?? s.outcome;
  }
};

const stageClass = (w: OrchWorkflow) =>
  w.stage.stage === "finished" ? `w-${w.stage.outcome}` : w.stage.stage === "waiting" ? "w-waiting" : "w-running";

const lines = (t: string) => t.split("\n").map((x) => x.trim()).filter(Boolean);

function RoundView(p: { r: OrchRound }) {
  return (
    <div class="orch-wf-round">
      <div class="micro">round {p.r.n}{p.r.revision ? ` · revision ${p.r.revision}` : ""}{p.r.outcome ? ` · ${p.r.outcome}` : ""}</div>
      <For each={p.r.files}>{(f) => (
        <div class="orch-ctx-note"><span>file</span> {f.path} · {f.sha256 ? `${f.size} B` : "missing"}</div>
      )}</For>
      <For each={p.r.checks}>{(c) => (
        <details class={`orch-wf-check ${c.passed ? "ok" : "bad"}`}>
          <summary><span>check {c.id}</span> {c.passed ? "passed" : "failed"} · {c.ended}</summary>
          <Show when={c.tail}><pre>{c.tail}</pre></Show>
        </details>
      )}</For>
      <For each={p.r.findings ?? []}>{(f) => (
        <div class={`orch-wf-finding ${f.proven ? "proven" : ""}`} title={f.why}>
          <span>{f.id} · {f.proven ? "proven" : "unproven"}</span> {f.claim}
          <Show when={f.evidence.kind === "file" && f.evidence}>{(e) => <div class="micro">in {e().path}: “{e().quote}”</div>}</Show>
          <Show when={f.evidence.kind === "check" && f.evidence}>{(e) => <div class="micro">check {e().check} failed</div>}</Show>
        </div>
      )}</For>
      <Show when={p.r.verdict}>{(v) => (
        <div class="orch-wf-verdict">
          <span>judge · {v().approve ? "approves" : "rejects"} revision {v().revision}</span>
          <For each={v().reasons}>{(x) => <div>{x}</div>}</For>
          <For each={Object.entries(v().dismissed)}>{([id, why]) => <div class="micro">{id} dismissed: {why}</div>}</For>
        </div>
      )}</Show>
    </div>
  );
}

export default function OrchWorkflows(p: { server: string; pane: string }) {
  const [list, { refetch }] = createResource(() => p.pane, () =>
    api.orchCall<{ workflows: OrchWorkflow[]; active?: Record<string, Active>; halted: string | null }>(p.server, "workflow.list"));
  const timer = setInterval(() => void refetch(), 2000);
  onCleanup(() => clearInterval(timer));
  // Other Claude sessions on this server: a critic and a judge each need one.
  const [others] = createResource(() => p.pane, async () => {
    const t = await api.paneTree(p.server);
    return t.panes.filter((x) => x.agent === "deck-claude" && x.pane_id !== p.pane)
      .map((x) => ({ id: x.pane_id, label: x.label || x.title || x.cwd || x.pane_id }));
  });
  const [profile, setProfile] = createSignal<OrchProfile>("orchestrated");
  const [goal, setGoal] = createSignal("");
  const [rules, setRules] = createSignal("");
  const [files, setFiles] = createSignal("");
  const [checks, setChecks] = createSignal("");
  const [rounds, setRounds] = createSignal(3);
  const [critic, setCritic] = createSignal("");
  const [judge, setJudge] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [err, setErr] = createSignal("");
  const run = async (f: () => Promise<unknown>) => {
    setBusy(true); setErr("");
    try { await f(); await refetch(); return true; } catch (e) { setErr(String(e)); return false; } finally { setBusy(false); }
  };
  const create = async () => {
    const panes: Partial<Record<OrchRole, string>> = { executor: p.pane };
    if (profile() === "orchestrated") { panes.critic = critic(); panes.judge = judge(); }
    const ok = await run(() => api.orchCall(p.server, "workflow.create", {
      goal: goal().trim(), profile: profile(), panes,
      // Hidden fields are not sent: a minimal workflow has none.
      ...(profile() === "minimal" ? {} : { rules: lines(rules()), files: lines(files()),
        checks: checks().split(/[\s,]+/).filter(Boolean), budgets: { max_rounds: rounds() } }),
    }));
    if (ok) setGoal("");
  };
  const ready = () => !!goal().trim() && (profile() !== "orchestrated" || (!!critic() && !!judge() && critic() !== judge()));
  const mine = () => [...(list()?.workflows ?? [])].filter((w) => w.spec.panes.executor === p.pane)
    .sort((a, b) => b.spec.created_ms - a.spec.created_ms);
  const ids = () => mine().map((w) => w.spec.id);
  const byId = (id: string) => list()?.workflows.find((w) => w.spec.id === id);
  const picker = (value: () => string, set: (v: string) => void, role: string) => (
    <select value={value()} onChange={(e) => set(e.currentTarget.value)} title={`the session the ${role} works in: same folder and account as this one`}>
      <option value="">{role}: pick a session</option>
      <For each={others() ?? []}>{(o) => <option value={o.id}>{o.label}</option>}</For>
    </select>
  );
  return (
    <div class="orch-wf">
      <div class="orch-sub">workflows</div>
      <Show when={list()?.halted}>{(h) => <div class="ag-empty">workflow store halted: {h()}</div>}</Show>
      <div class="orch-task-new">
        <textarea rows="3" placeholder="goal: what the result must do" value={goal()} onInput={(e) => setGoal(e.currentTarget.value)} />
        <div class="orch-task-acts">
          <For each={["minimal", "managed", "orchestrated"] as const}>{(x) => (
            <label class="micro" title={x === "minimal" ? "one task, you review the answer" : x === "managed" ? "the task, then the checks; a failure goes back for a fix" : "executor, checks, critic and judge"}>
              <input type="radio" name={`wf-profile-${p.pane}`} checked={profile() === x} onChange={() => setProfile(x)} /> {x}
            </label>
          )}</For>
        </div>
        <Show when={profile() !== "minimal"}>
          <textarea rows="2" placeholder="rules and constraints, one per line (optional)" value={rules()} onInput={(e) => setRules(e.currentTarget.value)} />
          <textarea rows="2" placeholder="result files in the workspace, one per line" value={files()} onInput={(e) => setFiles(e.currentTarget.value)} />
          <input placeholder="required checks (ids from deck tools), e.g. tests" value={checks()} onInput={(e) => setChecks(e.currentTarget.value)} />
          <label class="micro">rounds at most <input type="number" min="1" max="10" value={rounds()} onInput={(e) => setRounds(Number(e.currentTarget.value) || 1)} /></label>
        </Show>
        <Show when={profile() === "orchestrated"}>
          {picker(critic, setCritic, "critic")}
          {picker(judge, setJudge, "judge")}
          <Show when={others() && !others()!.length}><div class="micro">open two more Claude chats in this folder for the critic and the judge</div></Show>
        </Show>
        <button class="abtn" disabled={busy() || !ready()} onClick={() => void create()}
          title="starts now; every role runs on this subscription and waits when its limit is reached">NEW WORKFLOW</button>
      </div>
      <Show when={err()}><div class="ag-empty">{err()}</div></Show>
      <For each={ids()}>{(id) => {
        const w = () => byId(id)!;
        const [open, setOpen] = createSignal(false);
        const [rule, setRule] = createSignal("");
        // Turns per role come with `get` (the list stays light).
        const [detail] = createResource(() => open() && w().version, () =>
          api.orchCall<View>(p.server, "workflow.get", { workflow_id: id }));
        const live = () => w().stage.stage !== "finished";
        const addRule = async () => {
          const r = rule().trim();
          if (r && (await run(() => api.orchCall(p.server, "workflow.revise", { workflow_id: id, version: w().version, rules: [...w().spec.rules, r] })))) setRule("");
        };
        return (
          <div class={`orch-task orch-wf-card ${stageClass(w())}`}>
            <div class="orch-task-stage">{stageText(w())}<span class="micro"> · {w().spec.profile} · round {w().rounds.length}/{w().spec.budgets.max_rounds}</span></div>
            <div class="orch-task-goal">{w().spec.goal}</div>
            <Show when={w().stage.stage === "finished" && w().stage}>{(s) => <div class="orch-task-why">{(s() as { reason: string }).reason}</div>}</Show>
            <Show when={list()?.active?.[id]?.state === "waiting_permission" && w().stage.stage === "role" && w().stage}>{(s) => (
              <div class="orch-task-why">the {(s() as { role: string }).role} waits for a permission: answer it in that role's chat</div>
            )}</Show>
            <Show when={w().stage.stage === "waiting" && w().stage}>{(s) => <div class="orch-task-why">{(s() as { reasons: string[] }).reasons.join("; ")}</div>}</Show>
            <Show when={w().rounds.length}><RoundView r={w().rounds[w().rounds.length - 1]} /></Show>
            <div class="orch-task-acts">
              <Show when={w().stage.stage === "waiting"}>
                <button class="abtn" disabled={busy()} onClick={() => void run(() => api.orchCall(p.server, "workflow.resume", { workflow_id: id }))}
                  title="starts the waiting role again; Deck's billing check decides whether it may run">TRY AGAIN</button>
              </Show>
              <Show when={live()}>
                <button class="abtn" disabled={busy()} onClick={() => void run(() => api.orchCall(p.server, "workflow.cancel", { workflow_id: id, version: w().version }))}>CANCEL</button>
              </Show>
              <button class="abtn" onClick={() => setOpen(!open())}>{open() ? "HIDE DETAILS" : "DETAILS"}</button>
            </div>
            <Show when={open()}>
              <div class="orch-ctx">
                <div class="micro">turns · {Object.entries(detail()?.turns ?? {}).map(([r, n]) => `${r} ${n}`).join(" · ") || "none yet"} · each role task ≤ {w().spec.budgets.role_turns} turns</div>
                <For each={w().spec.rules}>{(r) => <div class="orch-ctx-note"><span>rule</span> {r}</div>}</For>
                <Show when={live()}>
                  <div class="orch-ctx-add">
                    <input placeholder="add a rule for the next role's turn" value={rule()} onInput={(e) => setRule(e.currentTarget.value)} />
                    <button class="abtn" disabled={busy() || !rule().trim()} onClick={() => void addRule()}>+ RULE</button>
                  </div>
                </Show>
                <For each={w().rounds.slice(0, -1).reverse()}>{(r) => <RoundView r={r} />}</For>
                <ul class="orch-task-events">
                  <For each={w().log.slice(-12)}>{([at, why]) => <li><span>{new Date(at).toLocaleTimeString()}</span> {why}</li>}</For>
                </ul>
              </div>
            </Show>
          </div>
        );
      }}</For>
    </div>
  );
}
