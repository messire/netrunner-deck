import { For, Show, createResource, createSignal, onCleanup } from "solid-js";
import { api } from "../api";
import { logLines, pluginHooks, pluginState, unknownMethod, type PluginInfo, type PluginLog } from "../ice";
import { wording } from "../lexicon/copy";
import { Badge, Button, NodeSection, Notice, Switch } from "../ui";
import Personas from "./Personas";

/**
 * PREFERENCES › CYBERWARE: the plugins of each connected server (Herdr's
 * plugin format and `plugin.*` methods, which deck-server keeps): on/off,
 * REMOVE, the last lines of their logs, and INSTALL from a folder on that
 * machine. Below them, the personas of the bots they send as. The server runs them; Deck only manages the list.
 */
export default function Cyberware(p: { servers: { id: string; name: string }[] }) {
  return (
    <div class="ice">
      <For each={p.servers} fallback={<p class="set-h">{wording.config.none}</p>}>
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
    api.machine<{ logs: PluginLog[] }>(id, "plugin.log.list", { limit: 200 }).then((v) => v.logs ?? []).catch(() => [] as PluginLog[]));
  // A startup command can fail, or run again, while the page is open.
  const timer = setInterval(() => { if (!logs.loading) refetchLogs(); }, 3000);
  onCleanup(() => clearInterval(timer));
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
    <NodeSection kind="service" name={p.name} error={error()}>
      <Show when={plugins()} fallback={
        <p class="set-h">{list.loading ? "…" : failure() && unknownMethod(failure()!) ? wording.cyberware.unsupported : wording.cyberware.unreachable(failure() ?? "")}</p>}>
        {(ps) => (
          <>
            <div class="ice-rules plugs">
              <Show when={ps().length} fallback={<p class="set-h">{wording.cyberware.none}</p>}>
                <For each={ps()}>{(x) => (
                  <>
                    <div class={`ui-tr ice-rule ${x.enabled ? "" : "off"}`}>
                      <span class="marks">
                        <Badge size="compact">{x.version}</Badge>
                        <Show when={pluginState(x, logs.latest ?? [])}>
                          {(state) => <Badge size="compact" tone={state() === "failed" ? "danger" : "success"}>{wording.cyberware.state[state()]}</Badge>}
                        </Show>
                      </span>
                      <span class="nm" title={`${x.plugin_id}\n${x.plugin_root}`}>{x.name}</span>
                      <span class="set-h" title={x.description ?? undefined}>{pluginHooks(x) || x.description || x.plugin_id}</span>
                      <Button size="compact" onClick={() => setOpen(open() === x.plugin_id ? null : x.plugin_id)}>{wording.cyberware.log}</Button>
                      <Button size="compact" variant="danger" disabled={busy()} onClick={() => call("plugin.unlink", { plugin_id: x.plugin_id })}>{wording.cyberware.remove}</Button>
                      <Switch checked={x.enabled} label={wording.cyberware.toggle(x.name)} disabled={busy()} onChange={(on) => call(on ? "plugin.enable" : "plugin.disable", { plugin_id: x.plugin_id })} />
                    </div>
                    <For each={x.warnings ?? []}>{(w) => <Notice tone="warning">{w}</Notice>}</For>
                    <Show when={open() === x.plugin_id}>
                      <pre class="ice-log">{logLines((logs.latest ?? []).filter((l) => l.plugin_id === x.plugin_id)).join("\n") || "—"}</pre>
                    </Show>
                  </>
                )}</For>
              </Show>
            </div>
            <div class="ice-install">
              <input class="ui-field" placeholder={wording.cyberware.path} aria-label={wording.cyberware.path} value={path()}
                     onInput={(e) => setPath(e.currentTarget.value)} onKeyDown={(e) => { if (e.key === "Enter") install(); }} />
              <Button variant="primary" size="compact" disabled={busy() || !path().trim()} onClick={install}>{wording.cyberware.install}</Button>
            </div>
            <Personas server={p.id} plugins={ps().map((x) => x.plugin_id).join()} />
          </>
        )}
      </Show>
    </NodeSection>
  );
}
