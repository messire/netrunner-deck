import DOMPurify from "dompurify";
import { marked } from "marked";
import { For, Show, createEffect, createResource, createSignal, on, onCleanup } from "solid-js";
import { Portal } from "solid-js/web";
import { api } from "../api";
import { unknownMethod } from "../ice";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { LIMIT_MS, SCENES, draftOf, dropGone, setDraft, type Persona, type PreviewResult, type Scene } from "../persona";
import { Button, ChoiceGroup, Dialog, Notice, Switch, focusSoon } from "../ui";
import Reveal from "./Reveal";

const err = (e: unknown) => String(e).replace(/^Error: /, "");
const md = (text: string): string => DOMPurify.sanitize(marked.parse(text, { async: false }) as string, { USE_PROFILES: { html: true } });

/**
 * CYBERWARE › the personas of a node's bots, one for all plugins of a bot:
 * the switch, the text with SAVE, a large editor and PREVIEW. `plugins`
 * changes when the list above does. A node without such a plugin, or too old
 * to know personas, shows nothing.
 */
export default function Personas(p: { server: string; plugins: string }) {
  const [list, { refetch }] = createResource(() => [p.server, p.plugins] as const, ([id]) =>
    api.machine<{ personas: Persona[] }>(id, "deck.persona.list")
      .then((v) => { const personas = v.personas ?? []; dropGone(id, personas.map((x) => x.group)); return { personas, error: null as string | null }; })
      .catch((e) => ({ personas: [] as Persona[], error: unknownMethod(err(e)) ? null : err(e) })));
  // A message can fail to get its style while the page is open.
  const timer = setInterval(() => { if (!list.loading) refetch(); }, 5000);
  onCleanup(() => clearInterval(timer));
  const groups = () => (list.latest?.personas ?? []).map((x) => x.group);
  return (
    <>
      <Show when={list.latest?.error}>{(e) => <div class="err" role="alert">{e()}</div>}</Show>
      {/* By name, not by object: a fresh list must not remount an editor in use. */}
      <For each={groups()}>{(group) => {
        const persona = () => list.latest?.personas.find((x) => x.group === group);
        return <Show when={persona()}>{(x) => <Block server={p.server} persona={x()} onChanged={() => refetch()} />}</Show>;
      }}</For>
    </>
  );
}

function Block(p: { server: string; persona: Persona; onChanged: () => Promise<unknown> | unknown }) {
  const w = () => wording.persona;
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  const [expanded, setExpanded] = createSignal(false);
  let opener!: HTMLButtonElement;
  let refocus = () => {};
  onCleanup(() => refocus());
  const collapse = () => { setExpanded(false); refocus(); refocus = focusSoon(() => opener); };
  const text = () => draftOf(p.server, p.persona.group) ?? p.persona.text;
  const changed = () => text() !== p.persona.text;
  const edit = (next: string) => setDraft(p.server, p.persona.group, next, p.persona.text);
  const set = async (params: { enabled?: boolean; text?: string }) => {
    setBusy(true); setError(null);
    try {
      await api.machine(p.server, "deck.persona.set", { group: p.persona.group, ...params });
      await p.onChanged();
      // What was typed while it was being saved stays a draft.
      if (params.text !== undefined) edit(text());
    } catch (e) { setError(err(e)); } finally { setBusy(false); }
  };
  const save = () => set({ text: text() });

  // One preview for the block and the large editor.
  const [message, setMessage] = createSignal<string>(w().sample);
  const [scene, setScene] = createSignal<Scene>("owner");
  const [trying, setTrying] = createSignal(false);
  const [shown, setShown] = createSignal<{ message: string; result: PreviewResult } | null>(null);
  const [failed, setFailed] = createSignal<string | null>(null);
  const preview = async () => {
    const q = { group: p.persona.group, text: text(), message: message(), scene: scene() };
    setTrying(true); setFailed(null); setShown(null);
    try { setShown({ message: q.message, result: await api.machine<PreviewResult>(p.server, "deck.persona.preview", q) }); }
    catch (e) { setFailed(err(e)); } finally { setTrying(false); }
  };

  const Editor = (q: { rows: number }) => {
    let box!: HTMLTextAreaElement;
    // The element keeps its own text while typing: only another text from outside is put in.
    createEffect(on(text, (t) => { if (box.value !== t) box.value = t; }));
    return <textarea ref={box} class="arc-q wide ps-text" rows={q.rows} spellcheck={false} aria-label={w().text} placeholder={w().placeholder} onInput={(e) => edit(e.currentTarget.value)} />;
  };
  const Buttons = () => (
    <>
      <Show when={changed()}><span class="micro sec-unsaved">{w().unsavedHint}</span></Show>
      <span class="sp" />
      <Button size="compact" disabled={!changed() || busy()} onClick={() => edit(p.persona.text)}>{w().revert}</Button>
      <Button size="compact" variant="primary" disabled={!changed() || busy()} onClick={save}>{w().save}</Button>
    </>
  );
  const Preview = () => (
    <div class="ps-preview">
      <div class="ps-row">
        <span class="lbl">{w().preview}</span>
        <span class="micro">{w().previewAbout}</span>
        <span class="sp" />
        <Button size="compact" disabled={trying() || !message().trim() || !text().trim()} onClick={preview}>{trying() ? w().previewing : w().preview}</Button>
      </div>
      <textarea class="arc-q wide ps-text" rows={3} aria-label={w().message} placeholder={w().message} value={message()} onInput={(e) => setMessage(e.currentTarget.value)} />
      <ChoiceGroup size="compact" label={w().scene} value={scene()} onChange={setScene} items={SCENES.map((id) => ({ id, label: w().scenes[id] }))} />
      <Show when={failed()}>{(e) => <Notice tone="danger">{e()}</Notice>}</Show>
      <Show when={shown()}>{(s) => (
        <>
          <div class="ps-sides" aria-live="polite">
            <div><span class="micro">{w().original}</span><div class="mdtext" innerHTML={md(s().message)} /></div>
            <div><span class="micro">{w().styled} · {`${(s().result.ms / 1000).toFixed(1)} s`}</span><div class="mdtext" innerHTML={md(s().result.text)} /></div>
          </div>
          <Show when={s().result.context}>{(c) => <p class="micro ps-facts">{w().facts} {Object.entries(c()).map(([k, v]) => `${k}: ${v}`).join(" · ")}</p>}</Show>
          <Show when={s().result.why}>{(why) => <Notice tone="warning">{w().allPlain(why())}</Notice>}</Show>
          <Show when={!s().result.why && s().result.ms > LIMIT_MS}><Notice tone="warning">{w().tooSlow}</Notice></Show>
          <For each={s().result.left}>{(l) => <Notice tone="warning">{w().partPlain(l.text.length > 80 ? `${l.text.slice(0, 80)}…` : l.text, l.why)}</Notice>}</For>
        </>
      )}</Show>
    </div>
  );

  return (
    <div class="persona" role="group" aria-label={`${lexicon.sections.persona} · ${p.persona.title}`}>
      <div class="ps-row">
        <span class="nm">{lexicon.sections.persona}</span>
        <span class="micro">{p.persona.title} · {w().about}</span>
        <span class="sp" />
        <Switch checked={p.persona.enabled} label={w().toggle(p.persona.title)} disabled={busy()} onChange={(enabled) => void set({ enabled })} />
      </div>
      <Show when={error()}>{(e) => <div class="err" role="alert">{e()}</div>}</Show>
      <Show when={!p.persona.enabled && p.persona.text.trim()}><Notice tone="warning">{w().off}</Notice></Show>
      <Show when={p.persona.enabled && !p.persona.text.trim()}><p class="micro">{w().empty}</p></Show>
      <Show when={p.persona.enabled && p.persona.failure}>{(f) => <Notice tone="warning">{w().failure(new Date(f().at_ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }), f().why)}</Notice>}</Show>
      <Editor rows={5} />
      <div class="ps-row">
        <Button ref={opener} size="compact" onClick={() => setExpanded(true)}>{w().expand}</Button>
        <Buttons />
      </div>
      <Show when={p.persona.preview}><Preview /></Show>
      <p class="micro">{w().explain}</p>
      {/* Outside the panel, whose cut corners would cut it too. */}
      <Portal><Reveal as="window" when={expanded()}>
        <Dialog size="wide" layer="over-panel" class="ps-box" label={lexicon.sections.persona} title={`▞ ${lexicon.sections.persona}`} crumb={p.persona.title}
          dismiss="press" keys="box" footer="split" onClose={collapse} initialFocus={() => document.querySelector<HTMLElement>(".ps-box .ps-text") ?? undefined}
          actions={<Button onClick={collapse}>{w().close}</Button>}>
          <div class="ps-body">
            <div class="ps-sides">
              <Editor rows={16} />
              <div class="mdtext ps-view" innerHTML={md(text() || w().placeholder)} />
            </div>
            <div class="ps-row"><Buttons /></div>
            <Show when={p.persona.preview}><Preview /></Show>
          </div>
        </Dialog>
      </Reveal></Portal>
    </div>
  );
}
