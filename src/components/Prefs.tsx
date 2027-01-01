import { For, Show, createMemo, createResource, createSignal, onCleanup, onMount } from "solid-js";
import { kept } from "../kept";
import Reveal from "./Reveal";
import { api } from "../api";
import { dotOf, hintOf, labelOf, machineErrorOf, machineOfServer, machinesOf, type Probed, type ServerView, type ServersView } from "../servers";
import AddHostDialog from "./AddHostDialog";
import Providers from "./Providers";
import Connections from "./Connections";
import Ice from "./Ice";
import Cyberware from "./Cyberware";
import { unsavedOn } from "../persona";
import AppearancePage from "./Appearance";
import Secrets from "./Secrets";
import RigControl, { Warn, type Rigs } from "./RigControl";
import UpdatesPage, { type Updates } from "./Updates";
import { needsReboot, type RigInfo } from "../rig";
import { MODE_HINT, MODE_TITLE, PERMISSION_MODES } from "../agent";
import { modelChoices, type ChatDefaults } from "../chatDefaults";
import type { NotifyKind, NotifySettings } from "../notify";
import { accountLabel, type Account } from "../api";
import { ordered, type AccountsMode, type AutoSwitch } from "../accountPrefs";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import type { NodeNote } from "./Orchestrators";
import { Badge, Button, IconButton, InlineEdit, NodeSection, Notice, Switch, createArmed, focusSoon, holdFocus } from "../ui";

/** Preferences → ACCOUNTS: one connected server's accounts and AUTO-SWITCH settings. */
export interface AccountPage {
  id: string;
  name: string;
  /** server: kept by the deck-server; local: kept by Deck (older deck-server); unmanaged: Herdr or not reachable. */
  mode: AccountsMode;
  reachable: boolean;
  accounts: Account[];
  settings: AutoSwitch;
  /** Why the server's settings could not be read: then there are none to show or to change. */
  unread?: string;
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
  /** How far what is shown of a node can be trusted, when that is to be said. */
  nodeMark?: (server: string) => NodeNote | null;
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
  /** UPDATES: the release channel, this Deck's update and each deck-server's. */
  updates: Updates;
  onClose: () => void;
}) {
  const pageIds = createMemo(() => p.accountPages.map((x) => x.id), undefined, { equals: (a, b) => a.join("\n") === b.join("\n") });
  let panel!: HTMLDivElement;
  let addBtn!: HTMLButtonElement;
  const [renaming, setRenaming] = createSignal<string | null>(null);
  const [adding, setAdding] = createSignal(false);
  const [section, setSection] = createSignal<"servers" | "connections" | "secrets" | "chat" | "notifications" | "accounts" | "ice" | "cyberware" | "rig" | "updates" | "appearance">("servers");
  /** The row whose REMOVE MACHINE waits for a second click. */
  const arming = createArmed<string>();
  const armed = arming.armed;
  const rows = kept(() => p.view?.servers ?? [], "id");
  const down = kept(() => p.view?.unreachable ?? [], "machine");
  const connected = () => rows().filter((s) => s.connected);
  const offered = () => rows().filter((s) => !s.connected);
  const online = () => connected().filter((s) => s.status.state === "online").length;
  /** Connected servers that answer now (of one kind, if given): ICE and CYBERWARE ask each of them. */
  const onlineOf = (kind?: string) => connected().filter((s) => s.status.state === "online" && (!kind || s.kind === kind));
  const machines = () => machinesOf(rows());
  const rebootPending = () => connected().some((s) => needsReboot(p.rigs.info(s.id)));
  /** SECRETS has unsaved edits: closing waits for SAVE or RELOAD. */
  const [secretsDirty, setSecretsDirty] = createSignal(false);
  const [held, setHeld] = createSignal(false);
  const close = () => {
    if (secretsDirty()) { setSection("secrets"); setHeld(true); setTimeout(() => setHeld(false), 2500); return; }
    if (unsavedOn(onlineOf().map((s) => s.id))) { setSection("cyberware"); setHeld(true); setTimeout(() => setHeld(false), 2500); return; }
    p.onClose();
  };

  onMount(() => {
    focusSoon(() => (rows().length ? panel.querySelector<HTMLElement>(".pbody:not([hidden]) button:not(:disabled)") : addBtn));
  });
  holdFocus(() => panel);
  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Escape" && armed()) { e.preventDefault(); e.stopPropagation(); arming.disarm(); }
    else if (e.key === "Escape" && !renaming() && !adding()) { e.preventDefault(); e.stopPropagation(); close(); }
  };
  // Back to ADD once the form is gone; dropped if the panel closes first.
  let refocus = () => {};
  onCleanup(() => refocus());
  const closeAdd = () => { setAdding(false); refocus(); refocus = focusSoon(() => addBtn); };

  /** ✕ of a machine (in row `at`): the first click arms it, the second removes the machine and all its servers. */
  const Remove = (q: { machine: string; at: string }) => (
    <Show when={armed() === q.at} fallback={
      <IconButton variant="danger" size="compact" title={wording.config.removeMachineHint(q.machine)} label={`remove machine ${q.machine}`} onClick={() => arming.arm(q.at)}>✕</IconButton>}>
      <Button variant="danger" size="compact" title={wording.config.removeMachineConfirm(q.machine)} {...arming.confirm({ takeFocus: true })}
              onClick={() => { arming.disarm(); p.onRemoveHost(q.machine); }}>REMOVE MACHINE?</Button>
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
          <Switch checked={s().connected} label={wording.config.toggleLink(s().name)} onChange={(on) => (on ? p.onConnect(s().id) : p.onDisconnect(s().id))} />
        </td>
        <td class="who">
          <Show when={renaming() === s().id} fallback={
            <span class="nm" title="double-click to rename" onDblClick={() => setRenaming(s().id)}><span class={`dot ${dotOf(s())}`} /> {labelOf(s())}</span>}>
            <InlineEdit class="ren" value={s().name} aria-label={wording.config.nodeName} blur="cancel"
                        onSave={(v) => { p.onRename(s().id, v); setRenaming(null); }} onCancel={() => setRenaming(null)} />
          </Show>
          <span class="addr" title={s().address}>{s().address}</span>
          <Show when={s().status.state === "offline" && s().status.error}>
            {(err) => <span class="err" title={err()}>{hint() ?? err()}</span>}
          </Show>
          <Show when={s().connected && p.nodeMark?.(s().id)}>{(m) => <span class="hint">{m().title}</span>}</Show>
          <Show when={s().connected && !s().found && !s().status.version && s().status.state !== "online"}>
            <span class="hint">not found by the last scan</span>
          </Show>
        </td>
        <td><Badge>{s().kind}</Badge>{s().new ? <Badge tone="info">new</Badge> : null}{s().manual && !s().remote ? <Badge>manual</Badge> : null}</td>
        <td class="mono" title={info()?.commit ? `commit ${info()!.commit}` : s().status.version ?? undefined}>
          {s().status.version ? `${s().status.version}${s().status.protocol != null ? ` · p${s().status.protocol}` : ""}` : "—"}
          <Show when={info()?.commit}>{(c) => <span class="micro"> · {c().slice(0, 7)}</span>}</Show>
          <Show when={info() && !info()!.updates}><Badge size="compact" tone="warning" title="LOCAL BUILD · NO UPDATES — built by hand, without a release commit: it never updates itself — start a release build of deck-server instead">LOCAL BUILD · NO UPDATES</Badge></Show>
        </td>
        <td class="mono">{s().connected && s().status.state === "online" ? p.panes(s().id) : "—"}</td>
        <td class="act">
          <Show when={!s().remote && s().status.state === "online" && armed() !== s().id}>
            <Show when={armed() === `stop:${s().id}`} fallback={
              <Button size="compact" title={wording.config.terminateHint} onClick={() => arming.arm(`stop:${s().id}`)}>{lexicon.verbs.terminate}</Button>}>
              <Button variant="danger" size="compact" title={wording.config.terminateConfirmHint} {...arming.confirm({ takeFocus: true })}
                      onClick={() => { arming.disarm(); p.onStop(s().id); }}>{wording.config.terminateConfirm}</Button>
            </Show>
          </Show>
          <Show when={armed() !== s().id && armed() !== `stop:${s().id}`}>
            <Show when={!s().connected} fallback={
              <Show when={s().status.state === "offline"} fallback={<Button size="compact" onClick={() => setRenaming(s().id)}>{lexicon.verbs.rename}</Button>}>
                <Button size="compact" onClick={p.onScan}>{lexicon.verbs.rescan}</Button>
              </Show>}>
              <Button variant="primary" size="compact" onClick={() => p.onConnect(s().id)}>{lexicon.actions.link.establish}</Button>
            </Show>
          </Show>
          <Show when={s().machine} fallback={
            <Show when={s().manual}><IconButton variant="danger" size="compact" title="remove this address from the list" label={`remove ${s().name}`} onClick={() => p.onForget(s().id)}>✕</IconButton></Show>}>
            {(m) => <Remove machine={m()} at={s().id} />}
          </Show>
        </td>
      </tr>
    );
  };

  return (
    <div class="palette-backdrop prefs-backdrop" onMouseDown={(e) => { if (e.target === e.currentTarget) close(); }}>
      <div ref={panel} class="prefs ui-pop" role="dialog" aria-modal="true" aria-label={lexicon.sections.deckConfig} onKeyDown={onKey}>
        <nav class="pnav">
          <div class="h">{lexicon.sections.deckConfig}</div>
          <a class={`ui-row ${section() === "servers" ? "sel" : ""}`} aria-current={section() === "servers" ? "page" : undefined} onClick={() => setSection("servers")}>{lexicon.sections.nodes}</a>
          <a class={`ui-row ${section() === "connections" ? "sel" : ""}`} aria-current={section() === "connections" ? "page" : undefined} onClick={() => setSection("connections")}>{lexicon.sections.connections}</a>
          <a class={`ui-row ${section() === "secrets" ? "sel" : ""}`} aria-current={section() === "secrets" ? "page" : undefined} onClick={() => setSection("secrets")}>{lexicon.sections.keyVault}</a>
          <a class={`ui-row ${section() === "chat" ? "sel" : ""}`} aria-current={section() === "chat" ? "page" : undefined} onClick={() => setSection("chat")}>{lexicon.sections.comms}</a>
          <a class={`ui-row ${section() === "accounts" ? "sel" : ""}`} aria-current={section() === "accounts" ? "page" : undefined} onClick={() => setSection("accounts")}>{lexicon.sections.identities}</a>
          <a class={`ui-row ${section() === "appearance" ? "sel" : ""}`} aria-current={section() === "appearance" ? "page" : undefined} onClick={() => setSection("appearance")}>{lexicon.sections.appearance}</a>
          <a class={`ui-row ${section() === "notifications" ? "sel" : ""}`} aria-current={section() === "notifications" ? "page" : undefined} onClick={() => setSection("notifications")}>{lexicon.sections.alerts}</a>
          <a class={`ui-row ${section() === "ice" ? "sel" : ""}`} aria-current={section() === "ice" ? "page" : undefined} onClick={() => setSection("ice")}>{lexicon.sections.ice}</a>
          <a class={`ui-row ${section() === "cyberware" ? "sel" : ""}`} aria-current={section() === "cyberware" ? "page" : undefined} onClick={() => setSection("cyberware")}>{lexicon.sections.cyberware}</a>
          <a class={`ui-row ${section() === "rig" ? "sel" : ""}`} aria-current={section() === "rig" ? "page" : undefined} onClick={() => setSection("rig")}>{lexicon.sections.rigControl}<Show when={rebootPending()}><Warn title={wording.rig.waits} /></Show></a>
          <a class={`ui-row ${section() === "updates" ? "sel" : ""}`} aria-current={section() === "updates" ? "page" : undefined} onClick={() => setSection("updates")}>{lexicon.sections.updates}<Show when={p.updates.pending()}><Warn title={lexicon.messages.update.available} /></Show></a>
        </nav>
        <Show when={section() === "appearance"}>
          <div class="pbody">
            <div class="phead">
              <h3>{lexicon.sections.appearance}</h3>
              <span class="micro">{wording.appearance.about}</span>
              <span class="sp" />
              <IconButton variant="quiet" label="close" onClick={close}>✕</IconButton>
            </div>
            <AppearancePage />
            <p class="micro">{wording.appearance.explain}</p>
          </div>
        </Show>
        <Show when={section() === "updates"}>
          <div class="pbody">
            <div class="phead">
              <h3>{lexicon.sections.updates}</h3>
              <Show when={p.updates.pending()}><Warn title={lexicon.messages.update.available} /></Show>
              <span class="micro">{wording.updates.about}</span>
              <span class="sp" />
              <Button disabled={p.updates.checking()} onClick={p.updates.check} icon="↻">{wording.updates.check}</Button>
              <IconButton variant="quiet" label="close" onClick={close}>✕</IconButton>
            </div>
            <UpdatesPage servers={connected().filter((s) => s.kind === "deck-server")} rigs={p.rigs} updates={p.updates} />
            <p class="micro">{wording.updates.explain}</p>
          </div>
        </Show>
        <Show when={section() === "ice"}>
          <div class="pbody">
            <div class="phead">
              <h3>{lexicon.sections.ice}</h3>
              <span class="micro">{wording.ice.about}</span>
              <span class="sp" />
              <IconButton variant="quiet" label="close" onClick={close}>✕</IconButton>
            </div>
            <Ice servers={onlineOf("deck-server")} />
            <p class="micro">{wording.ice.explain}</p>
          </div>
        </Show>
        <Show when={section() === "cyberware"}>
          <div class="pbody">
            <div class="phead">
              <h3>{lexicon.sections.cyberware}</h3>
              <span class="micro">{wording.cyberware.about}</span>
              <span class="sp" />
              <IconButton variant="quiet" label="close" onClick={close}>✕</IconButton>
            </div>
            <Reveal when={held()}><div class="err" role="alert">{wording.persona.unsaved}</div></Reveal>
            <Cyberware servers={onlineOf()} />
            <p class="micro">{wording.cyberware.explain}</p>
          </div>
        </Show>
        <Show when={section() === "rig"}>
          <div class="pbody">
            <div class="phead">
              <h3>{lexicon.sections.rigControl}</h3>
              <Show when={rebootPending()}><Warn title={wording.rig.waits} /></Show>
              <span class="micro">{wording.rig.about}</span>
              <span class="sp" />
              <IconButton variant="quiet" label="close" onClick={close}>✕</IconButton>
            </div>
            <RigControl servers={connected()} rigs={p.rigs} />
            <p class="micro">{wording.rig.explain}</p>
          </div>
        </Show>
        <Show when={section() === "connections"}>
          <div class="pbody">
            <div class="phead">
              <h3>{lexicon.sections.connections}</h3>
              <span class="micro">per machine: what its deck-server is signed in to</span>
              <span class="sp" />
              <IconButton variant="quiet" label="close" onClick={close}>✕</IconButton>
            </div>
            <Connections servers={machines()} />
          </div>
        </Show>
        <Show when={section() === "accounts"}>
          <div class="pbody">
            <div class="phead">
              <h3>{lexicon.sections.identities}</h3>
              <span class="micro">{wording.config.identitiesAbout}</span>
              <span class="sp" />
              <IconButton variant="quiet" label="close" onClick={close}>✕</IconButton>
            </div>
            <Show when={p.accountPages.length} fallback={<p class="micro">{wording.config.none}</p>}>
            {/* By id: a changed page keeps its section, and what is open in it. */}
            <For each={pageIds()}>{(id) => <Show when={p.accountPages.find((x) => x.id === id)}>{(pg) => {
              const cur = () => pg().settings;
              const set = (patch: Partial<AutoSwitch>) => p.onAutoSwitch(pg().id, { ...cur(), ...patch });
              return (
                <NodeSection kind="settings" name={pg().name}>
                  <Show when={pg().mode !== "unmanaged"} fallback={<p class="micro">{pg().reachable ? wording.config.unmanaged : "not reachable now"}</p>}>
                    <Show when={pg().unread === undefined} fallback={<Notice tone="danger">{wording.errors.autoSwitch(pg().unread)}</Notice>}>
                    <div class="chat-defaults notify-set">
                      <span class="lbl">AUTO-SWITCH</span>
                      <span class="row-sw"><Switch checked={cur().enabled} label={wording.config.autoSwitchLabel(pg().name)} onChange={(enabled) => set({ enabled })} />
                        <span class="micro">{pg().mode === "server" ? wording.config.autoSwitchNode : wording.config.autoSwitchDeck}</span></span>
                    </div>
                    <Show when={pg().accounts.length} fallback={<p class="micro">{wording.config.noIdentities(pg().name)}</p>}>
                      <p class="micro">{wording.config.order}</p>
                      <div class="acc-order">
                        <For each={ordered(pg().accounts, cur().order)}>
                          {(a, i) => {
                            const key = a.email.toLowerCase();
                            const move = (d: number) => {
                              const list = ordered(pg().accounts, cur().order).map((x) => x.email.toLowerCase());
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
                                <span class="micro em">{a.email}{a.active ? ` · ${lexicon.states.active}` : ""}</span>
                                <IconButton disabled={i() === 0} label="move up" onClick={() => move(-1)}>▲</IconButton>
                                <IconButton disabled={i() === pg().accounts.length - 1} label="move down" onClick={() => move(1)}>▼</IconButton>
                                <Switch checked={included()} label={wording.config.autoSwitchTo}
                                  onChange={(on) => { const off = cur().excluded.filter((e) => e !== key); set({ excluded: on ? off : [...off, key] }); }} />
                              </div>
                            );
                          }}
                        </For>
                      </div>
                    </Show>
                    </Show>
                  </Show>
                  <Show when={pg().reachable}><Providers node={pg().id} name={pg().name} /></Show>
                </NodeSection>
              );
            }}</Show>}</For>
            </Show>
            <p class="micro">{wording.config.names}</p>
          </div>
        </Show>
        <Show when={section() === "notifications"}>
          <div class="pbody">
            <div class="phead">
              <h3>{lexicon.sections.alerts}</h3>
              <span class="micro">{wording.config.alertsAbout}</span>
              <span class="sp" />
              <IconButton variant="quiet" label="close" onClick={close}>✕</IconButton>
            </div>
            <div class="chat-defaults notify-set">
              <span class="lbl">{wording.config.alertInput}</span>
              <span class="row-sw"><Switch checked={p.notify.request} label={wording.config.alertInputLabel} onChange={(request) => p.onNotify({ ...p.notify, request })} /><span class="micro">{wording.config.alertInputHint}</span></span>
              <span class="lbl">{wording.config.alertDone}</span>
              <span class="row-sw"><Switch checked={p.notify.done} label={wording.config.alertDoneLabel} onChange={(done) => p.onNotify({ ...p.notify, done })} /><span class="micro">{wording.config.alertDoneHint}</span></span>
              <span class="lbl">SOUND</span>
              <span class="row-sw"><Switch checked={p.notify.sound} label={wording.config.alertSound} onChange={(sound) => p.onNotify({ ...p.notify, sound })} />
                <Button icon="▶" onClick={() => p.onTestSound("request")}>{wording.config.alertInput}</Button><Button icon="▶" onClick={() => p.onTestSound("done")}>{wording.config.alertDone}</Button></span>
            </div>
            <p class="micro">{wording.config.alertsNote}</p>
          </div>
        </Show>
        <Show when={section() === "chat"}>
          <div class="pbody">
            <div class="phead">
              <h3>{lexicon.sections.comms}</h3>
              <span class="micro">{wording.config.commsAbout}</span>
              <span class="sp" />
              <IconButton variant="quiet" label="close" onClick={close}>✕</IconButton>
            </div>
            <div class="chat-defaults">
              <label for="def-mode">PERMISSION MODE</label>
              <select id="def-mode" class="ui-field asel" value={p.chatDefaults.mode ?? ""} onChange={(e) => p.onChatDefaults({ ...p.chatDefaults, mode: e.currentTarget.value || null })}>
                <option value="">CLI DEFAULT</option>
                <For each={[...PERMISSION_MODES]}>{(m) => <option value={m}>{MODE_TITLE[m]} — {MODE_HINT[m]}</option>}</For>
              </select>
              <label for="def-model">MODEL</label>
              <select id="def-model" class="ui-field asel" value={p.chatDefaults.model ?? ""} onChange={(e) => p.onChatDefaults({ ...p.chatDefaults, model: e.currentTarget.value || null })}>
                <option value="">CLI DEFAULT</option>
                <For each={modelChoices(p.models, p.chatDefaults.model)}>{(m) => <option value={m}>{m.toUpperCase()}</option>}</For>
              </select>
            </div>
            <p class="micro">{wording.config.commsNote}</p>
          </div>
        </Show>
        <div class="pbody" hidden={section() !== "secrets"}>
          <div class="phead">
            <h3>{lexicon.sections.keyVault}</h3>
            <span class="micro">per machine: ~/.claude/.env, the environment Claude Code reads there</span>
            <span class="sp" />
            <IconButton variant="quiet" label="close" onClick={close}>✕</IconButton>
          </div>
          <Reveal when={held()}><div class="err" role="alert">{wording.vault.unsaved}</div></Reveal>
          <Secrets machines={machines()} active={machineOfServer(rows(), machines(), p.active)?.key} onDirty={setSecretsDirty} />
        </div>
        <div class="pbody" hidden={section() !== "servers"}>
          <div class="phead">
            <h3>{lexicon.sections.nodes}</h3>
            <span class="micro">{wording.config.nodesSummary(connected().length, online(), offered().length, !!p.scanning)}</span>
            <span class="sp" />
            <Button disabled={p.scanning} onClick={p.onScan} icon="↻">{wording.config.rescan}</Button>
            <IconButton variant="quiet" label="close" onClick={close}>✕</IconButton>
          </div>
          <Reveal when={p.error}>{(e) => <div class="err" role="alert">{e()}</div>}</Reveal>
          <Show when={rows().length || down().length} fallback={<div class="micro empty-srv">{p.view?.scanned ? wording.config.noNodes : wording.config.scanning}</div>}>
            <table>
              <thead><tr><th>{wording.config.linkColumn}</th><th>{lexicon.entities.node.one}</th><th>KIND</th><th>VERSION</th><th>PANES</th><th /></tr></thead>
              <tbody>
                <For each={connected()}>{(s) => <Row s={s} />}</For>
                <Show when={offered().length}>
                  <tr class="grp"><td colspan="6">{wording.config.detected}</td></tr>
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
                      <td><Badge>machine</Badge></td>
                      <td class="mono">—</td>
                      <td class="mono">—</td>
                      <td class="act"><Show when={armed() !== `machine:${m.machine}`}><Button size="compact" onClick={p.onScan} disabled={p.scanning}>{lexicon.verbs.rescan}</Button></Show><Remove machine={m.machine} at={`machine:${m.machine}`} /></td>
                    </tr>
                  )}</For>
                </Show>
              </tbody>
            </table>
          </Show>
          <div class="add">
            <Button ref={addBtn} variant="primary" onClick={() => setAdding(true)} icon="+">{wording.config.addNode}</Button>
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
