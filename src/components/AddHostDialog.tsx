import { For, Show, createSignal } from "solid-js";
import { machineErrorOf, validateHostForm, type HostForm, type Probed } from "../servers";
import { wording } from "../lexicon/copy";
import { Badge, Button, Dialog, Notice } from "../ui";

/**
 * SERVERS → + ADD: a machine by user, host and port. CHECK lists its servers
 * over SSH and pings each through that machine's bridge; only the ones that
 * answer are offered, each with a checkbox (the preferred one pre-checked).
 * ADD saves the machine and connects the checked ones. Esc closes.
 */
export default function AddHostDialog(p: {
  onProbe: (user: string, host: string, port: number) => Promise<Probed[]>;
  onAdd: (user: string, host: string, port: number, sockets: string[]) => Promise<void>;
  onClose: () => void;
}) {
  const [form, setForm] = createSignal<HostForm>({ user: "", host: "", port: "22" });
  const [bad, setBad] = createSignal<{ field: keyof HostForm; error: string } | null>(null);
  const [busy, setBusy] = createSignal<"check" | "add" | null>(null);
  const [error, setError] = createSignal<string | null>(null);
  const [found, setFound] = createSignal<Probed[] | null>(null);
  const [checked, setChecked] = createSignal<Set<string>>(new Set());
  /** The fields the shown result belongs to (editing them drops it). */
  let checkedFor = "";
  let user!: HTMLInputElement;

  const set = (k: keyof HostForm, v: string) => {
    setForm({ ...form(), [k]: v });
    if (bad()?.field === k) setBad(null);
    if (found() && JSON.stringify(form()) !== checkedFor) { setFound(null); setError(null); }
  };
  const valid = () => {
    const v = validateHostForm(form());
    if (!v.ok) { setBad({ field: v.field, error: v.error }); return null; }
    return v;
  };
  const check = async () => {
    const v = valid();
    if (!v || busy()) return;
    setBusy("check"); setError(null); setFound(null);
    try {
      const list = await p.onProbe(v.user, v.host, v.port);
      checkedFor = JSON.stringify(form());
      setFound(list);
      const pre = list.filter((s) => s.preferred && !s.connected).map((s) => s.socket);
      setChecked(new Set(pre.length ? pre : list.filter((s) => !s.connected).slice(0, 1).map((s) => s.socket)));
    } catch (e) {
      setError(String(e).replace(/^Error: /, ""));
    } finally {
      setBusy(null);
    }
  };
  const add = async () => {
    const v = valid();
    if (!v || busy() || !checked().size) return;
    setBusy("add"); setError(null);
    try {
      await p.onAdd(v.user, v.host, v.port, [...checked()]);
      p.onClose();
    } catch (e) {
      setError(String(e).replace(/^Error: /, ""));
    } finally {
      setBusy(null);
    }
  };
  const toggle = (socket: string) => {
    const s = new Set(checked());
    if (s.has(socket)) s.delete(socket); else s.add(socket);
    setChecked(s);
  };
  /** What was found belongs to what the form says now. */
  const ready = () => !!found()?.length && JSON.stringify(form()) === checkedFor;
  /** Enter in a text field checks, or adds what was checked; elsewhere (a checkbox, a button) it keeps its own meaning. */
  const onEnter = (e: { target?: EventTarget | null }) => {
    const t = e.target as HTMLInputElement | null;
    if (t?.tagName !== "INPUT" || t.type === "checkbox") return false;
    if (ready()) add(); else check();
  };
  const field = (k: keyof HostForm, label: string, extra: Record<string, unknown> = {}) => (
    <label class={`hf ${k}${bad()?.field === k ? " bad" : ""}`}>
      <span class="micro">{label}</span>
      <input class="ui-field" value={form()[k]} onInput={(e) => set(k, e.currentTarget.value)} spellcheck={false} autocomplete="off"
             aria-label={label} aria-invalid={bad()?.field === k} disabled={!!busy()} {...extra} />
    </label>
  );

  return (
    <Dialog onClose={() => p.onClose()} layer="over-panel" class="addhost" label={wording.addNode.title} dismiss="press" keys="box"
      onEnter={onEnter} initialFocus={() => user} focus="next-tick"
      title={<>{wording.addNode.title}</>} icon="action.add" crumb={wording.addNode.about}
      actions={<>
        <Button keyName="Esc" onClick={() => p.onClose()}>CANCEL</Button>
        <Button keyName={ready() ? undefined : "Enter"} disabled={!!busy()} onClick={check}>{busy() === "check" ? "CHECKING…" : "CHECK"}</Button>
        <Button keyName={ready() ? "Enter" : undefined} variant="primary" disabled={!!busy() || !found()?.length || !checked().size} onClick={add}>{busy() === "add" ? wording.addNode.adding : wording.addNode.ok}</Button>
      </>}>
      <div class="hrow">
        {field("user", "USER", { ref: (el: HTMLInputElement) => (user = el), placeholder: "dev" })}
        <span class="at">@</span>
        {field("host", "HOST / ADDRESS", { placeholder: "build-box.example.com" })}
        <span class="at">:</span>
        {field("port", "PORT", { inputmode: "numeric", placeholder: "22" })}
      </div>
      <Show when={bad()}>{(b) => <div class="herr" role="alert"><Notice tone="danger">{b().error}</Notice></div>}</Show>
      <Show when={busy() === "check"}>
        <div class="hbusy micro">{wording.addNode.busy}</div>
      </Show>
      <Show when={error()}>{(e) => <div class="herr" role="alert"><Notice tone="danger">{machineErrorOf(e())}<span class="raw">{e()}</span></Notice></div>}</Show>
      <Show when={found()}>{(list) => (
        <div class="hfound">
          <div class="micro">{wording.addNode.found(list().length)}</div>
          <For each={list()}>{(s) => (
            <label class={`ui-tr hsrv${s.connected ? " on" : ""}`}>
              <input type="checkbox" checked={s.connected || checked().has(s.socket)} disabled={s.connected || !!busy()} onChange={() => toggle(s.socket)} aria-label={wording.addNode.pick(s.name)} />
              <span class="nm">{s.name}<span class="addr" title={s.socket}>{s.socket}</span></span>
              <Badge>{s.kind}</Badge>
              <span>{s.version ? `${s.version}${s.protocol != null ? ` · p${s.protocol}` : ""}` : "—"}</span>
              <Show when={s.connected} fallback={<span />}><Badge tone="success">{wording.addNode.linked}</Badge></Show>
            </label>
          )}</For>
        </div>
      )}</Show>
    </Dialog>
  );
}
