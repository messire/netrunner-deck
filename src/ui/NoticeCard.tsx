import { Show } from "solid-js";
import type { StateName } from "../theme/icons";
import { Button, IconButton } from "./Button";
import { FoldIcon, Icon, StateIcon } from "./Icon";

interface NoticeCardProps {
  tone: "danger" | "warning" | "success" | "info";
  /** Its sign, where the tone's own says less. */
  sign?: StateName;
  /** Who it is about, cut with an ellipsis. */
  source: string;
  /** How often the same came. */
  count: number;
  text: string;
  /** All of it: shown in the text's place while `open`. */
  detail?: string;
  open: boolean;
  onFold: (open: boolean) => void;
  action?: { label: string; run: () => void };
  /** The names of the two buttons that have only a sign, or a word of the lexicon. */
  words: { details: string; close: string };
  onClose: (e: MouseEvent) => void;
}

const SIGN = { danger: "failed", warning: "warning", success: "done", info: "running" } as const;

/** A notice that stands over the page for a while (src/notices.ts): its sign, who it is about, the cause, what can be done. In a dialog or a card it is `Notice`. */
export function NoticeCard(p: NoticeCardProps) {
  return (
    <article class={`ui-note t-${p.tone}`}>
      <StateIcon state={p.sign ?? SIGN[p.tone]} />
      <div class="ui-note-h">
        <b class="ui-note-s" title={p.source}>{p.source}</b>
        <Show when={p.count > 1}><span class="ui-note-n">×{p.count}</span></Show>
      </div>
      <IconButton variant="quiet" size="compact" class="ui-note-x" label={p.words.close} title={p.words.close} onClick={(e) => p.onClose(e)}><Icon name="action.close" /></IconButton>
      {/* The buttons stand in the text's line while there is room. */}
      <div class="ui-note-b">
        <Show when={p.open && p.detail} fallback={<p class="ui-note-t">{p.text}</p>}><pre class="ui-note-d" tabindex="0">{p.detail}</pre></Show>
        <Show when={p.detail || p.action}><div class="ui-note-a">
          <Show when={p.detail}><Button variant="quiet" size="compact" aria-expanded={p.open} icon={<FoldIcon open={p.open} />} onClick={() => p.onFold(!p.open)}>{p.words.details}</Button></Show>
          <Show when={p.action}>{(a) => <Button size="compact" onClick={() => a().run()}>{a().label}</Button>}</Show>
        </div></Show>
      </div>
    </article>
  );
}
