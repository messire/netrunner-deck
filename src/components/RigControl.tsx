import { For, Show, createSignal, onCleanup, onMount } from "solid-js";
import { needsReboot, rebootBlock, rebootNote, type RigInfo, type RigPhase } from "../rig";
import { labelOf, type ServerView } from "../servers";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { Button } from "../ui";

/** The yellow "!" in a triangle: something here waits for the person. */
export const Warn = (p: { title?: string }) => <i class="warn-tri" role="img" aria-label={p.title ?? wording.rig.attention} title={p.title}>!</i>;

export interface Rigs {
  info: (server: string) => RigInfo | undefined;
  phase: (server: string) => RigPhase | undefined;
  reboot: (server: string) => void;
}

const PhaseText = (p: { phase?: RigPhase; pending: boolean }) => (
  <Show when={p.phase} fallback={<Show when={p.pending}><span class="rig-st warn">{wording.rig.mismatch}</span></Show>}>
    {(ph) => {
      const failed = () => { const x = ph(); return x.state === "failed" ? x.error : null; };
      return <span class={`rig-st ${ph().state}`} title={failed() ?? undefined}>{ph().state === "rebooting" ? wording.rig.rebooting : ph().state === "restored" ? wording.rig.restored : wording.rig.flatlined(String(failed()))}</span>;
    }}
  </Show>
);

/** Preferences → RIG CONTROL: every connected server and its REBOOT. */
export default function RigControl(p: { servers: ServerView[]; rigs: Rigs }) {
  const [armed, setArmed] = createSignal<string | null>(null);
  return (
    <div class="rigs">
      <For each={p.servers} fallback={<p class="micro">{wording.config.none}</p>}>{(s) => {
        const info = () => p.rigs.info(s.id);
        const phase = () => p.rigs.phase(s.id);
        const block = () => rebootBlock(s.kind, s.status.state === "online", info());
        const pending = () => needsReboot(info());
        const busy = () => phase()?.state === "rebooting";
        return (
          <div class={`rig ${pending() ? "pending" : ""}`}>
            <div class="rig-who">
              <span class="nm">{labelOf(s)}</span>
              <Show when={busy() || !block()} fallback={<span class="micro">{block()}</span>}><span class="micro">{rebootNote(info()?.os)}</span></Show>
            </div>
            <PhaseText phase={phase()} pending={pending()} />
            <Show when={armed() === s.id && !busy()} fallback={
              <Button class="rig-btn" disabled={busy() || !!block()} aria-label={wording.rig.rebootLabel(s.name)} onClick={() => setArmed(s.id)}>
                <Show when={pending() && !busy()}><Warn title={wording.rig.pendingHint} /></Show>{lexicon.actions.node.reboot}
              </Button>}>
              <Button variant="danger" class="rig-btn" ref={(el) => setTimeout(() => el.focus(), 0)} onBlur={() => setArmed(null)} onClick={() => { setArmed(null); p.rigs.reboot(s.id); }}>{wording.rig.confirm}</Button>
            </Show>
          </div>
        );
      }}</For>
    </div>
  );
}

/** After APPLY: the machines whose sessions still run the old harness. Closing it is LATER: the server keeps the mark. */
export function RebootDialog(p: { servers: ServerView[]; rigs: Rigs; onClose: () => void }) {
  let now!: HTMLButtonElement;
  const [asked, setAsked] = createSignal(false);
  const names = () => p.servers.map((s) => s.name.toUpperCase()).join(" + ");
  const phases = () => p.servers.map((s) => p.rigs.phase(s.id)?.state);
  const busy = () => phases().includes("rebooting");
  onMount(() => {
    setTimeout(() => now?.focus(), 0);
    const onKey = (e: KeyboardEvent) => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); p.onClose(); } };
    window.addEventListener("keydown", onKey, true);
    onCleanup(() => window.removeEventListener("keydown", onKey, true));
  });
  return (
    <div class="veil" onClick={p.onClose}>
      <div class="dlgbox wiz rig-dlg" role="dialog" aria-modal="true" aria-label={wording.rig.syncedLabel} onClick={(e) => e.stopPropagation()}>
        <div class="dlgt"><Warn /> {wording.rig.synced} <span class="crumb"><span>› {names()}</span></span></div>
        <p>{wording.rig.syncedText(p.servers.length)}</p>
        <For each={p.servers}>{(s) => (
          <div class="rig">
            <div class="rig-who"><span class="nm">{labelOf(s)}</span><span class="micro">{rebootNote(p.rigs.info(s.id)?.os)}</span></div>
            <PhaseText phase={p.rigs.phase(s.id)} pending={needsReboot(p.rigs.info(s.id))} />
          </div>
        )}</For>
        <div class="dlga">
          <span class="micro">{busy() ? wording.rig.leaveRunning : wording.rig.anytime}</span><span class="sp" />
          <Show when={!asked()} fallback={<Button onClick={p.onClose}>CLOSE</Button>}>
            <Button onClick={p.onClose}>{lexicon.flavor.later}</Button>
            <Button ref={now} variant="primary" onClick={() => { setAsked(true); for (const s of p.servers) p.rigs.reboot(s.id); }}>{wording.rig.reboot(p.servers.length)}</Button>
          </Show>
        </div>
      </div>
    </div>
  );
}
