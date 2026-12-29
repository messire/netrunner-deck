import { For, Show, type JSX } from "solid-js";
import type { CatalogItem, Origin, RoleDiff } from "../catalog";
import { statsOf } from "../catalogRules";
import { dateOf } from "../constructs";
import { wording } from "../lexicon/copy";
import type { Part } from "../orch";
import { Badge, Notice } from "../ui";

/** Small parts the screens of ADR 0018 share. */
export const Sect = (p: { title: string; children: JSX.Element }) => <section aria-label={p.title}><h4>{p.title}</h4>{p.children}</section>;
export const Fact = (p: { k: string; children: JSX.Element }) => <><dt>{p.k}</dt><dd>{p.children}</dd></>;
/** A part that did not answer says why; with something to show it may be out of date. One that is absent says nothing. */
export const Lost = (p: { part: Part<unknown> }) => <Show when={p.part.is === "lost" && p.part}>{(x) => <Notice tone="warning"><span role="alert">{"data" in x() ? wording.work.stale(x().why) : wording.work.noAnswer(x().why)}</span></Notice>}</Show>;

/** Who made a version; the task it came from can be opened. */
export function OriginText(p: { o: Origin; onTask: (id: string) => void }) {
  const task = () => ("task" in p.o ? p.o.task : null);
  return <>{wording.catalog.origins[p.o.by]}<Show when={task()}>{(t) => <> · <button type="button" class="tk-link" onClick={() => p.onTask(t())}>{wording.catalog.itsTask}</button></>}</Show></>;
}

/** Two versions of a role, field by field. */
export const DiffFields = (p: { d: RoleDiff }) => (
  <Show when={p.d.fields.length} fallback={<p class="micro">{wording.catalog.sameText}</p>}><For each={p.d.fields}>{(f) => <>
    <p class="micro">{wording.catalog.fields[f.field] ?? f.field}</p>
    <div class="hs-diff cv-diff"><For each={f.before ? f.before.split("\n") : []}>{(l) => <div class="del">-{l}</div>}</For><For each={f.after ? f.after.split("\n") : []}>{(l) => <div class="add">+{l}</div>}</For></div>
  </>}</For></Show>
);

/** Which tasks used it, and how each version did in them. */
export function Uses(p: { uses: CatalogItem["uses"]; onTask: (id: string) => void }) {
  const w = () => wording.catalog;
  return (
    <Show when={p.uses.length} fallback={<p class="ct-text">{w().notUsed}</p>}>
      <ul class="ct-lines"><For each={statsOf(p.uses)}>{(s) => <li>{w().stat(s.version, s.ok, s.used)}</li>}</For></ul>
      <ul class="ct-log cv-uses"><For each={[...p.uses].sort((a, b) => b.at_ms - a.at_ms).slice(0, 50)}>{(u) => <li><button type="button" class="tk-link" onClick={() => p.onTask(u.task)}>{w().itsTask}</button> <Badge size="compact" tone={u.ok ? "success" : "danger"}>{u.ok ? w().wentWell : w().wentWrong}</Badge> <span class="micro">{w().version(u.version)} · {dateOf(u.at_ms)}</span></li>}</For></ul>
    </Show>
  );
}
