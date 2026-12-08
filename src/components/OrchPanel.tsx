import { For, Show, createResource, createSignal } from "solid-js";
import { api, type OrchBilling } from "../api";
import { splitId } from "../servers";
import OrchTasks from "./OrchTasks";

/**
 * The chat's ORCH panel: may orchestration use this session (billing
 * verdict, with the reasons it may not) and what the session's agent can
 * do. The user confirms here, per signed-in account, that usage credits
 * are off: no command line can check that, and automation waits for it.
 */
const MODE_TEXT: Record<OrchBilling["billing"]["mode"], string> = {
  subscription: "SUBSCRIPTION · automation allowed",
  limit_reached: "LIMIT REACHED · waiting for reset",
  unknown: "UNKNOWN · automation blocked",
  refused: "REFUSED · paid source configured",
};

export default function OrchPanel(p: { paneId: string; onClose: () => void }) {
  const [busy, setBusy] = createSignal(false);
  const [err, setErr] = createSignal("");
  const [data, { refetch }] = createResource(() => p.paneId, (k) => api.orchBilling(k));
  const act = async (method: string, params: Record<string, unknown>) => {
    const id = data()?.billing.identity;
    if (!id) return;
    setBusy(true); setErr("");
    try { await api.orchCall(splitId(p.paneId).server, method, { ...params, identity: id }); await refetch(); }
    catch (e) { setErr(String(e)); }
    finally { setBusy(false); }
  };
  const confirm = (off: boolean) => act("confirm_credits_off", { off });
  return (
    <aside class="agents-side orch-panel">
      <div class="ag-head">ORCH <span class="micro">billing · capabilities · tasks</span>
        <button class="x" title="refresh" onClick={() => void refetch()}>↻</button>
        <button class="x" title="close" onClick={p.onClose}>×</button>
      </div>
      <div class="ag-list">
        <Show when={!data.error} fallback={<div class="ag-empty">{String(data.error)}</div>}>
          <Show when={data()} fallback={<div class="ag-empty">checking…</div>}>{(d) => (
            <>
              <div class={`orch-mode m-${d().billing.mode}`}>{MODE_TEXT[d().billing.mode]}</div>
              <div class="orch-kv">
                <span>plan</span><b>{d().billing.plan ?? "—"}</b>
                <span>account</span><b>{d().billing.identity ?? "—"}</b>
                <span>usage credits</span><b>{d().billing.extra_usage}</b>
                <span>agent</span><b>{d().billing.agent_version ?? "—"}</b>
                <Show when={d().billing.resets_at_ms}>{(t) => <><span>resets</span><b>{new Date(t()).toLocaleString()}</b></>}</Show>
              </div>
              <Show when={d().billing.reasons.length}>
                <ul class="orch-reasons"><For each={d().billing.reasons}>{(r) => <li>{r}</li>}</For></ul>
              </Show>
              <Show when={d().billing.identity}>
                <div class="orch-confirm">
                  <Show when={d().billing.extra_usage !== "off"} fallback={
                    <button class="abtn" disabled={busy()} onClick={() => void confirm(false)} title="withdraw the confirmation for this account">WITHDRAW CONFIRMATION</button>}>
                    <button class="abtn" disabled={busy()} onClick={() => void confirm(true)}
                      title="I checked claude.ai account settings: usage credits (extra usage) are off for this account">USAGE CREDITS ARE OFF</button>
                  </Show>
                </div>
              </Show>
              <Show when={d().billing.mode === "limit_reached" && !d().billing.resets_at_ms && d().billing.identity}>
                <div class="orch-confirm">
                  <button class="abtn" disabled={busy()} onClick={() => void act("clear_limit", {})}
                    title="the agent gave no reset time: say so once the plan's limit is over">LIMIT IS OVER</button>
                </div>
              </Show>
              <Show when={err()}><div class="ag-empty">{err()}</div></Show>
              <div class="orch-sub">capabilities{d().capabilities.negotiated ? "" : " · not negotiated yet"}</div>
              <div class="orch-kv">
                <For each={d().capabilities.support}>{(c) => <><span>{c.capability.replace(/_/g, " ")}</span><b class={`s-${c.support}`}>{c.support}</b></>}</For>
              </div>
              <OrchTasks paneId={p.paneId} />
            </>
          )}</Show>
        </Show>
      </div>
    </aside>
  );
}
