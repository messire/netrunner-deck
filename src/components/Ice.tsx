import { For, Show, createResource, createSignal } from "solid-js";
import { api } from "../api";
import { toggledOff, unknownMethod, type IceState } from "../ice";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { Badge, Button } from "../ui";

/**
 * PREFERENCES › ICE: each connected deck-server's checks of its agents'
 * commands (`deck.guard.*`): on/off, each rule on/off, the sessions locked
 * after a refusal (UNLOCK). The rules and the decision stay on the server.
 */
export default function Ice(p: { servers: { id: string; name: string }[] }) {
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
  const [state, { mutate, refetch }] = createResource(() => p.id, (id) =>
    api.machine<IceState>(id, "deck.guard.get").catch((e) => ({ error: err(e) })));
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  const ice = () => { const v = state(); return v && !("error" in v) ? (v as IceState) : null; };
  const failure = () => { const v = state() as { error?: string } | undefined; return v?.error ?? null; };
  const call = (method: string, params: Record<string, unknown>) => {
    setBusy(true); setError(null);
    api.machine<IceState>(p.id, method, params)
      .then((v) => (method === "deck.guard.set" ? mutate(v) : refetch()))
      .catch((e) => setError(err(e)))
      .finally(() => setBusy(false));
  };
  return (
    <details class="acc-server ice-node" open>
      <summary><span class="lbl">{p.name.toUpperCase()}</span></summary>
      <Show when={ice()} fallback={
        <p class="micro">{state.loading ? "…" : failure() && unknownMethod(failure()!) ? wording.ice.unsupported : wording.ice.unreachable(failure() ?? "")}</p>}>
        {(v) => (
          <>
            <div class="chat-defaults notify-set">
              <span class="lbl">{lexicon.sections.ice}</span>
              <span class="row-sw">
                <button class="sw" role="switch" aria-checked={v().enabled} aria-label={wording.ice.toggle(p.name)} disabled={busy()}
                        onClick={() => call("deck.guard.set", { enabled: !v().enabled })} />
              </span>
            </div>
            <div class={`ice-rules ${v().enabled ? "" : "off"}`}>
              <For each={v().rules}>{(r) => (
                <div class={`ice-rule ${r.on ? "" : "off"}`}>
                  <Badge size="compact" tone={r.action === "deny" ? "danger" : "warning"}>{r.action === "deny" ? wording.ice.deny : wording.ice.ask}</Badge>
                  <span class="nm" title={`${r.tools}\n${r.patterns.join("\n")}`}>{r.id}</span>
                  <span class="micro">{r.reason}</span>
                  <button class="sw" role="switch" aria-checked={r.on} aria-label={wording.ice.rule(r.id, r.on)} disabled={busy() || !v().enabled}
                          onClick={() => call("deck.guard.set", { off: toggledOff(v().rules, r.id) })} />
                </div>
              )}</For>
            </div>
            <For each={v().problems}>{(x) => <div class="err">{x}</div>}</For>
            <Show when={v().locked.length}>
              <div class="ice-locked">
                <span class="lbl">{wording.ice.locked}</span>
                <For each={v().locked}>{(l) => (
                  <div class="ice-rule">
                    <span class="nm">{l.pane_id}</span>
                    <span class="micro" title={l.reason}>{l.reason}</span>
                    <Button size="compact" disabled={busy()} onClick={() => call("deck.guard.unlock", { pane_id: l.pane_id })}>{wording.ice.unlock}</Button>
                  </div>
                )}</For>
              </div>
            </Show>
            <p class="micro mono">{wording.ice.file(v().file)}</p>
          </>
        )}
      </Show>
      <Show when={error()}>{(e) => <div class="err">{e()}</div>}</Show>
    </details>
  );
}
