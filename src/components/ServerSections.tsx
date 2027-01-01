import { For, Show, createEffect, createSignal, type JSX } from "solid-js";
import { kindLabel, type Source } from "../sources";
import { lexicon } from "../lexicon";
import { Badge, Button, Notice, ServerSection, Icon, LINK_STATE, StateIcon } from "../ui";

/**
 * HARNESS, UPLINK, ARCHIVE and QUICKHACKS show the server picked on the
 * deck tab. With ALL and more than one server, each server is a section
 * that folds like the server sections of SESSIONS (remembered per view).
 */
const foldKey = (view: string) => `deck.${view}.folded`;
function loadFolded(view: string): Record<string, boolean> {
  try { return JSON.parse(localStorage.getItem(foldKey(view)) ?? "{}"); } catch { return {}; }
}

export default function ServerSections<T>(p: {
  view: string;
  sources: Source<T>[];
  /** The number on a section's header (files, sessions, pulls, hacks). */
  count: (s: Source<T>) => number | string;
  children: (s: Source<T>) => JSX.Element;
  /** In a narrow column: what a server runs is said by the tooltip, its name has the room. */
  narrow?: boolean;
  /** Asks the servers again: a button beside the reason of a failure. */
  onRetry?: () => void;
  /** Which sections are folded, now and at every change. */
  onFolds?: (folded: Record<string, boolean>) => void;
}) {
  /** Why a server shows nothing, and what can be done about it, side by side. */
  const Failed = (q: { why: string }) => (
    <div class="src-fail" role="alert"><Notice tone="danger">{q.why}</Notice><Show when={p.onRetry}>{(again) => <Button icon={<Icon name="action.refresh" />} onClick={() => again()()}>{lexicon.verbs.refresh}</Button>}</Show></div>
  );
  const [folded, setFolded] = createSignal<Record<string, boolean>>(loadFolded(p.view));
  createEffect(() => p.onFolds?.(p.sources.length > 1 ? folded() : {}));
  const fold = (id: string) => {
    const next = { ...folded(), [id]: !folded()[id] };
    setFolded(next);
    try { localStorage.setItem(foldKey(p.view), JSON.stringify(next)); } catch { /* per-viewer convenience only */ }
  };
  return (
    <Show when={p.sources.length > 1} fallback={<Show when={p.sources[0]}>{(s) => (
      // One server: its failure stands in for its data (never an endless SCANNING…).
      <Show when={!(s().error && s().data === undefined)} fallback={<Failed why={s().error ?? ""} />}><Show when={s().down}>{(m) => <Failed why={m()} />}</Show>{p.children(s())}</Show>
    )}</Show>}>
      <For each={p.sources}>{(s) => (
        <ServerSection variant="view" name={s.name} link={s.error || s.down ? "bad" : s.data === undefined ? "wait" : "ok"} down={!!(s.error || s.down)}
          folded={!!folded()[s.id]} onFold={() => fold(s.id)} title={`${s.error ?? s.down ?? `${s.name} · ${kindLabel(s.kind)}`} · click to ${folded()[s.id] ? "unfold" : "fold"}`}
          marks={<>
            <Show when={!p.narrow}><Badge>{kindLabel(s.kind)}</Badge></Show>
            <Show when={s.error ?? s.down}><Badge tone="warning" title={s.error ?? s.down ?? ""}>UNAVAILABLE</Badge></Show>
          </>} count={p.count(s)}>
          <Show when={s.error} fallback={<><Show when={s.down}>{(m) => <Failed why={m()} />}</Show>{p.children(s)}</>}>{(m) => <Failed why={m()} />}</Show>
        </ServerSection>
      )}</For>
    </Show>
  );
}

/** Which server a single-server view shows: `ON NAME · DECK`. */
export function SourceTag(p: { sources: Source<unknown>[] }) {
  return (
    <Show when={p.sources.length === 1 && p.sources[0]}>{(s) => (
      <span class="src-on micro" title={s().error ?? s().down ?? s().id}><StateIcon state={LINK_STATE[s().error || s().down ? "bad" : s().data === undefined ? "wait" : "ok"]} /> ON <b>{s().name.toUpperCase()}</b> · {kindLabel(s().kind)}</span>
    )}</Show>
  );
}
