import { For, Show, createContext, createSignal, onCleanup, onMount, useContext, type JSX } from "solid-js";
import { sizeLabel } from "../attach";
import { isAnswer } from "../transcript";
import { hasMarks, pictureType, piecesOf, type Elided } from "../elided";
import { wording } from "../lexicon/copy";
import { Button, FoldIcon } from "../ui";

/**
 * What a page of the transcript left out (src/elided.ts), as the chat draws
 * it: a picture is loaded when it comes into view, a long text or a whole
 * long line when it is asked for.
 */
export interface Parts {
  /** What was loaded before: it stays open when its message is drawn anew. */
  known: (e: Elided) => string | undefined;
  text: (e: Elided) => Promise<string>;
  /** An URL for the picture whose base64 stands there. */
  picture: (e: Elided, type?: string) => Promise<string>;
  /** Draws `change`, which nobody asked for, without moving what is read; `at`: where it stands. */
  grow: (at: Element | undefined, change: () => void) => void;
  /** Puts the line itself in place of its stub. */
  line: (e: Elided) => Promise<void>;
}
const Ctx = createContext<Parts>();
export const PartsProvider = Ctx.Provider;

/** So much of a loaded text is drawn; the whole of a huge one would stop the window. */
export const MOST = 200_000;

/** One text left out. `draw`: how the text around it is drawn. */
function LongText(p: { e: Elided; draw?: (text: string) => JSX.Element }) {
  const parts = useContext(Ctx);
  const [text, setText] = createSignal(parts?.known(p.e));
  const [state, setState] = createSignal<"" | "loading" | "failed">("");
  const [why, setWhy] = createSignal("");
  // The user's words stand behind the quote: they are not left behind a button.
  const auto = p.e.kind === "text" && !p.e.skip && isAnswer(p.e.head ?? "");
  let stub: HTMLSpanElement | undefined;
  onMount(() => { if (auto && text() === undefined) void load(true); });
  const load = async (unasked = false) => {
    if (!parts || state() === "loading") return;
    setState("loading");
    try {
      if (p.e.kind === "line") await parts.line(p.e); else { const t = await parts.text(p.e); if (unasked) parts.grow(stub, () => setText(t)); else setText(t); }
      setState("");
    } catch (e) { setWhy(String(e)); setState("failed"); }
  };
  /** (What was read off its beginning already stands elsewhere.) */
  const shown = () => { const all = text()!.slice(p.e.skip ?? 0); return !auto && all.length > MOST ? `${all.slice(0, MOST)}…` : all; };
  const label = () => (p.e.kind === "line" ? wording.comms.leftOut.line : wording.comms.leftOut.text)(sizeLabel(p.e.bytes));
  return (
    <Show when={text() === undefined} fallback={(p.draw ?? ((t) => t))(shown())}>
      <Show when={p.e.head}>{(head) => (p.draw ?? ((t) => t))(`${head()}…`)}</Show>
      <span ref={stub} class={`left-out${state() === "failed" ? " bad" : ""}`}>
        <Button size="compact" variant="quiet" icon={<FoldIcon open={false} />} disabled={state() === "loading"} title={wording.comms.leftOut.hint} onClick={() => void load()}>{label()}</Button>
        <Show when={state()}><span class="why" title={why()}>{state() === "loading" ? wording.comms.leftOut.loading : wording.comms.leftOut.failed(why())}</span></Show>
      </span>
    </Show>
  );
}

/** One picture left out. */
export function LatePicture(p: { e: Elided; type?: string; onZoom: (src: string) => void }) {
  const parts = useContext(Ctx);
  const [src, setSrc] = createSignal<string>();
  const [why, setWhy] = createSignal("");
  const label = () => wording.comms.leftOut.picture(sizeLabel(Math.round(p.e.bytes * 0.75)));
  let box: HTMLSpanElement | undefined;
  let gone = false;
  const load = () => { setWhy(""); parts?.picture(p.e, p.type).then((u) => { if (!gone) setSrc(u); }, (e) => { if (!gone) setWhy(String(e)); }); };
  onMount(() => {
    const seen = new IntersectionObserver((all) => { if (all.some((x) => x.isIntersecting)) { seen.disconnect(); load(); } });
    if (box) seen.observe(box);
    onCleanup(() => { gone = true; seen.disconnect(); });
  });
  return (
    <Show when={src()} fallback={
      <span class="thumb none late" ref={box}>
        <Show when={why()} fallback={label()}>
          <Button size="compact" variant="quiet" title={wording.comms.leftOut.failed(why())} onClick={load}>{label()}</Button>
        </Show>
      </span>
    }>{(u) => <img class="thumb" src={u()} onClick={() => p.onZoom(u())} title="click to view" />}</Show>
  );
}

/** A text with what was left out of it: the words as `draw` has them, a stub for each part. */
export function Pieces(p: { text: string; draw?: (text: string) => JSX.Element; onZoom?: (src: string) => void }) {
  return (
    <Show when={hasMarks(p.text)} fallback={(p.draw ?? ((t) => t))(p.text)}>
      <For each={piecesOf(p.text)}>{(x) => (typeof x === "string" ? (p.draw ?? ((t) => t))(x)
        : x.kind === "image" && p.onZoom ? <LatePicture e={x} onZoom={p.onZoom} /> : <LongText e={x} draw={p.draw} />)}</For>
    </Show>
  );
}

/** Markdown with what was left out of it. */
export function MdText(p: { text: string; md: (text: string) => string }) {
  return <Pieces text={p.text} draw={(t) => <div class="mdtext" innerHTML={p.md(t)} />} />;
}

/** An `<img>` source made of base64: a blob URL; null when it is none. */
export function blobUrl(data: string, type?: string): string | null {
  try {
    const bin = atob(data);
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    return URL.createObjectURL(new Blob([bytes], { type: type ?? pictureType(data) ?? "image/png" }));
  } catch { return null; }
}
