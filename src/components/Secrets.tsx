import { For, Index, Show, createEffect, createMemo, createSignal, onCleanup } from "solid-js";
import Reveal from "./Reveal";
import { api } from "../api";
import { applyRows, parseEnv, rowsOf, validKey, type EnvDoc, type EnvRow } from "../secrets";
import type { MachineView } from "../servers";
import { createVault, type CopyPlan, type EnvFile, type Refusal } from "../vault";
import { wording } from "../lexicon/copy";
import { Button, IconButton, Notice, FoldIcon, Icon } from "../ui";

interface Row extends EnvRow { shown: boolean }
/** COPY TO waiting for its confirmation. */
interface Pending { to: MachineView; plan: CopyPlan }
/** Why nothing was written; `to`: on the machine COPY TO was for. */
interface Refused { why: Refusal; to?: string }

const errorOf = (e: unknown) => String(e).replace(/^Error: /, "");
const vault = createVault(api.machine);

/**
 * PREFERENCES › SECRETS: `~/.claude/.env` on one machine at a time (every
 * machine with a connected server; the selected session's first), the
 * environment Claude Code reads there, as a KEY / VALUE table. Read and
 * written over that server's connection (`src/vault.ts`; answered by Deck's
 * bridge there); COPY TO merges this file into another machine's by key. Deck holds the values only while this panel is open.
 */
export default function Secrets(p: { machines: MachineView[]; active?: string; onDirty: (dirty: boolean) => void }) {
  const [picked, setPicked] = createSignal<string | null>(null);
  const [dirty, setDirty] = createSignal(false);
  const current = () => p.machines.find((m) => m.key === picked()) ?? p.machines.find((m) => m.key === p.active) ?? p.machines[0];
  createEffect(() => p.onDirty(dirty()));
  onCleanup(() => p.onDirty(false));
  return (
    <div class="secrets">
      <Show when={p.machines.length} fallback={<p class="set-h">{wording.vault.none}</p>}>
        <div class="sec-tabs ui-seg" role="tablist" aria-label="machine">
          <For each={p.machines}>{(m) => (
            <button class={current()?.key === m.key ? "on" : ""} role="tab" aria-selected={current()?.key === m.key}
                    disabled={dirty() && current()?.key !== m.key} title={dirty() && current()?.key !== m.key ? "SAVE or RELOAD first" : m.name}
                    onClick={() => setPicked(m.key)}>{m.name}</button>
          )}</For>
        </div>
        {/* Keyed by the machine's key, not its object: the server list is
            rebuilt on every refresh, and a new object must not remount the
            table and throw away what is being typed. */}
        <Show when={current()?.key} keyed>
          {(key) => <Machine machine={current()!} others={p.machines.filter((x) => x.key !== key)} onDirty={setDirty} />}
        </Show>
      </Show>
    </div>
  );
}

function Machine(p: { machine: MachineView; others: MachineView[]; onDirty: (dirty: boolean) => void }) {
  const [file, setFile] = createSignal<EnvFile | null>(null);
  const [doc, setDoc] = createSignal<EnvDoc>(parseEnv(""));
  const [rows, setRows] = createSignal<Row[]>([]);
  const [loading, setLoading] = createSignal(false);
  const [saving, setSaving] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  const [refused, setRefused] = createSignal<Refused | null>(null);
  const [copyMenu, setCopyMenu] = createSignal(false);
  const [pending, setPending] = createSignal<Pending | null>(null);
  const [copied, setCopied] = createSignal<string | null>(null);

  const load = () => {
    setLoading(true); setError(null); setRefused(null); setPending(null);
    vault.read(p.machine.id)
      .then((f) => {
        const d = parseEnv(f.text);
        setFile(f); setDoc(d); setRows(rowsOf(d).map((r) => ({ ...r, shown: false })));
      })
      .catch((e) => setError(errorOf(e)))
      .finally(() => setLoading(false));
  };
  load();

  const text = createMemo(() => applyRows(doc(), rows()));
  const bad = createMemo(() => rows().some((r) => !validKey(r.key) && (r.key !== "" || r.value !== "")));
  const changed = createMemo(() => !!file() && text() !== file()!.text);
  createEffect(() => p.onDirty(changed()));
  const edit = (i: number, patch: Partial<Row>) => setRows((rs) => rs.map((r, j) => (j === i ? { ...r, ...patch } : r)));
  const add = () => setRows((rs) => [...rs, { line: null, key: "", value: "", shown: true }]);
  const remove = (i: number) => setRows((rs) => rs.filter((_, j) => j !== i));
  /** Refused, the rows stay, and RELOAD reads what is there. */
  const save = () => {
    setSaving(true); setError(null); setRefused(null); setCopied(null);
    vault.save(p.machine.id, file()!, text())
      .then((why) => { if (why) setRefused({ why }); else load(); })
      .catch((e) => setError(errorOf(e)))
      .finally(() => setSaving(false));
  };

  /** COPY TO: read the target's file and say what the merge would do. */
  const copyTo = (to: MachineView) => {
    setCopyMenu(false); setError(null); setRefused(null); setCopied(null); setSaving(true);
    vault.preview(to.id, file()!.text)
      .then((plan) => { if (plan === "old") setRefused({ why: plan, to: to.name }); else setPending({ to, plan }); })
      .catch((e) => setError(`${to.name}: ${errorOf(e)}`))
      .finally(() => setSaving(false));
  };
  /** Writes what was previewed. Refused, that preview is void, and COPY TO makes a new one. */
  const confirmCopy = () => {
    const c = pending();
    if (!c) return;
    setSaving(true); setError(null);
    vault.copy(c.to.id, c.plan)
      .then((why) => { setPending(null); if (why) setRefused({ why, to: c.to.name }); else setCopied(`copied to ${c.to.name}`); })
      .catch((e) => setError(`${c.to.name}: ${errorOf(e)}`))
      .finally(() => setSaving(false));
  };
  const busy = () => loading() || saving();
  const refusal = () => {
    const r = refused();
    if (!r) return null;
    if (r.why === "old") return `${r.to ? `${r.to}: ` : ""}${wording.vault.tooOld}`;
    return r.to ? wording.vault.changedThere(r.to) : wording.vault.changed;
  };

  return (
    <div class="conn-machine sec-machine">
      <div class="sec-h">
        <span class="sec-path" title={file()?.path}>{file()?.path ?? "~/.claude/.env"}</span>
        <span class="sp" />
        <div class="sec-copy">
          <Button disabled={busy() || !file()?.exists || changed() || !p.others.length || !!pending()} aria-haspopup="menu" aria-expanded={copyMenu()}
                  title={changed() ? "SAVE or RELOAD first" : !p.others.length ? wording.vault.noTarget : "merge this file into another machine's .env"}
                  onClick={() => setCopyMenu(!copyMenu())}>COPY TO <FoldIcon open /></Button>
          <Reveal as="menu" when={copyMenu()}>
            <div class="sec-menu ui-pop" role="menu" onMouseLeave={() => setCopyMenu(false)}>
              <For each={p.others}>{(m) => <button class="ui-row" role="menuitem" onClick={() => copyTo(m)}>{m.name}</button>}</For>
            </div>
          </Reveal>
        </div>
        <Button disabled={busy()} onClick={load} title={changed() ? "discard the changes and read the file again" : "read the file again"}>RELOAD</Button>
        <Button variant="primary" disabled={!changed() || bad() || busy()} onClick={save}>{saving() ? "…" : "SAVE"}</Button>
      </div>
      <Reveal when={pending()}>
        {(c) => (
          <div class="sec-confirm" role="alert">
            <Notice tone="warning">{c().plan.added} new, {c().plan.replaced} replaced on <b>{c().to.name}</b></Notice>
            <Button variant="primary" disabled={saving() || (c().plan.added === 0 && c().plan.replaced === 0)} onClick={confirmCopy}>COPY</Button>
            <Button disabled={saving()} onClick={() => setPending(null)}>CANCEL</Button>
          </div>
        )}
      </Reveal>
      <Show when={file()} fallback={<div class="micro">{loading() ? "reading…" : ""}</div>}>
        {(f) => (
          <>
            <Show when={!f().exists}>
              <p class="set-h">No .env on this machine yet. SAVE creates it.</p>
            </Show>
            <table class="ui-table sec-table">
              <thead><tr><th>KEY</th><th>VALUE</th><th /></tr></thead>
              <tbody>
                <Index each={rows()} fallback={<tr><td colspan="3" class="micro">no entries</td></tr>}>
                  {(r, i) => (
                    <tr>
                      <td>
                        <input class={`ui-field sec-key${r().key && !validKey(r().key) ? " invalid" : ""}`} aria-invalid={!!r().key && !validKey(r().key)} value={r().key} placeholder="KEY"
                               aria-label="key" spellcheck={false} autocomplete="off"
                               onInput={(e) => edit(i, { key: e.currentTarget.value.trim() })} />
                      </td>
                      <td><div class="sec-val">
                        <input class="ui-field" type={r().shown ? "text" : "password"} value={r().value} placeholder="value" aria-label={`value of ${r().key || "new key"}`}
                               spellcheck={false} autocomplete="off" onInput={(e) => edit(i, { value: e.currentTarget.value })} />
                        <IconButton aria-pressed={r().shown} title={r().shown ? "hide the value" : "show the value"}
                                label={r().shown ? "hide value" : "show value"} onClick={() => edit(i, { shown: !r().shown })}><Icon name={r().shown ? "action.conceal" : "action.show"} /></IconButton></div>
                      </td>
                      <td class="act"><IconButton variant="danger" title="delete this entry" label={`delete ${r().key || "entry"}`} onClick={() => remove(i)}><Icon name="action.remove" /></IconButton></td>
                    </tr>
                  )}
                </Index>
              </tbody>
            </table>
            <div class="set-acts">
              <Button onClick={add} icon={<Icon name="action.add" />}>ADD</Button>
              <Show when={bad()}><div role="alert"><Notice tone="danger">a key is letters, digits and _, not starting with a digit</Notice></div></Show>
              <Show when={changed() && !bad()}><Notice tone="warning">unsaved changes · SAVE or RELOAD</Notice></Show>
              <Show when={!changed() && copied()}>{(c) => <Notice tone="success">{c()}</Notice>}</Show>
            </div>
          </>
        )}
      </Show>
      <Show when={error() ?? refusal()}>{(e) => <div role="alert"><Notice tone="danger">{e()}</Notice></div>}</Show>
    </div>
  );
}
