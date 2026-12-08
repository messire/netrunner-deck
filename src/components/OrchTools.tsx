import { For, Show, createResource, createSignal } from "solid-js";
import { api, type OrchToolDescriptor, type OrchToolPolicy, type OrchToolSummary } from "../api";

/**
 * Deck's tools for the agent (OR-04, opt-in): the user turns them on for
 * the pane, defines checks (a program with fixed arguments run in the
 * workspace) and grants tools and checks to each task. deck-server decides
 * every call; the agent cannot widen what is granted.
 */
type Catalog = { tools: OrchToolDescriptor[]; policy: OrchToolPolicy; digests: Record<string, string> };

const useCatalog = (server: string | null) =>
  createResource(() => true, () => api.orchCall<Catalog>(server, "tools.catalog"));

export function OrchTools(p: { server: string | null; pane: string }) {
  const [cat, { refetch }] = useCatalog(p.server);
  const [err, setErr] = createSignal("");
  const [note, setNote] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [id, setId] = createSignal("");
  const [cmd, setCmd] = createSignal("");
  const [cwd, setCwd] = createSignal("");
  const run = async (f: () => Promise<unknown>) => {
    setBusy(true); setErr("");
    try { await f(); await refetch(); return true; } catch (e) { setErr(String(e)); return false; } finally { setBusy(false); }
  };
  const enable = (enabled: boolean) => run(async () => {
    await api.orchCall(p.server, "tools.enable", { pane_id: p.pane, enabled });
    setNote(enabled ? "on: Claude restarts with Deck's tools when idle" : "off: Claude restarts without them when idle");
  });
  const add = async () => {
    // Fixed arguments, split on spaces; no shell runs them.
    const [program, ...args] = cmd().trim().split(/\s+/);
    const check = { id: id().trim(), program, args, cwd: cwd().trim() };
    if (check.id && program && (await run(() => api.orchCall(p.server, "tools.check.set", { check })))) {
      setId(""); setCmd(""); setCwd("");
    }
  };
  return (
    <div class="orch-tools">
      <div class="orch-sub">deck tools</div>
      <div class="orch-task-acts">
        <button class="abtn" disabled={busy()} onClick={() => void enable(true)}
          title="gives this pane's Claude Deck's tools (an MCP server); calls are checked against each task's grants">TOOLS ON</button>
        <button class="abtn" disabled={busy()} onClick={() => void enable(false)}>TOOLS OFF</button>
      </div>
      <Show when={note()}><div class="micro">{note()}</div></Show>
      <Show when={cat()}>{(c) => (<>
        <div class="micro">{c().tools.map((t) => t.name).join(" · ")}</div>
        <For each={Object.values(c().policy.checks)}>{(k) => (
          <div class="orch-ctx-note" title={`timeout ${k.timeout_ms / 1000} s · output ≤ ${k.max_output_bytes} B`}>
            <span>check {k.id}</span> {[k.program, ...k.args].join(" ")}{k.cwd ? ` · in ${k.cwd}` : ""}
            <button class="xbtn" disabled={busy()} title="remove this check"
              onClick={() => void run(() => api.orchCall(p.server, "tools.check.remove", { id: k.id }))}>×</button>
          </div>
        )}</For>
      </>)}</Show>
      <div class="orch-ctx-add">
        <input placeholder="check id, e.g. tests" value={id()} onInput={(e) => setId(e.currentTarget.value)} />
        <input placeholder="program and fixed arguments, e.g. cargo test -q" value={cmd()} onInput={(e) => setCmd(e.currentTarget.value)} />
        <input placeholder="folder in the workspace (optional)" value={cwd()} onInput={(e) => setCwd(e.currentTarget.value)} />
        <button class="abtn" disabled={busy() || !id().trim() || !cmd().trim()} onClick={() => void add()}
          title="runs with your rights, without a shell, in the workspace; no OS sandbox">+ CHECK</button>
      </div>
      <Show when={err()}><div class="ag-empty">{err()}</div></Show>
    </div>
  );
}

/** A task's grants and its tool calls. */
export function TaskTools(p: { server: string | null; task: string }) {
  const [cat, { refetch }] = useCatalog(p.server);
  const [log, { refetch: relog }] = createResource(() => p.task, () =>
    api.orchCall<{ summary: OrchToolSummary }>(p.server, "tools.log", { task_id: p.task }));
  const [err, setErr] = createSignal("");
  const grant = () => cat()?.policy.grants[p.task];
  // A granted check changed since: not approved until renewed.
  const stale = (k: string) => { const d = grant()?.checks[k]; return !!d && d !== cat()?.digests[k]; };
  const send = async (tools: Set<string>, checks: Set<string>, renew: string[] = []) => {
    if (checks.size) tools.add("deck_check");
    setErr("");
    try { await api.orchCall(p.server, "tools.grant", { task_id: p.task, tools: [...tools], checks: [...checks], renew }); await refetch(); await relog(); }
    catch (e) { setErr(String(e)); }
  };
  const current = () => {
    const g = grant();
    // A removed check is no longer grantable: it is left out.
    const known = cat()?.policy.checks ?? {};
    return { tools: new Set(g?.tools ?? []), checks: new Set(Object.keys(g?.checks ?? {}).filter((k) => k in known)) };
  };
  const toggle = (kind: "tools" | "checks", name: string) => {
    const { tools, checks } = current();
    const set = kind === "tools" ? tools : checks;
    if (set.has(name)) set.delete(name); else set.add(name);
    void send(tools, checks);
  };
  const renew = (k: string) => { const { tools, checks } = current(); void send(tools, checks, [k]); };
  const s = () => log()?.summary;
  return (
    <div class="orch-task-tools">
      <Show when={cat()}>{(c) => (
        <div class="orch-task-acts">
          <span class="micro">granted:</span>
          <For each={c().tools.filter((t) => t.name !== "deck_check")}>{(t) => (
            <label class="micro" title={t.purpose}>
              <input type="checkbox" checked={grant()?.tools.includes(t.name) ?? false} onChange={() => toggle("tools", t.name)} /> {t.name}
            </label>
          )}</For>
          <For each={Object.keys(c().policy.checks)}>{(k) => (
            <label class="micro" title="lets the agent run this check through deck_check">
              <input type="checkbox" checked={k in (grant()?.checks ?? {})} onChange={() => toggle("checks", k)} /> check {k}
              <Show when={stale(k)}>
                <button class="xbtn" title="the check changed after it was granted; the agent is refused it until you approve it as it is now"
                  onClick={() => renew(k)}>changed · APPROVE</button>
              </Show>
            </label>
          )}</For>
        </div>
      )}</Show>
      <Show when={s()}>{(x) => (
        <div class="micro">tool calls: {x().done} done · {x().failed + x().timed_out + x().cancelled + x().lost} not finished · {x().refused} refused · catalog loaded {x().listed}×</div>
      )}</Show>
      <Show when={err()}><div class="ag-empty">{err()}</div></Show>
    </div>
  );
}
