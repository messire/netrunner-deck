import { For, Show, onMount, type JSX } from "solid-js";
import { Warn, type Rigs } from "./RigControl";
import type { RigPhase } from "../rig";
import { labelOf, type ServerView } from "../servers";
import { botsNote, checkError, nodeBuild, nodeNote, nodeOffer, offerNote, postponedLines, type Channel, type DeckUpdate, type Offer } from "../updates";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { Button, createArmed } from "../ui";
import SetRow from "./SetRow";

export interface Updates {
  channel: () => Channel;
  setChannel: (c: Channel) => void;
  /** Deck's own release state; `block`: why this build cannot install one. */
  deck: () => DeckUpdate;
  deckBuild: string;
  deckBlock: string | null;
  installDeck: () => void;
  phase: (server: string) => RigPhase | undefined;
  installNode: (server: string) => void;
  /** The name of a chat, for a pane id as the server says it. */
  chatName: (server: string, pane: string) => string;
  /** Something can be installed now: the yellow sign. */
  pending: () => boolean;
  /** Ask Deck's channel and every linked deck-server again. */
  check: () => void;
  checking: () => boolean;
}

/** One program: what runs, what its channel offers, and the button for it (two clicks). */
function Row(p: { name: string; build: string; note: string; hint?: string | null; offer: Offer | null; effect: string; block?: string | null; warn?: string | null; lines?: string[]; phase?: RigPhase; onInstall: () => void }): JSX.Element {
  const arming = createArmed<"install">();
  const armed = () => arming.is("install");
  const busy = () => p.phase?.state === "rebooting";
  const failed = () => (p.phase?.state === "failed" ? p.phase.error : null);
  const verb = () => (p.offer?.older ? wording.updates.rollBack : lexicon.verbs.update);
  return (
    <div class={`rig ${p.offer && !busy() ? "pending" : ""}`}>
      <div class="rig-who">
        <span class="nm">{p.name}</span>
        <span class="set-h">{[p.build, p.block, armed() && !busy() && p.effect].filter(Boolean).join(" · ")}</span>
        <Show when={p.warn}><span class="set-h">{p.warn}</span></Show>
        <For each={p.lines}>{(line) => <span class="set-h">{line}</span>}</For>
      </div>
      <Show when={busy() || failed() || p.phase?.state === "postponed" || (p.phase?.state === "restored" && !p.offer)} fallback={
        <Show when={p.offer} fallback={<span class="set-h" title={p.hint ?? undefined}>{p.note}</span>}>
          {(o) => <span class="rig-st warn"><Warn title={lexicon.messages.update.available} />{wording.updates.offer(o().version, o().older)}</span>}
        </Show>}>
        <span class={`rig-st ${p.phase?.state === "postponed" ? "warn" : p.phase?.state ?? ""}`} title={failed() ?? undefined}>
          {p.phase?.state === "postponed" ? wording.updates.postponed.label : busy() ? `${lexicon.messages.update.installing}…` : failed() ? wording.updates.failed(failed()) : lexicon.messages.update.complete}
        </span>
      </Show>
      <Show when={p.offer || busy()} fallback={<span />}>
        <Button variant="primary" class="rig-btn" disabled={busy() || !!p.block} confirm={`${verb()}?`} armed={armed() && !busy()} aria-label={`${verb()} ${p.name}`}
          {...arming.confirm()} onClick={() => arming.press("install", () => p.onInstall())}>{verb()}</Button>
      </Show>
    </div>
  );
}

/** DECK CONFIG › UPDATES: the release channel, then this Deck and each linked deck-server. */
export default function UpdatesPage(p: { servers: ServerView[]; rigs: Rigs; updates: Updates }) {
  const u = p.updates;
  onMount(() => u.check());
  const deckPhase = (): RigPhase | undefined => (u.deck().installing ? { state: "rebooting" } : undefined);
  const after = (id: string) => { const ph = u.phase(id); return ph?.state === "restored" ? botsNote(ph.bots) : null; };
  const postponed = (id: string) => { const ph = u.phase(id); return ph?.state === "postponed" ? postponedLines(ph.by, (pane) => u.chatName(id, pane)) : []; };
  return (
    <>
      <SetRow label={wording.updates.channel} for="upd-channel">
        <select id="upd-channel" class="ui-field asel" value={u.channel()} onChange={(e) => u.setChannel(e.currentTarget.value as Channel)}>
          <option value="stable">{wording.updates.stable}</option>
          <option value="preview">{wording.updates.preview}</option>
        </select>
      </SetRow>
      <p class="set-sec">{wording.updates.local}</p>
      <div class="rigs">
        <Row name={lexicon.sections.app} build={u.deckBuild} block={u.deckBlock} offer={u.deck().offer} phase={deckPhase()} effect={wording.updates.deckEffect}
          note={u.deck().error ? checkError(u.deck().error!) : u.deck().checked ? wording.updates.current : wording.updates.checking} hint={u.deck().error} onInstall={u.installDeck} />
      </div>
      <p class="set-sec">{lexicon.entities.node.many}</p>
      <div class="rigs">
        <For each={p.servers} fallback={<p class="set-h">{wording.updates.noNodes}</p>}>{(s) => {
          const info = () => p.rigs.info(s.id);
          const online = () => s.status.state === "online";
          return (
            <Row name={labelOf(s)} build={nodeBuild(info())} offer={online() ? nodeOffer(info()) : null} phase={u.phase(s.id)}
              lines={postponed(s.id)} warn={after(s.id) ?? (online() ? offerNote(info()) : null)}
              effect={info()?.os === "windows" ? wording.rig.noteWindows : wording.updates.nodeEffect}
              note={nodeNote(online(), info())} hint={info()?.update?.error} onInstall={() => u.installNode(s.id)} />
          );
        }}</For>
      </div>
    </>
  );
}
