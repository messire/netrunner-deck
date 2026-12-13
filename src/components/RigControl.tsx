import { For, Show, createSignal, onCleanup, onMount } from "solid-js";
import { needsReboot, rebootBlock, rebootNote, type RigInfo, type RigPhase } from "../rig";
import { labelOf, type ServerView } from "../servers";

/** The yellow "!" in a triangle: something here waits for the person. */
export const Warn = (p: { title?: string }) => <i class="warn-tri" role="img" aria-label={p.title ?? "needs attention"} title={p.title}>!</i>;

export interface Rigs {
  info: (server: string) => RigInfo | undefined;
  phase: (server: string) => RigPhase | undefined;
  reboot: (server: string) => void;
}

const PhaseText = (p: { phase?: RigPhase; pending: boolean }) => (
  <Show when={p.phase} fallback={<Show when={p.pending}><span class="rig-st warn">FIRMWARE MISMATCH</span></Show>}>
    {(ph) => {
      const failed = () => { const x = ph(); return x.state === "failed" ? x.error : null; };
      return <span class={`rig-st ${ph().state}`} title={failed() ?? undefined}>{ph().state === "rebooting" ? "REBOOTING…" : ph().state === "restored" ? "LINK RESTORED" : `FLATLINED · ${failed()}`}</span>;
    }}
  </Show>
);

/** Preferences → RIG CONTROL: every connected server and its REBOOT. */
export default function RigControl(p: { servers: ServerView[]; rigs: Rigs }) {
  const [armed, setArmed] = createSignal<string | null>(null);
  return (
    <div class="rigs">
      <For each={p.servers} fallback={<p class="micro">no servers connected</p>}>{(s) => {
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
              <button class={`btn rig-btn ${pending() ? "warn" : ""}`} disabled={busy() || !!block()} aria-label={`reboot ${s.name}`} onClick={() => setArmed(s.id)}>
                <Show when={pending() && !busy()}><Warn title="its sessions still run the old harness" /></Show>REBOOT
              </button>}>
              <button class="btn danger rig-btn" ref={(el) => setTimeout(() => el.focus(), 0)} onBlur={() => setArmed(null)} onClick={() => { setArmed(null); p.rigs.reboot(s.id); }}>REBOOT?</button>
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
      <div class="dlgbox wiz rig-dlg" role="dialog" aria-modal="true" aria-label="Harness synced: reboot the server" onClick={(e) => e.stopPropagation()}>
        <div class="dlgt"><Warn /> SHARD FLASHED <span class="crumb"><span>› {names()}</span></span></div>
        <p>New harness uploaded. Running sessions are still on the old firmware: reboot the server to jack them into it.</p>
        <For each={p.servers}>{(s) => (
          <div class="rig">
            <div class="rig-who"><span class="nm">{labelOf(s)}</span><span class="micro">{rebootNote(p.rigs.info(s.id)?.os)}</span></div>
            <PhaseText phase={p.rigs.phase(s.id)} pending={needsReboot(p.rigs.info(s.id))} />
          </div>
        )}</For>
        <div class="dlga">
          <span class="micro">{busy() ? "closing this leaves the reboot running" : "reboot anytime: PREFERENCES › RIG CONTROL"}</span><span class="sp" />
          <Show when={!asked()} fallback={<button class="abtn" onClick={p.onClose}>CLOSE</button>}>
            <button class="abtn" onClick={p.onClose}>LATER, CHOOM</button>
            <button ref={now} class="abtn ok" onClick={() => { setAsked(true); for (const s of p.servers) p.rigs.reboot(s.id); }}>REBOOT NOW</button>
          </Show>
        </div>
      </div>
    </div>
  );
}
