import { For, Show } from "solid-js";
import type { VersionDiff } from "../constructs";
import { wording } from "../lexicon/copy";

const KIND: Record<string, string> = { "+": "add", "-": "del", "@": "f", "\\": "f" };
const Lines = (q: { lines: string[] }) => <div class="hs-diff"><For each={q.lines}>{(l) => <div class={KIND[l[0]] ?? "same"}>{l || " "}</div>}</For></div>;
const worth = (v: unknown) => (typeof v === "string" ? v : JSON.stringify(v));

/** What one version of a bot has that another has not (#73): the fields of its `bot.json`, then its files. */
export default function BotDiff(p: { d: VersionDiff }) {
  const w = () => wording.constructs;
  const fields = () => p.d.spec.flatMap((f) => [...(f.from === null ? [] : [`-${f.field}: ${worth(f.from)}`]), ...(f.to === null ? [] : [`+${f.field}: ${worth(f.to)}`])]);
  return (
    <>
      <h4>{w().diffOf(p.d.from, p.d.version)}</h4>
      <Show when={p.d.spec.length || p.d.files.length} fallback={<p class="micro">{w().diffNone}</p>}>
        <Show when={p.d.spec.length}><p class="micro">bot.json</p><Lines lines={fields()} /></Show>
        <For each={p.d.files}>{(f) => <><p class="micro">{f.path} · {w().diffKinds[f.change]}</p><Lines lines={f.lines} /></>}</For>
      </Show>
    </>
  );
}
