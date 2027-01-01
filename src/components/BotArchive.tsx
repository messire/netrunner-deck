import { For, Show, createResource, createSignal } from "solid-js";
import { constructCall } from "../constructStore";
import { dateOf, does, lifeOf, linesOf, periodOf, plain, type Archived, type ArchivePage, type ConstructDetails, type ConstructNode, type ConstructRun, type Migration, type MigratedBot, type MigrationSide } from "../constructs";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { Badge, Button, ChoiceGroup, Dialog, Notice, createArmed, type BadgeTone } from "../ui";
import { Ledger, LifeFacts, Lines, Pages, Runs, createPages } from "./BotDetails";

/** An ended bot and the node that keeps it. Plain values: nothing in the list moves it to another one. */
export interface Kept { id: string; node: string; nodeName: string; skew: number; bot: Archived }
const TONE: Record<string, BadgeTone> = { succeeded: "success", expired: "warning", cancelled: "neutral", replaced: "info" };

/** Bots whose life ended, of every node that keeps them (#121); a node without contact is named, never taken for empty. */
export function Archive(p: { nodes: ConstructNode[]; onOpen: (k: Kept) => void }) {
  const w = () => wording.botArchive;
  const up = () => p.nodes.filter((n) => n.error === null && does(n, "life"));
  const names = (f: (n: ConstructNode) => boolean) => p.nodes.filter(f).map((n) => n.name).join(", ");
  // Each node pages for itself: what is asked for next begins where that node ended.
  let last = new Map<string, number>(), more = new Set<string>();
  const pages = createPages<Kept>(async (query, from) => {
    const asked = up().filter((n) => !from || more.has(n.id));
    if (!from) { last = new Map(); more = new Set(); }
    const got = await Promise.all(asked.map(async (n) => {
      const r = await constructCall(n.id, "archive.list", { ...(query ? { query } : {}), ...(last.has(n.id) ? { before: last.get(n.id) } : {}) }) as ArchivePage;
      if (r.bots.length) last.set(n.id, r.bots.at(-1)!.at_ms);
      if (r.more) more.add(n.id); else more.delete(n.id);
      return r.bots.map((bot): Kept => ({ id: `${n.id}|${bot.id}`, node: n.id, nodeName: n.name, skew: n.skew, bot }));
    }));
    return { rows: got.flat().sort((a, b) => b.bot.at_ms - a.bot.at_ms), more: more.size > 0 };
  }, () => up().map((n) => `${n.id}:${n.archived}`).join());
  return (
    <>
      <Pages of={pages} hint={w().search} none={w().none} nothing={w().nothing} more={w().more}>
        <For each={pages.rows()}>{(k) => (
          <button type="button" class="dc is-kept ui-row" data-kept={k.id} onClick={() => p.onOpen(k)}>
            <span class="dc-h"><b>{k.bot.name}</b><Badge size="compact" tone={TONE[k.bot.outcome] ?? "neutral"}>{wording.constructs.outcomes[k.bot.outcome] ?? k.bot.outcome}</Badge></span>
            <Show when={k.bot.reason}>{(r) => <span class="dc-a">{r()}</span>}</Show>
            <span class="dc-w">{k.nodeName} · {dateOf(k.bot.at_ms - k.skew)}</span>
          </button>
        )}</For>
      </Pages>
      <Show when={names((n) => n.error !== null)}>{(t) => <p class="micro ct-note">{w().unseen(t())}</p>}</Show>
      <Show when={names((n) => n.error === null && !does(n, "life"))}>{(t) => <p class="micro ct-note">{w().tooOld(t())}</p>}</Show>
    </>
  );
}

/** One ended bot: why, with what result, what it did, and the way back. */
export function KeptBox(p: { k: Kept; node: ConstructNode | undefined; now: number; busy: boolean; error: string | null; onRestore: (revision: number) => void; onClose: () => void }) {
  const w = () => wording.botArchive;
  const [part, setPart] = createSignal<"about" | "ledger" | "runs">("about");
  const [more] = createResource(() => p.k.id, async () => {
    const [d, h] = await Promise.all([constructCall(p.k.node, "get", { id: p.k.bot.id }), constructCall(p.k.node, "history", { id: p.k.bot.id, limit: 60 })]);
    return { d: d as ConstructDetails, runs: h.runs as ConstructRun[] };
  });
  const seen = () => (more.state === "errored" ? undefined : more.latest);
  const lost = () => !p.node || p.node.error !== null;
  const parts = () => (["about", ...(p.node && does(p.node, "ledger") ? ["ledger" as const] : []), "runs"] as const);
  const why = () => seen()?.d.life?.ended?.reason ?? p.k.bot.reason ?? w().noReason;
  const proof = () => seen()?.d.life?.ended?.proof ?? p.k.bot.proof;
  return (
    <Dialog size="wide" class="ct-box" icon="nav.archive" label={p.k.bot.name} title={`${p.k.bot.name}`} crumb={p.k.nodeName} busy={p.busy} hint={wording.constructs.restoreHint} onClose={() => p.onClose()}
      actions={<><Button variant="success" disabled={p.busy || lost() || !seen()} onClick={(e) => { if (e.detail < 2) p.onRestore(seen()!.d.revision); }}>{wording.constructs.restore}</Button><Button keyName="Esc" onClick={() => p.onClose()}>{lexicon.verbs.close}</Button></>}>
      <ChoiceGroup size="compact" label={wording.constructs.parts.label} value={part()} onChange={setPart} items={parts().map((id) => ({ id, get label() { return wording.constructs.parts[id]; } }))} />
      <div class="ct-body">
        <p class="ct-text ct-now"><Badge tone={TONE[p.k.bot.outcome] ?? "neutral"}>{wording.constructs.outcomes[p.k.bot.outcome] ?? p.k.bot.outcome}</Badge> {dateOf(p.k.bot.at_ms - p.k.skew)}</p>
        <Show when={lost()}><Notice tone="warning">{wording.constructs.strayed.lost(p.k.bot.name)}</Notice></Show>
        <Show when={p.error}>{(e) => <Notice tone="danger"><span role="alert">{e()}</span></Notice>}</Show>
        <Show when={more.state === "errored"}><Notice tone="danger">{plain(more.error)}</Notice></Show>
        <Show when={part() === "about"}>
          <dl class="ct-facts">
            <dt>{w().reason}</dt><dd>{why()}</dd>
            <Show when={linesOf(proof()).length}><dt>{w().result}</dt><dd><Lines v={proof()} /></dd></Show>
            <Show when={seen()}>{(m) => <LifeFacts d={{ ...m().d, life: m().d.life && { ...m().d.life!, ended: null, proof: null, last_look: m().d.life!.last_look && { ...m().d.life!.last_look!, evidence: { ...m().d.life!.last_look!.evidence, proof: undefined } } } }} skew={p.k.skew} now={p.now} />}</Show>
          </dl>
        </Show>
        <Show when={part() === "ledger"}><Ledger node={{ id: p.k.node, skew: p.k.skew }} bot={p.k.bot.id} stamp={null} /></Show>
        <Show when={part() === "runs" && seen()}>{(m) => <Runs runs={m().runs} skew={p.k.skew} />}</Show>
      </div>
    </Dialog>
  );
}

const CLASS_TONE: Record<string, BadgeTone> = { active: "success", permanent: "success", waiting: "info", finished: "neutral", duplicate: "warning", overlap: "warning", unclear: "warning" };

/** What the one-time rewrite after an update did to each bot (#120), and the way back. */
export function MigrationBox(p: { node: ConstructNode; busy: boolean; error: string | null; onUndo: (bot: { id: string; name: string }) => Promise<unknown>; onClose: () => void }) {
  const w = () => wording.migration;
  const [turn, setTurn] = createSignal(0);
  // Read again as it goes on.
  const [got] = createResource(() => (p.node.error !== null ? null : JSON.stringify([p.node.migration, turn()])), async () => (await constructCall(p.node.id, "migration.get", {})) as Migration);
  const m = () => (got.state === "errored" ? undefined : got.latest);
  const arming = createArmed<string>({ timeoutMs: 3000 });
  const side = (s: MigrationSide | null) => (s ? `${w().side(s.version, periodOf(s.trigger), lifeOf(s.life ?? undefined) ?? wording.constructs.lifeForever)} · ${s.desired}` : w().asBefore);
  const Bot = (q: { b: MigratedBot }) => (
    <li class="mg">
      <div class="ct-task-h"><Badge size="compact" tone={CLASS_TONE[q.b.class] ?? "neutral"}>{w().classes[q.b.class] ?? q.b.class}</Badge><b>{q.b.name}</b>
        <Show when={q.b.undo} fallback={<Show when={q.b.step === "undone"}><Badge size="compact">{w().undone}</Badge></Show>}>
          <Button size="compact" variant="caution" disabled={p.busy || p.node.error !== null} title={w().undoHint} confirm={`${lexicon.verbs.confirm}?`} armed={arming.is(q.b.id)} onBlur={arming.confirm().onBlur}
            onClick={() => arming.press(q.b.id, () => void p.onUndo({ id: q.b.id, name: q.b.name }).then(() => setTurn(turn() + 1)))}>{w().undo}</Button>
        </Show></div>
      <dl class="ct-facts">
        <dt>{w().before}</dt><dd>{side(q.b.before)}</dd>
        <dt>{w().after}</dt><dd>{q.b.after || q.b.step !== "done" ? side(q.b.after) : w().endedOne}</dd>
        <Show when={q.b.reason}><dt>{w().reason}</dt><dd>{q.b.reason}</dd></Show>
        <Show when={linesOf(q.b.evidence).length}><dt>{w().evidence}</dt><dd><Lines v={q.b.evidence} /></dd></Show>
        <Show when={linesOf(q.b.open).length}><dt>{w().stillOpen}</dt><dd><Lines v={q.b.open} /></dd></Show>
      </dl>
    </li>
  );
  return (
    <Dialog size="wide" class="ct-box" icon="nav.constructs" label={w().title} title={`${w().title}`} crumb={p.node.name} hint={w().undoHint} onClose={() => p.onClose()} actions={<Button keyName="Esc" onClick={() => p.onClose()}>{lexicon.verbs.close}</Button>}>
      <div class="ct-body">
        <p class="ct-text">{w().intro}</p>
        <Show when={p.node.error !== null}><Notice tone="warning">{wording.constructs.brokenStale}</Notice></Show>
        <Show when={p.error}>{(e) => <Notice tone="danger"><span role="alert">{e()}</span></Notice>}</Show>
        <Show when={got.state === "errored"}><Notice tone="danger">{plain(got.error)}</Notice></Show>
        <Show when={m()}>{(r) => (
          <>
            <Show when={p.node.migration}>{(s) => <p class="micro">{w().line(p.node.name, s().done, s().total)} · {w().steps[r().state] ?? r().state}</p>}</Show>
            <Show when={r().unreadable.length}>
              <h4>{w().unreadable}</h4><p class="micro">{w().unreadableHint}</p>
              <ul class="ct-lines bad"><For each={r().unreadable}>{(u) => <li><b>{u.what}</b> — {u.why}</li>}</For></ul>
            </Show>
            <Show when={r().bots.length} fallback={<p class="micro">{w().none}</p>}><ul class="ct-tasks"><For each={r().bots}>{(b) => <Bot b={b} />}</For></ul></Show>
            <Show when={r().others.length}>
              <h4>{w().others}</h4><p class="micro">{w().othersHint}</p>
              <ul class="ct-lines"><For each={r().others}>{(o) => <li><b>{o.name}</b> <span class="micro">{o.kind}</span> — {o.advice}</li>}</For></ul>
            </Show>
          </>
        )}</Show>
      </div>
    </Dialog>
  );
}
