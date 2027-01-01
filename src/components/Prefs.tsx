import { For, Show, createMemo, createResource, createSignal, onCleanup, onMount, type JSX } from "solid-js";
import { kept } from "../kept";
import Reveal from "./Reveal";
import SetRow from "./SetRow";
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
import { Badge, Button, IconButton, InlineEdit, NodeSection, Notice, Switch, createArmed, focusSoon, holdFocus, Icon, LINK_STATE, StateIcon } from "../ui";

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

type Section = "servers" | "connections" | "secrets" | "chat" | "accounts" | "appearance" | "notifications" | "ice" | "cyberware" | "rig" | "updates";

/** One section: its name, its actions and ✕; what it is about; its rows; a note under them. */
function Page(p: { title: string; about?: string; warn?: string; actions?: JSX.Element; note?: string; hidden?: boolean; onClose: () => void; children: JSX.Element }) {
  return (
    <div class="pbody" hidden={p.hidden}>
      <div class="phead">
        <h3>{p.title}</h3>
        <Show when={p.warn}>{(w) => <Warn title={w()} />}</Show>
        <span class="sp" />
        {p.actions}
        <IconButton variant="quiet" label="close" onClick={() => p.onClose()}><Icon name="action.close" /></IconButton>
      </div>
      <Show when={p.about}><p class="set-h">{p.about}</p></Show>
      {p.children}
      <Show when={p.note}><p class="set-h set-note">{p.note}</p></Show>
    </div>
  );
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
  const [section, setSection] = createSignal<Section>("servers");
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
      <IconButton variant="danger" size="compact" title={wording.config.removeMachineHint(q.machine)} label={`remove machine ${q.machine}`} onClick={() => arming.arm(q.at)}><Icon name="action.remove" /></IconButton>}>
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
      <div role="row" class="ui-tr node" classList={{ bad: s().status.state === "offline" }}>
        <span role="cell"><Switch checked={s().connected} label={wording.config.toggleLink(s().name)} onChange={(on) => (on ? p.onConnect(s().id) : p.onDisconnect(s().id))} /></span>
        <span role="cell" class="node-n">
          <StateIcon state={LINK_STATE[dotOf(s())]} />
          <Show when={renaming() === s().id} fallback={<span class="nm" title={`${labelOf(s())}\ndouble-click to rename`} onDblClick={() => setRenaming(s().id)}>{labelOf(s())}</span>}>
            <InlineEdit class="ren" value={s().name} aria-label={wording.config.nodeName} blur="cancel"
                        onSave={(v) => { p.onRename(s().id, v); setRenaming(null); }} onCancel={() => setRenaming(null)} />
          </Show>
          <Show when={s().status.state === "offline"}><Badge size="compact" tone="warning">{lexicon.states.offline}</Badge></Show>
        </span>
        <span role="cell" title={s().status.version ?? undefined}>
          {s().status.version ? `${s().status.version}${s().status.protocol != null ? ` · p${s().status.protocol}` : ""}` : "—"}
        </span>
        <span role="cell" class="is-num">{s().connected && s().status.state === "online" ? p.panes(s().id) : "—"}</span>
        <span role="cell" class="act">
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
            <Show when={s().manual}><IconButton variant="danger" size="compact" title="remove this address from the list" label={`remove ${s().name}`} onClick={() => p.onForget(s().id)}><Icon name="action.remove" /></IconButton></Show>}>
            {(m) => <Remove machine={m()} at={s().id} />}
          </Show>
        </span>
        {/* Its second line: what it is and where; then why it does not answer. */}
        <div role="cell" class="node-sub">
          <Badge size="compact">{s().kind}</Badge>{s().new ? <Badge size="compact" tone="info">new</Badge> : null}{s().manual && !s().remote ? <Badge size="compact">manual</Badge> : null}
          <Show when={info() && !info()!.updates}><Badge size="compact" tone="warning" title="built by hand, without a release commit: it never updates itself — start a release build of deck-server instead">LOCAL BUILD · NO UPDATES</Badge></Show>
          <span class="addr" title={s().address}>{s().address}</span>
          <Show when={info()?.commit}>{(c) => <span class="commit" title={`commit ${c()}`}>{c().slice(0, 7)}</span>}</Show>
        </div>
        <Show when={s().connected && p.nodeMark?.(s().id)}>{(m) => <p role="cell" class="node-why set-h">{m().title}</p>}</Show>
        <Show when={s().connected && !s().found && !s().status.version && s().status.state !== "online"}><p role="cell" class="node-why set-h">not found by the last scan</p></Show>
        <Show when={s().status.state === "offline" && s().status.error}>{(err) => <div role="cell" class="node-why" title={err()}><Notice tone="warning">{hint() ?? err()}</Notice></div>}</Show>
      </div>
    );
  };

  const Nav = (q: { to: Section; label: string; warn?: string }) => (
    <a class="ui-row" classList={{ sel: section() === q.to }} role="button" tabindex="0" aria-current={section() === q.to ? "page" : undefined} onClick={() => setSection(q.to)}
      onKeyDown={(e) => {
        if (e.key === "Enter" || e.key === " ") { e.preventDefault(); setSection(q.to); return; }
        const to = e.key === "ArrowDown" ? e.currentTarget.nextElementSibling : e.key === "ArrowUp" ? e.currentTarget.previousElementSibling : null;
        if (to instanceof HTMLElement && to.matches("a")) { e.preventDefault(); to.focus(); }
      }}><span class="ui-row-n">{q.label}</span><Show when={q.warn}>{(w) => <Warn title={w()} />}</Show></a>
  );

  return (
    <div class="palette-backdrop prefs-backdrop" onMouseDown={(e) => { if (e.target === e.currentTarget) close(); }}>
      <div ref={panel} class="prefs ui-pop" role="dialog" aria-modal="true" aria-label={lexicon.sections.deckConfig} onKeyDown={onKey}>
        <nav class="pnav">
          <div class="h">{lexicon.sections.deckConfig}</div>
          <Nav to="servers" label={lexicon.sections.nodes} />
          <Nav to="connections" label={lexicon.sections.connections} />
          <Nav to="secrets" label={lexicon.sections.keyVault} />
          <Nav to="chat" label={lexicon.sections.comms} />
          <Nav to="accounts" label={lexicon.sections.identities} />
          <Nav to="appearance" label={lexicon.sections.appearance} />
          <Nav to="notifications" label={lexicon.sections.alerts} />
          <Nav to="ice" label={lexicon.sections.ice} />
          <Nav to="cyberware" label={lexicon.sections.cyberware} />
          <Nav to="rig" label={lexicon.sections.rigControl} warn={rebootPending() ? wording.rig.waits : undefined} />
          <Nav to="updates" label={lexicon.sections.updates} warn={p.updates.pending() ? lexicon.messages.update.available : undefined} />
        </nav>
        <Show when={section() === "appearance"}>
          <Page title={lexicon.sections.appearance} about={wording.appearance.about} note={wording.appearance.explain} onClose={close}><AppearancePage /></Page>
        </Show>
        <Show when={section() === "updates"}>
          <Page title={lexicon.sections.updates} about={wording.updates.about} note={wording.updates.explain} warn={p.updates.pending() ? lexicon.messages.update.available : undefined} onClose={close}
            actions={<Button disabled={p.updates.checking()} onClick={p.updates.check} icon={<Icon name="action.refresh" />}>{wording.updates.check}</Button>}>
            <UpdatesPage servers={connected().filter((s) => s.kind === "deck-server")} rigs={p.rigs} updates={p.updates} />
          </Page>
        </Show>
        <Show when={section() === "ice"}>
          <Page title={lexicon.sections.ice} about={wording.ice.about} note={wording.ice.explain} onClose={close}><Ice servers={onlineOf("deck-server")} /></Page>
        </Show>
        <Show when={section() === "cyberware"}>
          <Page title={lexicon.sections.cyberware} about={wording.cyberware.about} note={wording.cyberware.explain} onClose={close}>
            <Reveal when={held()}><div role="alert"><Notice tone="warning">{wording.persona.unsaved}</Notice></div></Reveal>
            <Cyberware servers={onlineOf()} />
          </Page>
        </Show>
        <Show when={section() === "rig"}>
          <Page title={lexicon.sections.rigControl} about={wording.rig.about} note={wording.rig.explain} warn={rebootPending() ? wording.rig.waits : undefined} onClose={close}><RigControl servers={connected()} rigs={p.rigs} /></Page>
        </Show>
        <Show when={section() === "connections"}>
          <Page title={lexicon.sections.connections} about="per machine: what its deck-server is signed in to" onClose={close}><Connections servers={machines()} /></Page>
        </Show>
        <Show when={section() === "accounts"}>
          <Page title={lexicon.sections.identities} about={wording.config.identitiesAbout} note={wording.config.names} onClose={close}>
            <Show when={p.accountPages.length} fallback={<p class="set-h">{wording.config.none}</p>}>
            {/* By id: a changed page keeps its section, and what is open in it. */}
            <For each={pageIds()}>{(id) => <Show when={p.accountPages.find((x) => x.id === id)}>{(pg) => {
              const cur = () => pg().settings;
              const set = (patch: Partial<AutoSwitch>) => p.onAutoSwitch(pg().id, { ...cur(), ...patch });
              return (
                <NodeSection kind="settings" name={pg().name}>
                  <Show when={pg().mode !== "unmanaged"} fallback={<p class="set-h">{pg().reachable ? wording.config.unmanaged : "not reachable now"}</p>}>
                    <Show when={pg().unread === undefined} fallback={<Notice tone="danger">{wording.errors.autoSwitch(pg().unread)}</Notice>}>
                    <SetRow label="AUTO-SWITCH" hint={pg().mode === "server" ? wording.config.autoSwitchNode : wording.config.autoSwitchDeck}>
                      <Switch checked={cur().enabled} label={wording.config.autoSwitchLabel(pg().name)} onChange={(enabled) => set({ enabled })} />
                    </SetRow>
                    <Show when={pg().accounts.length} fallback={<p class="set-h">{wording.config.noIdentities(pg().name)}</p>}>
                      <p class="set-h">{wording.config.order}</p>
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
                              <div class={`ui-tr acc-row ${included() ? "" : "off"}`}>
                                <span class="n">{String(i() + 1).padStart(2, "0")}</span>
                                <span class="nm" title={a.email}>{accountLabel(a)}</span>
                                <span class="em" title={a.email}>{a.email}{a.active ? ` · ${lexicon.states.active}` : ""}</span>
                                <IconButton size="compact" disabled={i() === 0} label="move up" onClick={() => move(-1)}><Icon name="action.up" /></IconButton>
                                <IconButton size="compact" disabled={i() === pg().accounts.length - 1} label="move down" onClick={() => move(1)}><Icon name="action.down" /></IconButton>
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
          </Page>
        </Show>
        <Show when={section() === "notifications"}>
          <Page title={lexicon.sections.alerts} about={wording.config.alertsAbout} note={wording.config.alertsNote} onClose={close}>
            <SetRow label={wording.config.alertInput} hint={wording.config.alertInputHint}><Switch checked={p.notify.request} label={wording.config.alertInputLabel} onChange={(request) => p.onNotify({ ...p.notify, request })} /></SetRow>
            <SetRow label={wording.config.alertDone} hint={wording.config.alertDoneHint}><Switch checked={p.notify.done} label={wording.config.alertDoneLabel} onChange={(done) => p.onNotify({ ...p.notify, done })} /></SetRow>
            <SetRow label="SOUND">
              <Switch checked={p.notify.sound} label={wording.config.alertSound} onChange={(sound) => p.onNotify({ ...p.notify, sound })} />
              <Button icon={<Icon name="action.play" />} onClick={() => p.onTestSound("request")}>{wording.config.alertInput}</Button><Button icon={<Icon name="action.play" />} onClick={() => p.onTestSound("done")}>{wording.config.alertDone}</Button>
            </SetRow>
          </Page>
        </Show>
        <Show when={section() === "chat"}>
          <Page title={lexicon.sections.comms} about={wording.config.commsAbout} note={wording.config.commsNote} onClose={close}>
            <SetRow label="PERMISSION MODE" for="def-mode">
              <select id="def-mode" class="ui-field asel" value={p.chatDefaults.mode ?? ""} onChange={(e) => p.onChatDefaults({ ...p.chatDefaults, mode: e.currentTarget.value || null })}>
                <option value="">CLI DEFAULT</option>
                <For each={[...PERMISSION_MODES]}>{(m) => <option value={m}>{MODE_TITLE[m]} — {MODE_HINT[m]}</option>}</For>
              </select>
            </SetRow>
            <SetRow label="MODEL" for="def-model">
              <select id="def-model" class="ui-field asel" value={p.chatDefaults.model ?? ""} onChange={(e) => p.onChatDefaults({ ...p.chatDefaults, model: e.currentTarget.value || null })}>
                <option value="">CLI DEFAULT</option>
                <For each={modelChoices(p.models, p.chatDefaults.model)}>{(m) => <option value={m}>{m.toUpperCase()}</option>}</For>
              </select>
            </SetRow>
          </Page>
        </Show>
        <Page title={lexicon.sections.keyVault} about="per machine: ~/.claude/.env, the environment Claude Code reads there" hidden={section() !== "secrets"} onClose={close}>
          <Reveal when={held()}><div role="alert"><Notice tone="warning">{wording.vault.unsaved}</Notice></div></Reveal>
          <Secrets machines={machines()} active={machineOfServer(rows(), machines(), p.active)?.key} onDirty={setSecretsDirty} />
        </Page>
        <Page title={lexicon.sections.nodes} about={wording.config.nodesSummary(connected().length, online(), offered().length, !!p.scanning)} hidden={section() !== "servers"} onClose={close}
          actions={<Button disabled={p.scanning} onClick={p.onScan} icon={<Icon name="action.refresh" />}>{wording.config.rescan}</Button>}>
          <Reveal when={p.error}>{(e) => <div role="alert"><Notice tone="danger">{e()}</Notice></div>}</Reveal>
          <Show when={rows().length || down().length} fallback={<p class="set-h">{p.view?.scanned ? wording.config.noNodes : wording.config.scanning}</p>}>
            <div class="nodes" role="table" aria-label={lexicon.sections.nodes}>
              <div role="row" class="ui-tr is-head"><span role="columnheader">{wording.config.linkColumn}</span><span role="columnheader">{lexicon.entities.node.one}</span><span role="columnheader">VERSION</span><span role="columnheader" class="is-num">PANES</span><span /></div>
              <For each={connected()}>{(s) => <Row s={s} />}</For>
              <Show when={offered().length}>
                <div class="node-grp">{wording.config.detected}</div>
                <For each={offered()}>{(s) => <Row s={s} />}</For>
              </Show>
              <Show when={down().length}>
                <div class="node-grp">MACHINES NOT REACHABLE</div>
                <For each={down()}>{(m) => (
                  <div role="row" class="ui-tr node gone">
                    <span role="cell"><span class="sw off" aria-hidden="true" /></span>
                    <span role="cell" class="node-n"><StateIcon state={LINK_STATE.bad} /><span class="nm" title={m.machine}>{m.machine}</span></span>
                    <span role="cell">—</span>
                    <span role="cell" class="is-num">—</span>
                    <span role="cell" class="act"><Show when={armed() !== `machine:${m.machine}`}><Button size="compact" onClick={p.onScan} disabled={p.scanning}>{lexicon.verbs.rescan}</Button></Show><Remove machine={m.machine} at={`machine:${m.machine}`} /></span>
                    <div role="cell" class="node-why" title={m.error}><Notice tone="warning">{machineErrorOf(m.error)}</Notice></div>
                  </div>
                )}</For>
              </Show>
            </div>
          </Show>
          <div class="set-acts">
            <Button ref={addBtn} variant="primary" onClick={() => setAdding(true)} icon={<Icon name="action.add" />}>{wording.config.addNode}</Button>
            <span class="set-h">a machine by user, address and port</span>
          </div>
        </Page>
      </div>
      <Reveal as="window" when={adding()}>
        <AddHostDialog onProbe={p.onProbe} onAdd={p.onAddHost} onClose={closeAdd} />
      </Reveal>
    </div>
  );
}
