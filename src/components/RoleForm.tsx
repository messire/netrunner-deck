import { For, Show, createSignal, type JSX } from "solid-js";
import type { Role, RoleShort, RoleShow } from "../catalog";
import { EMPTY_ROLE, LIMITS, badLimit, changedRole, fieldsOf, goodId, idFrom, parseRole, type RoleFields } from "../catalogRules";
import { plain } from "../constructs";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { orch } from "../orchPart";
import { Button, Dialog, Notice, Switch } from "../ui";

export const Field = (p: { label: string; hint?: string; children: JSX.Element }) => <label class="cv-f"><span class="ct-k">{p.label}</span>{p.children}<Show when={p.hint}>{(h) => <span class="micro">{h()}</span>}</Show></label>;
export interface NodeRef { id: string; name: string }
export const NodePick = (p: { nodes: NodeRef[]; value: string; onPick: (id: string) => void }) => (
  <Show when={p.nodes.length > 1}><select class="ui-field asel cv-sel" aria-label={lexicon.entities.node.one} value={p.value} onChange={(e) => p.onPick(e.currentTarget.value)}><For each={p.nodes}>{(n) => <option value={n.id} selected={n.id === p.value}>{n.name}</option>}</For></select></Show>
);
const isConflict = (e: unknown) => /\b(conflict|stale)\b/.test(String(e));

/** A role, new or changed. `of`: the one as the user read it; its revision goes out, and the node refuses an older one. What was typed stays on an error. */
export function RoleForm(p: { nodes: NodeRef[]; of?: RoleShow; roles: (node: string) => RoleShort[]; onDone: (node: string, id: string) => void; onClose: () => void }) {
  const w = () => wording.catalog;
  const was: Role = p.of ? p.of.version.body : EMPTY_ROLE;
  const [node, setNode] = createSignal(p.nodes[0].id);
  const [f, setF] = createSignal<RoleFields>(fieldsOf(was));
  const [title, setTitle] = createSignal(""), [id, setId] = createSignal(""), [note, setNote] = createSignal("");
  const [busy, setBusy] = createSignal(false), [error, setError] = createSignal<string | null>(null);
  const put = (k: keyof RoleFields) => (e: { currentTarget: { value: string } }) => setF({ ...f(), [k]: e.currentTarget.value });
  const wrong = () => { const l = badLimit(f()); return l ? w().badLimit(w().limits[l]) : !p.of && !title().trim() ? w().needsTitle : !p.of && !goodId(id()) ? w().badId : !Object.keys(changedRole(was, f())).length ? w().nothingChanged : null; };
  const send = async () => {
    if (busy() || wrong()) return;
    setBusy(true); setError(null);
    const role = changedRole(was, f());
    try {
      const r = await (p.of ? orch<RoleShow>(node(), "role.edit", { id: p.of.item.id, revision: p.of.item.revision, note: note().trim(), role }) : orch<RoleShow>(node(), "role.create", { id: id(), title: title().trim(), role }));
      p.onDone(node(), r.item.id);
    } catch (e) { setError(isConflict(e) ? (p.of ? w().conflictForm : w().taken) : plain(e)); setBusy(false); }
  };
  let first!: HTMLInputElement;
  const name = () => (p.of ? w().editTitle(p.of.item.title) : w().newRole);
  const Area = (q: { k: "instructions" | "result" | "accept" | "needs" | "prefer"; rows: number }) => <textarea class="ui-field arc-q wide" rows={q.rows} value={f()[q.k]} disabled={busy()} onInput={put(q.k)} />;
  return (
    <Dialog size="wide" class="ct-box cv-form" icon="action.edit" label={name()} title={`${name()}`} busy={busy()} dismiss="press" onClose={() => p.onClose()} initialFocus={() => first}
      actions={<><span class="micro">{wrong()}</span><span class="sp" /><Button keyName="Esc" onClick={() => p.onClose()}>{lexicon.verbs.cancel}</Button><Button variant="primary" disabled={busy() || wrong() !== null} onClick={() => void send()}>{p.of ? w().saveVersion(p.of.item.last + 1) : w().create}</Button></>}>
      <div class="ct-body">
        <Show when={error()}>{(e) => <Notice tone="danger"><span role="alert">{e()}</span></Notice>}</Show>
        <Show when={!p.of} fallback={<Field label={w().note} hint={w().noteHint}><input class="ui-field arc-q wide" ref={(el) => (first = el)} value={note()} disabled={busy()} onInput={(e) => setNote(e.currentTarget.value)} /></Field>}>
          <NodePick nodes={p.nodes} value={node()} onPick={(n) => { setNode(n); setF({ ...f(), parent: "" }); }} />
          <Field label={w().name}><input class="ui-field arc-q wide" ref={(el) => (first = el)} value={title()} disabled={busy()} onInput={(e) => { const t = e.currentTarget.value; if (id() === idFrom(title())) setId(idFrom(t)); setTitle(t); }} /></Field>
          <Field label={w().id} hint={w().idHint}><input class="ui-field arc-q wide" value={id()} disabled={busy()} onInput={(e) => setId(e.currentTarget.value)} /></Field>
        </Show>
        <Field label={w().parent} hint={w().parentHint}><select class="ui-field asel cv-sel" disabled={busy()} onChange={put("parent")}><option value="" selected={!f().parent}>{w().noParent}</option><For each={p.roles(node()).filter((r) => r.id !== p.of?.item.id)}>{(r) => <option value={r.id} selected={r.id === f().parent}>{r.title}</option>}</For></select></Field>
        <Field label={w().purpose}><input class="ui-field arc-q wide" value={f().purpose} disabled={busy()} onInput={put("purpose")} /></Field>
        <Field label={w().instructions}><Area k="instructions" rows={6} /></Field>
        <Field label={w().result}><Area k="result" rows={2} /></Field>
        <Field label={w().accept} hint={w().onePerLine}><Area k="accept" rows={3} /></Field>
        <Field label={w().needs} hint={w().needsHint}><Area k="needs" rows={2} /></Field>
        <Field label={w().prefers} hint={w().prefersHint}><Area k="prefer" rows={2} /></Field>
        <div class="cv-limits"><For each={LIMITS}>{(k) => <Field label={w().limits[k]}><input class="ui-field arc-q wide" inputmode="numeric" value={f()[k]} disabled={busy()} onInput={put(k)} /></Field>}</For></div>
        <Field label={w().scope} hint={w().scopeHint}><input class="ui-field arc-q wide" value={f().scope} disabled={busy()} onInput={put("scope")} /></Field>
        <div class="ct-row"><Switch checked={f().may_delegate} disabled={busy()} label={w().delegate} onChange={(may_delegate) => setF({ ...f(), may_delegate })} /><span>{w().delegate}</span></div>
      </div>
    </Dialog>
  );
}

/** A role from another Deck, as text. It counts for nothing until the user chooses its version. */
export function RoleImport(p: { nodes: NodeRef[]; onDone: (node: string, id: string) => void; onClose: () => void }) {
  const w = () => wording.catalog;
  const [node, setNode] = createSignal(p.nodes[0].id), [text, setText] = createSignal(""), [as, setAs] = createSignal("");
  const [busy, setBusy] = createSignal(false), [error, setError] = createSignal<string | null>(null);
  const role = () => parseRole(text());
  const off = () => busy() || !role() || (as() !== "" && !goodId(as()));
  const send = async () => {
    if (off()) return;
    setBusy(true); setError(null);
    try { const r = await orch<RoleShow>(node(), "role.import", { role: role(), as: as() || null }); p.onDone(node(), r.item.id); } catch (e) { setError(isConflict(e) ? w().taken : plain(e)); setBusy(false); }
  };
  let first!: HTMLTextAreaElement;
  return (
    <Dialog size="wide" class="ct-box cv-form" icon="action.edit" label={w().importTitle} title={`${w().importTitle}`} busy={busy()} dismiss="press" onClose={() => p.onClose()} initialFocus={() => first}
      actions={<><Button keyName="Esc" onClick={() => p.onClose()}>{lexicon.verbs.cancel}</Button><Button variant="primary" disabled={off()} onClick={() => void send()}>{w().import}</Button></>}>
      <div class="ct-body">
        <Show when={error()}>{(e) => <Notice tone="danger"><span role="alert">{e()}</span></Notice>}</Show>
        <NodePick nodes={p.nodes} value={node()} onPick={setNode} />
        <Field label={w().importText} hint={w().importHint}><textarea ref={(el) => (first = el)} class="ui-field arc-q wide cv-code" rows={9} value={text()} disabled={busy()} onInput={(e) => setText(e.currentTarget.value)} /></Field>
        <Show when={text().trim() && !role()}><Notice tone="warning">{w().notARole}</Notice></Show>
        <Show when={role()}>{(r) => <dl class="ct-facts"><dt>{w().name}</dt><dd>{r().title}</dd><dt>{w().purpose}</dt><dd>{r().version.body.purpose}</dd></dl>}</Show>
        <Field label={w().asId} hint={w().asHint}><input class="ui-field arc-q wide" value={as()} placeholder={role()?.id} disabled={busy()} onInput={(e) => setAs(e.currentTarget.value)} /></Field>
      </div>
    </Dialog>
  );
}
