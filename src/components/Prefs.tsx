import { For, Show, createResource, createSignal, onCleanup, onMount } from "solid-js";
import { kept } from "../kept";
import Reveal from "./Reveal";
import { api } from "../api";
import { dotOf, hintOf, labelOf, machineErrorOf, machineOfServer, machinesOf, type Probed, type ServerView, type ServersView } from "../servers";
import AddHostDialog from "./AddHostDialog";
import Connections from "./Connections";
import Secrets from "./Secrets";
import RigControl, { Warn, type Rigs } from "./RigControl";
import { needsReboot, type RigInfo } from "../rig";
import { MODE_HINT, MODE_TITLE, PERMISSION_MODES } from "../agent";
import { modelChoices, type ChatDefaults } from "../chatDefaults";
import type { NotifyKind, NotifySettings } from "../notify";
import { accountLabel, type Account } from "../api";
import { ordered, type AccountsMode, type AutoSwitch } from "../accountPrefs";

/** Preferences → ACCOUNTS: one connected server's accounts and AUTO-SWITCH settings. */
export interface AccountPage {
  id: string;
  name: string;
  /** server: kept by the deck-server; local: kept by Deck (older deck-server); unmanaged: Herdr or not reachable. */
  mode: AccountsMode;
  reachable: boolean;
  accounts: Account[];
  settings: AutoSwitch;
}

/**
 * PREFERENCES (Ctrl+,): a modal panel with sections on the left. SERVERS:
 * what is connected, what discovery found (offered, never connected by
 * itself), machines that cannot be reached, and + ADD (a dialog: user,
 * host, port, CHECK). CONNECTIONS: what each machine is signed in to
 * (GitHub). SECRETS: each machine's `~/.claude/.env`. Esc closes.
 */
export default function Prefs(p: {
  view?: ServersView;
  panes: (server: string) => number;
  scanning: boolean;
  error?: string | null;
  onScan: () => void;
  onConnect: (id: string) => void;
  onDisconnect: (id: string) => void;
  onStop: (id: string) => void;
  onRename: (id: string, name: string) => void;
  onForget: (id: string) => void;
  onRemoveHost: (machine: string) => void;
  onProbe: (user: string, host: string, port: number) => Promise<Probed[]>;
  onAddHost: (user: string, host: string, port: number, sockets: string[]) => Promise<void>;
  /** The selected session's server: SECRETS opens on its machine. */
  active?: string | null;
  /** NOTIFICATIONS: which agent events raise a Windows notification, and the sound. */
  notify: NotifySettings;
  onNotify: (s: NotifySettings) => void;
  onTestSound: (kind: NotifyKind) => void;
  /** ACCOUNTS: every connected server, its accounts and AUTO-SWITCH settings. */
  accountPages: AccountPage[];
  onAutoSwitch: (server: string, s: AutoSwitch) => void;
  /** CHAT: what every new chat starts with (null = the CLI's own default). */
  chatDefaults: ChatDefaults;
  onChatDefaults: (d: ChatDefaults) => void;
  /** Models the open sessions listed, for the CHAT model picker. */
  models: string[];
  /** RIG CONTROL: each deck-server's state and its reboot. */
  rigs: Rigs;
  onClose: () => void;
}) {
  let panel!: HTMLDivElement;
  let addBtn!: HTMLButtonElement;
  const [renaming, setRenaming] = createSignal<string | null>(null);
  const [adding, setAdding] = createSignal(false);
  const [section, setSection] = createSignal<"servers" | "connections" | "secrets" | "chat" | "notifications" | "accounts" | "rig">("servers");
  /** The row whose REMOVE MACHINE waits for a second click. */
  const [armed, setArmed] = createSignal<string | null>(null);
  const rows = kept(() => p.view?.servers ?? [], "id");
  const down = kept(() => p.view?.unreachable ?? [], "machine");
  const connected = () => rows().filter((s) => s.connected);
  const offered = () => rows().filter((s) => !s.connected);
  const online = () => connected().filter((s) => s.status.state === "online").length;
  const machines = () => machinesOf(rows());
  const rebootPending = () => connected().some((s) => needsReboot(p.rigs.info(s.id)));
  /** SECRETS has unsaved edits: closing waits for SAVE or RELOAD. */
  const [secretsDirty, setSecretsDirty] = createSignal(false);
  const [held, setHeld] = createSignal(false);
  const close = () => {
    if (secretsDirty()) { setSection("secrets"); setHeld(true); setTimeout(() => setHeld(false), 2500); return; }
    p.onClose();
  };

  onMount(() => {
    const prev = document.activeElement as HTMLElement | null;
    setTimeout(() => (rows().length ? panel.querySelector<HTMLElement>(".pbody:not([hidden]) button:not(:disabled)")?.focus() : addBtn?.focus()), 0);
    onCleanup(() => prev?.focus?.());
  });
  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Escape" && armed()) { e.preventDefault(); e.stopPropagation(); setArmed(null); }
    else if (e.key === "Escape" && !renaming() && !adding()) { e.preventDefault(); e.stopPropagation(); close(); }
  };
  const closeAdd = () => { setAdding(false); setTimeout(() => addBtn?.focus(), 0); };

  /** ✕ of a machine (in row `at`): the first click arms it, the second removes the machine and all its servers. */
  const Remove = (q: { machine: string; at: string }) => (
    <Show when={armed() === q.at} fallback={
      <button class="btn" title={`remove ${q.machine} and all its servers`} aria-label={`remove machine ${q.machine}`} onClick={() => setArmed(q.at)}>✕</button>}>
      <button class="btn danger" title={`disconnect and forget every server on ${q.machine}`} onBlur={() => setArmed(null)}
              ref={(el) => setTimeout(() => el.focus(), 0)} onClick={() => { setArmed(null); p.onRemoveHost(q.machine); }}>REMOVE MACHINE?</button>
    </Show>
  );

  const Row = (q: { s: ServerView }) => {
    const s = () => q.s;
    const hint = () => hintOf(s().status.error);
    // deck-server says which build it is and whether it keeps itself up to date.
    const [info] = createResource(() => (s().connected && s().kind === "deck-server" && s().status.state === "online" ? s().id : null),
      (id) => api.machine<RigInfo>(id, "deck.server.info")
        // A deck-server too old to answer does not update itself either.
        .catch((e) => (/unknown variant|invalid request/.test(String(e)) ? { version: "", commit: null, updates: false } : null)));
    return (
      <tr class={s().status.state === "offline" ? "bad" : ""}>
        <td>
          <button class="sw" role="switch" aria-checked={s().connected} aria-label={`connect ${s().name}`}
                  onClick={() => (s().connected ? p.onDisconnect(s().id) : p.onConnect(s().id))} />
        </td>
        <td class="who">
          <Show when={renaming() === s().id} fallback={
            <span class="nm" title="double-click to rename" onDblClick={() => setRenaming(s().id)}><span class={`dot ${dotOf(s())}`} /> {labelOf(s())}</span>}>
            <input class="ren" value={s().name} aria-label="server name" ref={(el) => setTimeout(() => { el.focus(); el.select(); }, 0)}
                   onKeyDown={(e) => {
                     if (e.key === "Enter") { p.onRename(s().id, e.currentTarget.value); setRenaming(null); }
                     else if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); setRenaming(null); }
                   }}
                   onBlur={() => setRenaming(null)} />
          </Show>
          <span class="addr" title={s().address}>{s().address}</span>
          <Show when={s().status.state === "offline" && s().status.error}>
            {(err) => <span class="err" title={err()}>{hint() ?? err()}</span>}
          </Show>
          <Show when={s().connected && !s().found && !s().status.version && s().status.state !== "online"}>
            <span class="hint">not found by the last scan</span>
          </Show>
        </td>
        <td><span class="kind">{s().kind}</span>{s().new ? <span class="kind new">new</span> : null}{s().manual && !s().remote ? <span class="kind">manual</span> : null}</td>
        <td class="mono" title={info()?.commit ? `commit ${info()!.commit}` : s().status.version ?? undefined}>
          {s().status.version ? `${s().status.version}${s().status.protocol != null ? ` · p${s().status.protocol}` : ""}` : "—"}
          <Show when={info()?.commit}>{(c) => <span class="micro"> · {c().slice(0, 7)}</span>}</Show>
          <Show when={info() && !info()!.updates}><span class="kind stale" title="built by hand, without a release commit: it never updates itself — start a release build of deck-server instead">LOCAL BUILD · NO UPDATES</span></Show>
        </td>
        <td class="mono">{s().connected && s().status.state === "online" ? p.panes(s().id) : "—"}</td>
        <td class="act">
          <Show when={!s().remote && s().status.state === "online" && armed() !== s().id}>
            <Show when={armed() === `stop:${s().id}`} fallback={
              <button class="btn" title="shut this server down: its sessions and terminals end" onClick={() => setArmed(`stop:${s().id}`)}>STOP</button>}>
              <button class="btn danger" title="shut the server down now — every session and terminal in it ends" onBlur={() => setArmed(null)}
                      ref={(el) => setTimeout(() => el.focus(), 0)} onClick={() => { setArmed(null); p.onStop(s().id); }}>STOP SERVER?</button>
            </Show>
          </Show>
          <Show when={armed() !== s().id && armed() !== `stop:${s().id}`}>
            <Show when={!s().connected} fallback={
              <Show when={s().status.state === "offline"} fallback={<button class="btn" onClick={() => setRenaming(s().id)}>RENAME</button>}>
                <button class="btn" onClick={p.onScan}>RETRY</button>
              </Show>}>
              <button class="btn pri" onClick={() => p.onConnect(s().id)}>CONNECT</button>
            </Show>
          </Show>
          <Show when={s().machine} fallback={
            <Show when={s().manual}><button class="btn" title="remove this address from the list" aria-label={`remove ${s().name}`} onClick={() => p.onForget(s().id)}>✕</button></Show>}>
            {(m) => <Remove machine={m()} at={s().id} />}
          </Show>
        </td>
      </tr>
    );
  };

  return (
    <div class="palette-backdrop prefs-backdrop" onMouseDown={(e) => { if (e.target === e.currentTarget) close(); }}>
      <div ref={panel} class="prefs" role="dialog" aria-modal="true" aria-label="Preferences" onKeyDown={onKey}>
        <nav class="pnav">
          <div class="h">PREFERENCES</div>
          <a class={section() === "servers" ? "on" : ""} aria-current={section() === "servers" ? "page" : undefined} onClick={() => setSection("servers")}>SERVERS</a>
          <a class={section() === "connections" ? "on" : ""} aria-current={section() === "connections" ? "page" : undefined} onClick={() => setSection("connections")}>CONNECTIONS</a>
          <a class={section() === "secrets" ? "on" : ""} aria-current={section() === "secrets" ? "page" : undefined} onClick={() => setSection("secrets")}>SECRETS</a>
          <a class={section() === "chat" ? "on" : ""} aria-current={section() === "chat" ? "page" : undefined} onClick={() => setSection("chat")}>CHAT</a>
          <a class={section() === "accounts" ? "on" : ""} aria-current={section() === "accounts" ? "page" : undefined} onClick={() => setSection("accounts")}>ACCOUNTS</a>
          <a class="soon">VIEW · soon</a>
          <a class={section() === "notifications" ? "on" : ""} aria-current={section() === "notifications" ? "page" : undefined} onClick={() => setSection("notifications")}>NOTIFICATIONS</a>
          <a class={section() === "rig" ? "on" : ""} aria-current={section() === "rig" ? "page" : undefined} onClick={() => setSection("rig")}>RIG CONTROL<Show when={rebootPending()}><Warn title="a server waits for a reboot" /></Show></a>
        </nav>
        <Show when={section() === "rig"}>
          <div class="pbody">
            <div class="phead">
              <h3>RIG CONTROL</h3>
              <Show when={rebootPending()}><Warn title="a server waits for a reboot" /></Show>
              <span class="micro">your servers · reboot anytime</span>
              <span class="sp" />
              <button class="btn" aria-label="close" onClick={close}>✕</button>
            </div>
            <RigControl servers={connected()} rigs={p.rigs} />
            <p class="micro">A session reads its harness once, when it boots. After SYNC writes to a machine, its server is marked until the next reboot.</p>
          </div>
        </Show>
        <Show when={section() === "connections"}>
          <div class="pbody">
            <div class="phead">
              <h3>CONNECTIONS</h3>
              <span class="micro">per machine: what its deck-server is signed in to</span>
              <span class="sp" />
              <button class="btn" aria-label="close" onClick={close}>✕</button>
            </div>
            <Connections servers={machines()} />
          </div>
        </Show>
        <Show when={section() === "accounts"}>
          <div class="pbody">
            <div class="phead">
              <h3>ACCOUNTS</h3>
              <span class="micro">auto-switch: when the active account reaches its 5h or 7d limit, switch to the next one</span>
              <span class="sp" />
              <button class="btn" aria-label="close" onClick={close}>✕</button>
            </div>
            <Show when={p.accountPages.length} fallback={<p class="micro">no servers connected</p>}>
            <For each={p.accountPages}>{(pg) => {
              const cur = () => pg.settings;
              const set = (patch: Partial<AutoSwitch>) => p.onAutoSwitch(pg.id, { ...cur(), ...patch });
              return (
                <details class="acc-server" open>
                  <summary><span class="lbl">{pg.name.toUpperCase()}</span></summary>
                  <Show when={pg.mode !== "unmanaged"} fallback={<p class="micro">{pg.reachable ? "accounts are not managed on this server" : "not reachable now"}</p>}>
                    <div class="chat-defaults notify-set">
                      <span class="lbl">AUTO-SWITCH</span>
                      <span class="row-sw"><button class="sw" role="switch" aria-checked={cur().enabled} aria-label={`switch accounts on ${pg.name} automatically at the limit`} onClick={() => set({ enabled: !cur().enabled })} />
                        <span class="micro">{pg.mode === "server" ? "the server switches by itself, also while Deck is closed" : "kept in Deck; the server will take this over after it updates"}</span></span>
                    </div>
                    <Show when={pg.accounts.length} fallback={<p class="micro">no accounts on {pg.name}</p>}>
                      <p class="micro">ORDER · top first · the switch takes an account out of auto-switching</p>
                      <div class="acc-order">
                        <For each={ordered(pg.accounts, cur().order)}>
                          {(a, i) => {
                            const key = a.email.toLowerCase();
                            const move = (d: number) => {
                              const list = ordered(pg.accounts, cur().order).map((x) => x.email.toLowerCase());
                              const j = i() + d;
                              if (j < 0 || j >= list.length) return;
                              [list[i()], list[j]] = [list[j], list[i()]];
                              const rest = cur().order.filter((e) => !list.includes(e));
                              set({ order: [...list, ...rest] });
                            };
                            const included = () => !cur().excluded.includes(key);
                            return (
                              <div class={`acc-row ${included() ? "" : "off"}`}>
                                <span class="n">{String(i() + 1).padStart(2, "0")}</span>
                                <span class="nm" title={a.email}>{accountLabel(a)}</span>
                                <span class="micro em">{a.email}{a.active ? " · ACTIVE" : ""}</span>
                                <button class="btn" disabled={i() === 0} aria-label="move up" onClick={() => move(-1)}>▲</button>
                                <button class="btn" disabled={i() === pg.accounts.length - 1} aria-label="move down" onClick={() => move(1)}>▼</button>
                                <button class="sw" role="switch" aria-checked={included()} aria-label="auto-switch to this account"
                                  onClick={() => { const off = cur().excluded.filter((e) => e !== key); set({ excluded: included() ? [...off, key] : off }); }} />
                              </div>
                            );
                          }}
                        </For>
                      </div>
                    </Show>
                  </Show>
                </details>
              );
            }}</For>
            </Show>
            <p class="micro">Names: right-click an account in the ACCOUNTS panel → RENAME. Names are kept on this computer; order and auto-switch on each deck-server (in Deck until an older one updates).</p>
          </div>
        </Show>
        <Show when={section() === "notifications"}>
          <div class="pbody">
            <div class="phead">
              <h3>NOTIFICATIONS</h3>
              <span class="micro">agents on every connected server · only for a session you are not looking at</span>
              <span class="sp" />
              <button class="btn" aria-label="close" onClick={close}>✕</button>
            </div>
            <div class="chat-defaults notify-set">
              <span class="lbl">NEEDS YOU</span>
              <span class="row-sw"><button class="sw" role="switch" aria-checked={p.notify.request} aria-label="notify when an agent needs you" onClick={() => p.onNotify({ ...p.notify, request: !p.notify.request })} /><span class="micro">a question or a permission prompt is waiting</span></span>
              <span class="lbl">DONE</span>
              <span class="row-sw"><button class="sw" role="switch" aria-checked={p.notify.done} aria-label="notify when an agent finishes its turn" onClick={() => p.onNotify({ ...p.notify, done: !p.notify.done })} /><span class="micro">an agent finished its turn</span></span>
              <span class="lbl">SOUND</span>
              <span class="row-sw"><button class="sw" role="switch" aria-checked={p.notify.sound} aria-label="play a sound with notifications" onClick={() => p.onNotify({ ...p.notify, sound: !p.notify.sound })} />
                <button class="btn" onClick={() => p.onTestSound("request")}>▶ NEEDS YOU</button><button class="btn" onClick={() => p.onTestSound("done")}>▶ DONE</button></span>
            </div>
            <p class="micro">Windows shows the notification; clicking it brings Deck to the front on that session. Herdr's own sounds, same as in its TUI.</p>
          </div>
        </Show>
        <Show when={section() === "chat"}>
          <div class="pbody">
            <div class="phead">
              <h3>CHAT</h3>
              <span class="micro">what every new chat starts with · CLI DEFAULT leaves it to Claude Code</span>
              <span class="sp" />
              <button class="btn" aria-label="close" onClick={close}>✕</button>
            </div>
            <div class="chat-defaults">
              <label for="def-mode">PERMISSION MODE</label>
              <select id="def-mode" class="asel" value={p.chatDefaults.mode ?? ""} onChange={(e) => p.onChatDefaults({ ...p.chatDefaults, mode: e.currentTarget.value || null })}>
                <option value="">CLI DEFAULT</option>
                <For each={[...PERMISSION_MODES]}>{(m) => <option value={m}>{MODE_TITLE[m]} — {MODE_HINT[m]}</option>}</For>
              </select>
              <label for="def-model">MODEL</label>
              <select id="def-model" class="asel" value={p.chatDefaults.model ?? ""} onChange={(e) => p.onChatDefaults({ ...p.chatDefaults, model: e.currentTarget.value || null })}>
                <option value="">CLI DEFAULT</option>
                <For each={modelChoices(p.models, p.chatDefaults.model)}>{(m) => <option value={m}>{m.toUpperCase()}</option>}</For>
              </select>
            </div>
            <p class="micro">Applied once, when a new chat opens on a deck-server. A chat already open keeps what it has; its header pickers still change it.</p>
          </div>
        </Show>
        <div class="pbody" hidden={section() !== "secrets"}>
          <div class="phead">
            <h3>SECRETS</h3>
            <span class="micro">per machine: ~/.claude/.env, the environment Claude Code reads there</span>
            <span class="sp" />
            <button class="btn" aria-label="close" onClick={close}>✕</button>
          </div>
          <Reveal when={held()}><div class="err" role="alert">Unsaved SECRETS changes: SAVE or RELOAD first.</div></Reveal>
          <Secrets machines={machines()} active={machineOfServer(rows(), machines(), p.active)?.key} onDirty={setSecretsDirty} />
        </div>
        <div class="pbody" hidden={section() !== "servers"}>
          <div class="phead">
            <h3>SERVERS</h3>
            <span class="micro">{connected().length} connected · {online()} online{offered().length ? ` · ${offered().length} found` : ""}{p.scanning ? " · scanning…" : ""}</span>
            <span class="sp" />
            <button class="btn" disabled={p.scanning} onClick={p.onScan}>↻ FIND AGAIN</button>
            <button class="btn" aria-label="close" onClick={close}>✕</button>
          </div>
          <Reveal when={p.error}>{(e) => <div class="err" role="alert">{e()}</div>}</Reveal>
          <Show when={rows().length || down().length} fallback={<div class="micro empty-srv">{p.view?.scanned ? "No servers found. Start Herdr or deck-server here, or + ADD a machine." : "Looking for servers…"}</div>}>
            <table>
              <thead><tr><th>LINK</th><th>SERVER</th><th>KIND</th><th>VERSION</th><th>PANES</th><th /></tr></thead>
              <tbody>
                <For each={connected()}>{(s) => <Row s={s} />}</For>
                <Show when={offered().length}>
                  <tr class="grp"><td colspan="6">FOUND, NOT CONNECTED</td></tr>
                  <For each={offered()}>{(s) => <Row s={s} />}</For>
                </Show>
                <Show when={down().length}>
                  <tr class="grp"><td colspan="6">MACHINES NOT REACHABLE</td></tr>
                  <For each={down()}>{(m) => (
                    <tr class="gone">
                      <td><span class="sw off" aria-hidden="true" /></td>
                      <td class="who">
                        <span class="nm"><span class="dot off" /> {m.machine}</span>
                        <span class="err" title={m.error}>unreachable: {machineErrorOf(m.error)}</span>
                      </td>
                      <td><span class="kind">machine</span></td>
                      <td class="mono">—</td>
                      <td class="mono">—</td>
                      <td class="act"><Show when={armed() !== `machine:${m.machine}`}><button class="btn" onClick={p.onScan} disabled={p.scanning}>RETRY</button></Show><Remove machine={m.machine} at={`machine:${m.machine}`} /></td>
                    </tr>
                  )}</For>
                </Show>
              </tbody>
            </table>
          </Show>
          <div class="add">
            <button ref={addBtn} class="btn pri" onClick={() => setAdding(true)}>+ ADD</button>
            <span class="micro">a machine by user, address and port</span>
          </div>
        </div>
      </div>
      <Reveal as="window" when={adding()}>
        <AddHostDialog onProbe={p.onProbe} onAdd={p.onAddHost} onClose={closeAdd} />
      </Reveal>
    </div>
  );
}
