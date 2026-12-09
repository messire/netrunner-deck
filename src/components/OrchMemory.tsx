import { For, Show, createResource, createSignal } from "solid-js";
import { api, type OrchMemoryRecord } from "../api";

/**
 * Deck's memory (OR-06): the user's rules, facts and notes for this
 * session's account and folder, and the notes agents left (unverified
 * until the user confirms one). Agents read it only through the
 * deck_memory_search tool, when the user grants it to a task.
 */
type List = { records: OrchMemoryRecord[]; damaged: string[]; halted: string | null; project: string | null };

const scopeLabel = (r: OrchMemoryRecord) =>
  r.scope.scope === "user" ? "account" : r.scope.scope === "project" ? "this folder" : `task ${r.scope.task.split("-").pop()}`;

export default function OrchMemory(p: { server: string; pane: string }) {
  const [open, setOpen] = createSignal(false);
  const [list, { refetch }] = createResource(
    () => (open() ? p.pane : null),
    () => api.orchCall<List>(p.server, "memory.list", { pane_id: p.pane }),
  );
  const [text, setText] = createSignal("");
  const [kind, setKind] = createSignal("rule");
  const [scope, setScope] = createSignal("project");
  const [busy, setBusy] = createSignal(false);
  const [err, setErr] = createSignal("");
  const run = async (method: string, params: Record<string, unknown>) => {
    setBusy(true); setErr("");
    try { await api.orchCall(p.server, `memory.${method}`, { pane_id: p.pane, ...params }); await refetch(); return true; }
    catch (e) { setErr(String(e)); return false; } finally { setBusy(false); }
  };
  const add = async () => {
    if (await run("add", { text: text().trim(), kind: kind(), scope: scope() })) setText("");
  };
  return (
    <div class="orch-memory">
      <button class="orch-sub orch-toggle" onClick={() => setOpen(!open())}>{open() ? "▾" : "▸"} memory</button>
      <Show when={open()}>
        <Show when={list()?.halted}>{(h) => <div class="ag-empty">memory store halted: {h()}</div>}</Show>
        <Show when={list()?.damaged.length}>
          <div class="ag-empty">{list()!.damaged.length} record(s) changed outside Deck: not used</div>
        </Show>
        <div class="orch-task-new">
          <textarea rows="2" maxLength={2000} placeholder="a rule, fact or note to keep (no credentials)" value={text()}
            onInput={(e) => setText(e.currentTarget.value)} />
          <div class="orch-task-acts">
            <select value={kind()} onChange={(e) => setKind(e.currentTarget.value)}>
              <option value="rule">rule</option><option value="fact">fact</option><option value="note">note</option>
            </select>
            <select value={scope()} onChange={(e) => setScope(e.currentTarget.value)}>
              <option value="project">this folder</option><option value="user">whole account</option>
            </select>
            <button class="abtn" disabled={busy() || !text().trim()} onClick={() => void add()}>KEEP</button>
          </div>
        </div>
        <Show when={err()}><div class="ag-empty">{err()}</div></Show>
        <Show when={list() && !list()!.records.length}><div class="micro">nothing kept yet</div></Show>
        <For each={list()?.records ?? []}>{(r) => (
          <div class={`orch-mem ${r.verified ? "v" : "u"}`}>
            <span>{r.kind.toUpperCase()}{r.verified ? "" : " · unverified"}</span>
            <span class="micro"> · {scopeLabel(r)} · {r.origin.by === "user" ? "you" : `agent, task ${r.origin.task.split("-").pop()}`} · v{r.version}</span>
            <div>{r.text}</div>
            <div class="orch-task-acts">
              <Show when={!r.verified}>
                <button class="abtn" disabled={busy()} title="you vouch for it: it becomes a fact"
                  onClick={() => void run("confirm", { id: r.id, version: r.version, kind: "fact" })}>AS FACT</button>
                <button class="abtn" disabled={busy()} title="you vouch for it: it becomes a rule"
                  onClick={() => void run("confirm", { id: r.id, version: r.version, kind: "rule" })}>AS RULE</button>
              </Show>
              <button class="xbtn" disabled={busy()} title="delete: the text is erased"
                onClick={() => void run("delete", { id: r.id, version: r.version })}>×</button>
            </div>
          </div>
        )}</For>
      </Show>
    </div>
  );
}
