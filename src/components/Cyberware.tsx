import { For, Show, createResource, createSignal } from "solid-js";
import { api } from "../api";
import { logLines, pluginHooks, unknownMethod, type PluginInfo, type PluginLog } from "../ice";
import { wording } from "../lexicon/copy";
import { Badge, Button } from "../ui";

/**
 * PREFERENCES › CYBERWARE: the plugins of each connected server (Herdr's
 * plugin format and `plugin.*` methods, which deck-server keeps): on/off,
 * REMOVE, the last lines of their logs, and INSTALL from a folder on that
 * machine. The server runs them; Deck only manages the list.
 */
export default function Cyberware(p: { servers: { id: string; name: string }[] }) {
  return (
    <div class="ice">
      <For each={p.servers} fallback={<p class="micro">{wording.config.none}</p>}>
        {(s) => <Node id={s.id} name={s.name} />}
      </For>
    </div>
  );
}

const err = (e: unknown) => String(e).replace(/^Error: /, "");

function Node(p: { id: string; name: string }) {
  const [list, { refetch }] = createResource(() => p.id, (id) =>
    api.machine<{ plugins: PluginInfo[] }>(id, "plugin.list").catch((e) => ({ error: err(e) })));
  const [logs, { refetch: refetchLogs }] = createResource(() => p.id, (id) =>
    api.machine<{ logs: PluginLog[] }>(id, "plugin.log.list", { limit: 50 }).then((v) => v.logs ?? []).catch(() => [] as PluginLog[]));
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  const [path, setPath] = createSignal("");
  const [open, setOpen] = createSignal<string | null>(null);
  const plugins = () => { const v = list(); return v && !("error" in v) ? (v as { plugins: PluginInfo[] }).plugins ?? [] : null; };
  const failure = () => (list() as { error?: string } | undefined)?.error ?? null;
  const call = (method: string, params: Record<string, unknown>, after?: () => void) => {
    setBusy(true); setError(null);
    api.machine(p.id, method, params)
      .then(() => { after?.(); refetch(); refetchLogs(); })
      .catch((e) => setError(err(e)))
      .finally(() => setBusy(false));
  };
  const install = () => { const dir = path().trim(); if (dir) call("plugin.link", { path: dir, enabled: true }, () => setPath("")); };
  return (
    <details class="acc-server ice-node" open>
      <summary><span class="lbl">{p.name.toUpperCase()}</span></summary>
      <Show when={plugins()} fallback={
        <p class="micro">{list.loading ? "…" : failure() && unknownMethod(failure()!) ? wording.cyberware.unsupported : wording.cyberware.unreachable(failure() ?? "")}</p>}>
        {(ps) => (
          <>
            <div class="ice-rules">
              <Show when={ps().length} fallback={<p class="micro">{wording.cyberware.none}</p>}>
                <For each={ps()}>{(x) => (
                  <>
                    <div class={`ice-rule ${x.enabled ? "" : "off"}`}>
                      <Badge size="compact">{x.version}</Badge>
                      <span class="nm" title={`${x.plugin_id}\n${x.plugin_root}`}>{x.name}</span>
                      <span class="micro" title={x.description ?? undefined}>{pluginHooks(x) || x.description || x.plugin_id}</span>
                      <Button size="compact" onClick={() => setOpen(open() === x.plugin_id ? null : x.plugin_id)}>{wording.cyberware.log}</Button>
                      <Button size="compact" variant="danger" disabled={busy()} onClick={() => call("plugin.unlink", { plugin_id: x.plugin_id })}>{wording.cyberware.remove}</Button>
                      <button class="sw" role="switch" aria-checked={x.enabled} aria-label={wording.cyberware.toggle(x.name)} disabled={busy()}
                              onClick={() => call(x.enabled ? "plugin.disable" : "plugin.enable", { plugin_id: x.plugin_id })} />
                    </div>
                    <For each={x.warnings ?? []}>{(w) => <div class="err">{w}</div>}</For>
                    <Show when={open() === x.plugin_id}>
                      <pre class="ice-log">{logLines((logs() ?? []).filter((l) => l.plugin_id === x.plugin_id)).join("\n") || "—"}</pre>
                    </Show>
                  </>
                )}</For>
              </Show>
            </div>
            <div class="ice-install">
              <input class="ren mono" placeholder={wording.cyberware.path} aria-label={wording.cyberware.path} value={path()}
                     onInput={(e) => setPath(e.currentTarget.value)} onKeyDown={(e) => { if (e.key === "Enter") install(); }} />
              <Button variant="primary" size="compact" disabled={busy() || !path().trim()} onClick={install}>{wording.cyberware.install}</Button>
            </div>
          </>
        )}
      </Show>
      <Show when={error()}>{(e) => <div class="err">{e()}</div>}</Show>
    </details>
  );
}
