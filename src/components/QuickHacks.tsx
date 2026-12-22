import { For, Show, createEffect, createMemo, createResource, createSignal, on, onCleanup, onMount } from "solid-js";
import Reveal from "./Reveal";
import { api, type Hack, type HarnessRepo, type WorktreeInfo } from "../api";
import { HACKS_VIEWS, filterItems, hackFacts, hackFrom, hackPrompt, hackable, launchLabel, moveHack, sharesName, slashName, worktreeChoices, type HackFacts, type HacksView } from "../quickhacks";
import { HackIcon } from "./HackIcon";
import Think from "./Think";
import type { Source } from "../sources";
import ServerSections from "./ServerSections";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { Badge, Button, ChoiceGroup, Dialog, IconButton, Option, createTip, cursorAfter, digitPick } from "../ui";

/**
 * QUICKHACKS — harness entries (skills, commands) pinned as buttons on the
 * right. ADD walks source › repository › entry; a button walks repository ›
 * worktree › agent › arguments and launches a fresh session that starts with
 * `/name args` (the Rust side drives Herdr and the agent's prompt).
 * A hack belongs to the server whose harness it was pinned from and runs
 * there; the panel shows the picked server's (one section each under ALL).
 */
/** One server's part of the panel: its hacks and its harness (for ADD and RUN). */
export type HackSource = Source<{ hacks: Hack[]; harness: HarnessRepo[] | undefined }>;
interface Props {
  /** Every pinned hack (saved as one list). */
  hacks: Hack[];
  sources: HackSource[];
  collapsed: boolean;
  onSave: (hacks: Hack[]) => void;
  onCollapse: (collapsed: boolean) => void;
  onOpenPane: (paneId: string) => void;
  /** How the slots are shown (#61). */
  view: HacksView;
  onView: (view: HacksView) => void;
  /** Right-click on a hack (or the menu key): what can be done with it; `shown`: the slots it stands among. */
  onHackMenu?: (e: MouseEvent, hack: Hack, shown: Hack[]) => void;
  onError: (message: string) => void;
}

/** `title` and `crumb` are getters where they hold words, so an open step follows a lexicon switch. */
type Step<T> = { title: string; crumb: string[]; items: T[]; render: (t: T) => { label: string; hint?: string; tag?: string }; pick: (t: T) => void; search?: boolean };

export default function QuickHacks(p: Props) {
  // ---- wizards: one generic step dialog, driven by small state machines ----
  const [step, setStep] = createSignal<Step<unknown> | null>(null);
  const [args, setArgs] = createSignal<{ hack: Hack; wt: WorktreeInfo; repoRoot: string; server: string; agent: string } | null>(null);
  // run id → its name and stage; the stage is put in words where it is shown (a lexicon switch reaches it).
  const [running, setRunning] = createSignal<Map<string, { name: string; text: () => string }>>(new Map());
  const close = () => { setStep(null); setArgs(null); };

  const repos = (src: HackSource) => (src.data?.harness ?? []).filter((r) => !r.personal && r.exists);
  const personal = (src: HackSource) => src.data?.harness?.find((r) => r.personal);
  const total = () => p.sources.reduce((n, s) => n + (s.data?.hacks.length ?? 0), 0);

  // ADD: (server ›) source › repo › entry
  const addStart = () => {
    if (p.sources.length === 1) { addSource(p.sources[0]); return; }
    setStep({
      get title() { return wording.quickhacks.add; }, get crumb() { return [wording.quickhacks.stepNode]; }, search: false,
      items: p.sources, render: (x) => { const s = x as HackSource; return { label: s.name.toUpperCase(), hint: s.error ?? (s.data?.harness ? wording.quickhacks.loadoutReady : wording.quickhacks.loadoutUnread), tag: s.kind === "deck-server" ? "deck" : "herdr" }; },
      pick: (x) => addSource(x as HackSource),
    } as Step<unknown>);
  };
  const addSource = (src: HackSource) => setStep({
    get title() { return wording.quickhacks.add; }, crumb: [src.name, "source"], search: false,
    items: [{ id: "personal", label: "PERSONAL", hint: "~/.claude — skills and commands that apply everywhere" }, { id: "project", label: "PROJECT", hint: "a repository's own .claude" }],
    render: (x) => { const s = x as { label: string; hint: string }; return { label: s.label, hint: s.hint }; },
    pick: (x) => { const s = x as { id: string }; if (s.id === "personal") { const r = personal(src); if (r) addEntry(src, r); else p.onError(`no ~/.claude found on ${src.name}`); } else addRepo(src); },
  } as Step<unknown>);
  const addRepo = (src: HackSource) => setStep({
    get title() { return wording.quickhacks.add; }, crumb: ["project", "repository"], search: true,
    items: repos(src), render: (x) => { const r = x as HarnessRepo; return { label: r.name, hint: r.root, tag: `${hackable(r.items).length}` }; },
    pick: (x) => addEntry(src, x as HarnessRepo),
  } as Step<unknown>);
  const addEntry = (src: HackSource, repo: HarnessRepo) => setStep({
    get title() { return wording.quickhacks.add; }, crumb: [repo.personal ? "personal" : repo.name, "entry"], search: true,
    items: hackable(repo.items), render: (x) => { const i = x as HarnessRepo["items"][number]; return { label: `/${slashName(i)}`, hint: i.description ?? i.path, tag: i.kind }; },
    pick: (x) => {
      const h = { ...hackFrom(repo, x as HarnessRepo["items"][number]), server: src.id };
      if (!p.hacks.some((o) => o.path === h.path && (o.server ?? null) === h.server)) p.onSave([...p.hacks, h]);
      close();
    },
  } as Step<unknown>);

  // RUN (on the hack's server): repo › worktree › agent › args
  const runStart = (hack: Hack, src: HackSource) => {
    const list = repos(src);
    const own = hack.repo_key ? list.find((r) => r.key === hack.repo_key) : undefined;
    const ordered = own ? [own, ...list.filter((r) => r !== own)] : list;
    setStep({
      get title() { return wording.quickhacks.execute(hack.name); }, crumb: ["repository"], search: true,
      items: ordered, render: (x) => { const r = x as HarnessRepo; return { label: r.name, hint: r.root, tag: r === own ? "home" : undefined }; },
      pick: (x) => runWorktree(hack, x as HarnessRepo, src.id),
    } as Step<unknown>);
  };
  const runWorktree = async (hack: Hack, repo: HarnessRepo, server: string) => {
    setStep({ get title() { return wording.quickhacks.execute(hack.name); }, crumb: [repo.name, "worktree"], items: [], render: () => ({ label: "…" }), pick: () => {}, search: false } as Step<unknown>);
    try {
      const r = await api.quickhackWorktrees(repo.root, server);
      const wts = worktreeChoices(r.worktrees ?? []);
      const root = r.source?.repo_root ?? repo.root;
      setStep({
        get title() { return wording.quickhacks.execute(hack.name); }, crumb: [repo.name, "worktree"], search: true,
        items: wts, render: (x) => { const w = x as WorktreeInfo; return { label: w.branch ?? w.label, hint: w.path, tag: w.is_linked_worktree ? (w.open_workspace_id ? "open" : "worktree") : "main" }; },
        pick: (x) => runAgent(hack, x as WorktreeInfo, root, server),
      } as Step<unknown>);
    } catch (e) { close(); p.onError(String(e)); }
  };
  const runAgent = (hack: Hack, wt: WorktreeInfo, repoRoot: string, server: string) => setStep({
    get title() { return wording.quickhacks.execute(hack.name); }, get crumb() { return [wt.branch ?? wt.label, wording.quickhacks.stepDaemon]; }, search: false,
    items: [{ id: "claude", label: "CLAUDE", hint: "claude — Claude Code" }],
    render: (x) => { const a = x as { label: string; hint: string }; return { label: a.label, hint: a.hint }; },
    pick: (x) => { setStep(null); setArgs({ hack, wt, repoRoot, server, agent: (x as { id: string }).id }); },
  } as Step<unknown>);
  const launch = async (text: string) => {
    const a = args();
    if (!a) return;
    setArgs(null);
    const run = `r${Date.now().toString(36)}`;
    setRunning((m) => new Map(m).set(run, { name: `/${a.hack.name}`, text: () => `/${a.hack.name} · opening ${a.wt.branch ?? a.wt.label}` }));
    try {
      const res = await api.quickhackLaunch(run, { cwd: a.wt.path, repo_root: a.repoRoot, label: launchLabel(a.hack, a.wt), agent: a.agent, prompt: hackPrompt(a.hack, text) }, a.server);
      p.onOpenPane(res.pane_id);
    } catch (e) {
      setRunning((m) => { const n = new Map(m); n.delete(run); return n; });
      p.onError(String(e));
    }
  };
  onMount(() => {
    let un: (() => void) | undefined;
    api.onQuickhack((e) => {
      setRunning((m) => {
        const n = new Map(m);
        const name = n.get(e.run)?.name ?? "";
        if (e.stage === "done") { n.delete(e.run); return n; }
        if (e.stage === "error") { p.onError(wording.quickhacks.failed(name, e.detail)); n.delete(e.run); return n; }
        const stage = e.stage;
        n.set(e.run, { name, text: () => `${name} · ${wording.quickhacks.stages[stage]}` });
        return n;
      });
    }).then((u) => (un = u));
    onCleanup(() => un?.());
  });

  const remove = (h: Hack) => p.onSave(p.hacks.filter((x) => x.id !== h.id));
  const move = (h: Hack, d: -1 | 1, shown: Hack[]) => { const next = moveHack(p.hacks, h.id, d, shown); if (next !== p.hacks) p.onSave(next); };
  const tip = createTip<{ hack: Hack; facts: () => HackFacts }>();
  // A slot in the shape of the picked view. The button launches; what else can be done is beside it (never over it) and in its menu.
  const Slot = (q: { hack: Hack; src: HackSource; shown: () => Hack[] }) => {
    const h = q.hack;
    const facts = () => hackFacts(h, q.src.data?.harness);
    const about = { hack: h, facts };
    return (
      <div class={`hk ${h.source}`} classList={{ missing: facts().missing }} onContextMenu={(e) => { if (p.onHackMenu) { e.preventDefault(); tip.hide(); p.onHackMenu(e, h, q.shown()); } }}>
        <button class="hk-btn" data-hack={h.id} aria-label={wording.quickhacks.slotName(h.name, sharesName(h, q.shown()) ? facts().source : null, facts().missing)} aria-describedby={tip.describes(about)}
          {...tip.handlers(about)} onClick={() => { tip.hide(); runStart(h, q.src); }}>
          <Show when={p.view !== "text"}><HackIcon icon={h.icon} size={p.view === "icons" ? "tile" : "line"} /></Show>
          <Show when={p.view !== "icons"}><span class="hk-n">/{h.name}</span></Show>
          <Show when={facts().missing}><b class="hk-miss" aria-hidden="true">!</b></Show>
        </button>
        <Show when={p.view !== "icons"}>
          <div class="hk-ops"><IconButton size="compact" label="up" title="up" onClick={() => move(h, -1, q.shown())}>▴</IconButton><IconButton size="compact" label="down" title="down" onClick={() => move(h, 1, q.shown())}>▾</IconButton><IconButton variant="danger" size="compact" label={wording.quickhacks.unslotHint} title={wording.quickhacks.unslotHint} onClick={() => remove(h)}>✕</IconButton></div>
        </Show>
      </div>
    );
  };

  return (
    <aside class={`hacks ${p.collapsed ? "closed" : ""}`}>
      <div class="hk-head" onDblClick={() => p.onCollapse(!p.collapsed)}>
        <IconButton size="compact" label={p.collapsed ? wording.quickhacks.show : "collapse"} title={p.collapsed ? wording.quickhacks.show : "collapse"} onClick={() => p.onCollapse(!p.collapsed)}>{p.collapsed ? "◀" : "▶"}</IconButton>
        <Reveal as="side" when={!p.collapsed}><span class="plate">{lexicon.sections.quickhacks}</span>
          <ChoiceGroup size="compact" label={wording.quickhacks.view} value={p.view} onChange={(v) => p.onView(v)}
            items={HACKS_VIEWS.map((id) => ({ id, get label() { return wording.quickhacks.views[id]; }, glyph: () => <ViewGlyph view={id} /> }))} />
          <Button size="compact" onClick={addStart} title={wording.quickhacks.addHint} icon="+">{wording.quickhacks.addButton}</Button></Reveal>
      </div>
      <Show when={p.collapsed}><div class="hk-rail" onClick={() => p.onCollapse(false)}><span>{wording.quickhacks.rail}</span><b>{total()}</b></div></Show>
      <Reveal when={!p.collapsed} as="side">
        <div class="hk-list">
          <ServerSections view="quickhacks" sources={p.sources} count={(s) => s.data?.hacks.length ?? 0}>{(src) => (
          <Show when={src.data?.hacks.length} fallback={<div class="hk-empty">{wording.quickhacks.none}<br />{wording.quickhacks.noneHint}</div>}>
            <div class={`hk-set as-${p.view}`}><For each={src.data?.hacks ?? []}>{(h) => <Slot hack={h} src={src} shown={() => src.data?.hacks ?? []} />}</For></div>
          </Show>
          )}</ServerSections>
        </div>
        <Reveal when={running().size}>
          <div class="hk-runs"><For each={[...running().values()]}>{(t) => <div class="hk-run"><Think size={18} /> {t.text()}</div>}</For></div>
        </Reveal>
      </Reveal>

      {tip.view("left", ({ hack, facts }) => <HackTip hack={hack} facts={facts()} />, ".hk-set")}
      <Reveal as="window" when={step()}>{(s) => <StepBox step={s()} onClose={close} />}</Reveal>
      <Reveal as="window" when={args()}>{(a) => <ArgsBox hack={a().hack} where={`${a().wt.branch ?? a().wt.label} · ${a().agent.toUpperCase()}`} onRun={launch} onClose={close} />}</Reveal>
    </aside>
  );
}

/** The three views as small drawings: tiles, icon and line, lines. */
function ViewGlyph(p: { view: HacksView }) {
  return (
    <svg class="hk-vg" viewBox="0 0 12 12" width="12" height="12" fill="currentColor" aria-hidden="true">
      <path d={{ icons: "M1 1h4v4H1zM7 1h4v4H7zM1 7h4v4H1zM7 7h4v4H7z", compact: "M1 1h4v4H1zM7 2h4v2H7zM1 7h4v4H1zM7 8h4v2H7z", text: "M1 1h10v2H1zM1 5h10v2H1zM1 9h7v2H1z" }[p.view]} />
    </svg>
  );
}

/** What a slot is (#62): name and source, a warning when this node does not have it, its description, its arguments as their author wrote them. Only what is known. */
function HackTip(p: { hack: Hack; facts: HackFacts }) {
  return (
    <div class="hk-tip">
      <div class="ht-head"><HackIcon icon={p.hack.icon} size="line" /><b>{p.facts.name}</b><Show when={p.facts.source}><span>{p.facts.source}</span></Show></div>
      <Show when={p.facts.missing}><p class="ht-miss">! {wording.quickhacks.missing}</p></Show>
      <Show when={p.facts.description}><p>{p.facts.description}</p></Show>
      <Show when={p.facts.params}><div class="ht-params"><span>{wording.quickhacks.params}</span><code>{p.facts.params}</code></div></Show>
    </div>
  );
}

/** One wizard step: a (searchable) list; digits/↑↓/Enter pick, Esc closes. */
function StepBox(p: { step: Step<unknown>; onClose: () => void }) {
  const [q, setQ] = createSignal("");
  const [at, setAt] = createSignal(0);
  let input!: HTMLInputElement;
  const rows = createMemo(() => {
    const items = p.step.items.map((it) => ({ it, r: p.step.render(it) }));
    return filterItems(items.map((x) => ({ ...x, name: x.r.label, description: x.r.hint ?? "" })), q());
  });
  createEffect(on(() => [q(), p.step], () => setAt(0)));
  const onKey = (e: { key: string }) => {
    const to = cursorAfter(e.key, at(), rows().length, "clamp");
    if (to !== null) { setAt(to); return true; }
    const n = q() ? null : digitPick(e.key, rows().length);
    if (n === null) return false;
    p.step.pick(rows()[n].it);
    return true;
  };
  return (
    <Dialog onClose={() => p.onClose()} size="wide" keyStop="all" onKey={onKey} initialFocus={() => input}
      onEnter={() => { const r = rows()[at()]; if (r) p.step.pick(r.it); }}
      title={<>▞ {p.step.title}</>} crumb={<For each={p.step.crumb}>{(c) => <span>› {c}</span>}</For>}
      footer="split" actions={<Button onClick={() => p.onClose()}>CANCEL</Button>}>
      <input ref={input} class="arc-q wide" placeholder={p.step.search ? "search…" : "digits · ↑↓ · Enter"} value={q()} onInput={(e) => setQ(e.currentTarget.value)} readOnly={!p.step.search} />
      <div class="wiz-list">
        <Show when={rows().length} fallback={<div class="hk-empty">{p.step.items.length ? "▞ NOTHING MATCHES" : "▞ …"}</div>}>
          <For each={rows()}>{(r, i) => (
            <Option mark={i() < 9 ? i() + 1 : ""} label={<>{r.r.label}<Show when={r.r.tag}>{(t) => <Badge size="compact">{t()}</Badge>}</Show></>} hint={r.r.hint}
              state={i() === at() ? "cursor" : undefined} onPoint={() => setAt(i())} onPick={() => p.step.pick(r.it)} />
          )}</For>
        </Show>
      </div>
    </Dialog>
  );
}

/** Last step: the arguments, with the harness's hint and description. */
function ArgsBox(p: { hack: Hack; where: string; onRun: (args: string) => void; onClose: () => void }) {
  let input!: HTMLTextAreaElement;
  return (
    <Dialog onClose={() => p.onClose()} size="wide" keyStop="all" initialFocus={() => input}
      onEnter={(e) => { if (e.shiftKey) return false; p.onRun(input.value); }}
      title={<>▞ {wording.quickhacks.execute(p.hack.name)}</>} crumb={<><span>› {p.where}</span><span>› arguments</span></>} hint={wording.quickhacks.argsNote(p.where)}
      actions={<><Button onClick={() => p.onClose()}>CANCEL</Button><Button variant="primary" onClick={() => p.onRun(input.value)} icon="▶">{wording.quickhacks.executeButton}</Button></>}>
      <Show when={p.hack.description}>{(d) => <div class="wiz-desc">{d()}</div>}</Show>
      <div class="wiz-cmd"><span class="sn">/{p.hack.name}</span><Show when={p.hack.argument_hint}>{(a) => <span class="sa">{a()}</span>}</Show></div>
      <textarea ref={input} class="arc-q wide" rows={3} placeholder={p.hack.argument_hint ?? wording.quickhacks.argsHint} />
    </Dialog>
  );
}
