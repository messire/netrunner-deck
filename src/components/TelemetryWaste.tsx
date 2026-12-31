import { For, Show, createMemo, createSignal } from "solid-js";
import { wording } from "../lexicon/copy";
import { Button } from "../ui";
import { atLeast, count, timeLabel, usd } from "../telemetry";
import { pc } from "../telemetryBot";
import { wasteNames, wasteOf, type BotsReply, type Judged } from "../telemetryWaste";
import "../telemetryWaste.css";

/** Drawn before MORE. */
const FIRST = 5;
const NAMED = 3;
const DAY = 86_400_000;

/**
 * Bots that may ask the model for nothing (#225), above the table of CONSUMERS.
 * It asks nobody and changes nothing: a press leads to the bot's own row.
 */
export default function TelemetryWaste(p: {
  replies: BotsReply[];
  period: { from: number; to: number };
  periodText: string;
  /** Nodes without a report, with the reason: their bots are not here either. */
  away: string[];
  nodeName: (id: string) => string;
  tooOld: (error: string) => boolean;
  reason: (error: string) => string;
  onOpen: (bot: string) => void;
  onRetry: () => void;
}) {
  const w = () => wording.telemetry.waste;
  const waste = createMemo(() => wasteOf(p.replies, p.period));
  const names = createMemo(() => wasteNames([...waste().found, ...waste().little]));
  const [all, setAll] = createSignal(false);
  const drawn = () => (all() ? waste().found : waste().found.slice(0, FIRST));
  const old = () => waste().failed.filter((f) => p.tooOld(f.error));
  const lost = () => waste().failed.filter((f) => !p.tooOld(f.error));
  const away = () => [...lost().map((f) => `${p.nodeName(f.node)} (${p.reason(f.error)})`), ...p.away];

  const signs = (j: Judged) => j.signs.map(({ sign, runs }) => {
    const [n, of, share] = [count(runs), count(j.asked), pc(runs, j.asked)];
    return sign === "idle" ? w().signs.idle(n, of, share, j.perDay < 10 ? String(+j.perDay.toFixed(1)) : count(j.perDay)) : w().signs[sign](n, of, share);
  });
  const lacks = (j: Judged) => j.little.map((l) => (l.why === "few" ? w().few(l.runs) : l.why === "late" ? w().late(timeLabel(l.since)) : w().untied(l.share ? pc(l.share, 1) : null)));
  const days = (ms: number) => (ms > 0 && ms < DAY / 10 ? "<0.1" : String(Math.floor((ms / DAY) * 10) / 10));
  const facts = (j: Judged) => [
    j.done ? w().did(j.done) : null, j.waits ? w().waits(j.waits) : null, j.looks ? w().looks(j.looks) : null,
    w().covered(days(j.covered.ms), Math.max(1, Math.round((p.period.to - p.period.from) / DAY))),
    j.last !== null && j.covered.to - j.last > DAY ? w().last(timeLabel(j.last)) : null, ...lacks(j),
  ].filter(Boolean).join(" · ");
  const least = () => waste().little.slice(0, NAMED).map((j) => `${names().get(j.id)} (${p.nodeName(j.node)}): ${lacks(j).join(", ")}`);
  /** What is not in the list, each with its own reason: neither a gap nor too little data is a clean bill. */
  const rest = () => {
    const { found, clear, little, more, waiting, late } = waste();
    return [
      clear.length ? w().clear(clear.length) : null,
      little.length ? `${w().little(little.length)}: ${[...least(), ...(little.length > NAMED ? [w().others(little.length - NAMED)] : [])].join("; ")}` : null,
      more ? w().cut(more) : null,
      ...late.map((l) => `${p.nodeName(l.node)}: ${l.since === null ? w().unnoted : w().late(timeLabel(l.since))}`),
      !late.length && !found.length && !clear.length && !little.length && !waiting.length && !waste().failed.length && !p.away.length ? w().nobody : null,
    ].filter((x): x is string => x !== null);
  };

  return (
    <section class="tw" aria-label={w().title}>
      <div class="tw-head"><b>{w().title}</b><span class="micro">{p.periodText}</span></div>
      <Show when={waste().found.length}>
        <ul class="tw-list">
          <For each={drawn()}>{(j) => (
            <li>
              <button type="button" class="tw-item" data-bot={j.bot} title={w().open(names().get(j.id)!)} onClick={() => p.onOpen(j.bot)}>
                <span class="tw-who"><b>{names().get(j.id)}</b><small>{p.nodeName(j.node)}</small></span>
                <span class="tw-why"><For each={signs(j)}>{(s) => <span>{s}</span>}</For><small>{facts(j)}</small></span>
                <span class="tw-cost"><Show when={j.spent.est !== null} fallback={<b>{wording.telemetry.bot.noPrice}</b>}><b>{atLeast(usd(j.spent.est), j.spent.gaps.usd)}</b><small>{w().spent}</small></Show></span>
              </button>
            </li>
          )}</For>
        </ul>
        <Show when={!all() && waste().found.length > FIRST}><Button size="compact" onClick={() => setAll(true)}>{wording.telemetry.more} ({waste().found.length - FIRST})</Button></Show>
      </Show>
      <div class="tw-rest" role="status">
        <For each={rest()}>{(s) => <span>{s}</span>}</For>
        <Show when={old().length}><span>{w().tooOld(old().map((f) => p.nodeName(f.node)).join(", "))}</span></Show>
        <Show when={away().length}><span><span class="bad">{wording.telemetry.notIncluded(away().join(", "))}</span> <Show when={lost().length}><Button size="compact" onClick={() => p.onRetry()}>{wording.telemetry.retry}</Button></Show></span></Show>
        <Show when={waste().waiting.length}><span>{wording.telemetry.waiting(waste().waiting.map(p.nodeName).join(", "))}</span></Show>
      </div>
      <p class="tw-about">{w().about}<Show when={waste().found.length}> {w().price}</Show></p>
    </section>
  );
}
