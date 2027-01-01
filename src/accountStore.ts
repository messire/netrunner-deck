import { createEffect, createMemo, createSignal, on, onCleanup, onMount } from "solid-js";
import { UNMANAGED, accountLabel, type AccountList, type api } from "./api";
import { accountsOf, afterFailure, answered, sameServer, type KeptAccounts } from "./accounts";
import { loadOrders, localAutoSwitch, markMigrated, migrationFor, nextAccount, saveOrders, settingsOf, switchNotice, type AutoSwitch } from "./accountPrefs";
import { lexicon } from "./lexicon";
import { wording } from "./lexicon/copy";

const READ_EVERY = 15_000;
const WATCH_EVERY = 30_000;
/** Deck switches an older server at most this often. */
const LOCAL_AGAIN = 120_000;

interface Node { id: string; name: string }

export interface AccountsIo {
  /** The server whose accounts are shown (reactive). */
  server: () => string | null;
  /** Deck knows its servers; before that nothing is read (reactive). */
  ready: () => boolean;
  /** The server keeps accounts: a deck-server (reactive). */
  managed: (server: string | null) => boolean;
  /** The servers whose AUTO-SWITCH is followed: every deck-server that can be reached now. */
  watched: () => Node[];
  api: Pick<typeof api, "accountsList" | "accountsSwitch" | "accountsRemove" | "autoSwitchGet" | "autoSwitchSet">;
  /** Another account is active on `server`, whoever switched it. */
  onSwitched: (server: string | null) => void;
  notify: (title: string, text: string) => void;
  /** A server was given Deck's own older AUTO-SWITCH settings. */
  onSettingsSent: () => void;
}

interface State {
  kept?: KeptAccounts;
  error: { server: string | null; message: string } | null;
  /** One switch at a time, over all servers. */
  switching: { server: string | null; number: number } | null;
  switchError: { server: string | null; number: number; message: string } | null;
}

/**
 * The Claude accounts of the server shown: read again every 15 s, switched, removed, and AUTO-SWITCH followed on every server.
 *
 * What an answer may change is decided here. `generation` moves on with each read, with each change of server and with each
 * list taken from elsewhere, which already holds the change. A read counts only while its generation is the current one.
 * Whose list an answer is, and what stays after a failure, say the rules in accounts.ts.
 */
export function createAccounts(io: AccountsIo) {
  const [state, setState] = createSignal<State>({ error: null, switching: null, switchError: null });
  const patch = (x: Partial<State>) => setState((s) => ({ ...s, ...x }));
  let generation = 0;
  /** The generation of the last read while it runs, else 0: a slow server is not asked over again. */
  let reading = 0;
  let disposed = false;

  const target = createMemo(() => (io.ready() ? { server: io.server(), managed: io.managed(io.server()) } : null), null,
    { equals: (a, b) => a?.server === b?.server && a?.managed === b?.managed });
  const read = async () => {
    const at = target();
    if (disposed) return;
    const mine = ++generation;
    reading = 0;
    if (!at) return;
    const { server, managed } = at;
    if (!managed) { patch({ kept: { server, list: UNMANAGED }, error: null }); return; }
    reading = mine;
    try {
      const list = await io.api.accountsList(server);
      if (!disposed && mine === generation) patch({ kept: { server, list }, error: null, switchError: null });
    } catch (e) {
      if (!disposed && mine === generation) patch({ kept: afterFailure(state().kept, server), error: { server, message: String(e) } });
    } finally {
      if (reading === mine) reading = 0;
    }
  };
  createEffect(on(target, () => void read()));

  /** What `server` said counts from now on: an answer to a command, or a list newer than any read that still runs. */
  const accept = (server: string | null, list: AccountList) => {
    const was = state().kept, kept = answered(was, io.server(), server, list);
    if (disposed || kept === was) return;
    generation++;
    patch({ kept, error: null });
  };

  // The AUTO-SWITCH settings of each server, as Deck knows them: what it confirmed last, null for one too old to keep any
  // (Deck's own count there), and over it what is being saved. DECK CONFIG and IDENTITIES both read them here.
  const [confirmed, setConfirmed] = createSignal<Record<string, AutoSwitch | null>>({});
  const [saving, setSaving] = createSignal<Record<string, AutoSwitch>>({});
  const [lastOrders, setLastOrders] = createSignal(loadOrders());
  /** The number of the last save of a server, and of the last one it confirmed. */
  const saves = new Map<string, number>(), saved = new Map<string, number>();
  const asking = new Map<string, Promise<AutoSwitch | null>>();
  const confirm = (id: string, settings: AutoSwitch | null) => {
    setConfirmed((c) => ({ ...c, [id]: settings }));
    const { [id]: was, ...rest } = lastOrders(), order = settings?.order;
    if (was?.join("\n") === order?.join("\n")) return;
    saveOrders(setLastOrders(order ? { ...rest, [id]: order } : rest));
  };
  /** Asks `id` for its settings, once at a time. An answer from before a save is not what counts now. */
  const readSettings = (id: string): Promise<AutoSwitch | null> => {
    const running = asking.get(id);
    if (running) return running;
    const since = saves.get(id);
    const asked: Promise<AutoSwitch | null> = settingsOf(io.api.autoSwitchGet(id))
      .then((s) => { if (!disposed && saves.get(id) === since) confirm(id, s); return s; })
      .finally(() => { if (asking.get(id) === asked) asking.delete(id); });
    asking.set(id, asked);
    return asked;
  };
  /** Shown at once; a refusal, which is the caller's to show, brings back what the server confirmed. Of several saves the last one counts. */
  const saveSettings = async (id: string, next: AutoSwitch) => {
    const mine = (saves.get(id) ?? 0) + 1;
    saves.set(id, mine);
    asking.delete(id);
    setSaving((s) => ({ ...s, [id]: next }));
    try {
      const said = await io.api.autoSwitchSet(id, next);
      if (disposed || mine < (saved.get(id) ?? 0)) return;
      saved.set(id, mine);
      confirm(id, said);
    } finally {
      if (!disposed && saves.get(id) === mine) setSaving(({ [id]: _, ...rest }) => rest);
    }
  };
  /** The server shown while it can be asked: its order is read when it comes on screen and when it is back. */
  const asked = createMemo(() => { const at = target(); return at?.managed ? io.watched().find((x) => sameServer(x.id, at.server))?.id : undefined; });
  createEffect(on(asked, (id) => { if (id !== undefined) readSettings(id).catch(() => { /* the last order known stays; the next round asks again */ }); }));
  const orderOf = (id: string): string[] => saving()[id]?.order ?? (confirmed()[id] === null ? localAutoSwitch().order : lastOrders()[id] ?? []);

  /** `server` is the one whose list `n` is from: a menu may outlive the session it was opened in. */
  const switchTo = async (server: string | null, n: number) => {
    if (state().switching || accountsOf(state().kept, server)?.managed === false) return;
    patch({ switching: { server, number: n }, switchError: null });
    try {
      const list = await io.api.accountsSwitch(server, n);
      if (disposed) return;
      accept(server, list);
      io.onSwitched(server);
    } catch (e) {
      if (!disposed) patch({ switchError: { server, number: n, message: String(e) } });
    } finally {
      if (!disposed) { patch({ switching: null }); void read(); }
    }
  };

  // AUTO-SWITCH runs on each deck-server (ADR 0007). Each is asked for its accounts: a new `switched`
  // decision becomes a notification; a server never configured gets Deck's older local settings once.
  // One too old to switch by itself is switched by Deck, with the local settings.
  const seenSwitch = new Map<string, number>();
  const localSwitchedAt = new Map<string, number>();
  const switchLocally = async (node: Node, { accounts }: AccountList) => {
    if (state().switching || Date.now() - (localSwitchedAt.get(node.id) ?? 0) < LOCAL_AGAIN) return;
    const n = nextAccount(accounts, localAutoSwitch());
    if (n === null) return;
    localSwitchedAt.set(node.id, Date.now());
    const from = accounts.find((a) => a.active), to = accounts.find((a) => a.number === n)!;
    const list = await io.api.accountsSwitch(node.id, n);
    if (disposed) return;
    accept(node.id, list);
    io.onSwitched(node.id);
    io.notify(lexicon.messages.identity.switched, wording.alerts.quotaSwitched(node.name, from ? accountLabel(from) : "—", accountLabel(to)));
  };
  const follow = async (node: Node) => {
    const asked = generation;
    const l = await io.api.accountsList(node.id);
    if (disposed) return;
    const nameOf = (email: string) => { const a = l.accounts.find((x) => x.email.toLowerCase() === email.toLowerCase()); return a ? accountLabel(a) : email; };
    const seen = seenSwitch.get(node.id);
    const text = seen === undefined ? null : switchNotice(node.name, l.switched, seen, nameOf);
    seenSwitch.set(node.id, l.switched?.at_ms ?? 0);
    if (text) {
      io.notify(l.switched?.to ? lexicon.messages.identity.switched : lexicon.messages.quota.depleted, text);
      // Only a read, no answer to a command: whatever began or was accepted since knows better, and one that still runs knows less.
      if (asked === generation) accept(node.id, l);
      io.onSwitched(node.id);
    }
    if (l.managed === false) return;
    const settings = await readSettings(node.id);
    if (disposed) return;
    if (!settings) return switchLocally(node, l);
    const send = migrationFor(node.id, settings);
    if (send) {
      await saveSettings(node.id, send);
      if (disposed) return;
      io.onSettingsSent();
    }
    if (settings.configured === false) markMigrated(node.id);
  };
  const watch = async () => {
    for (const node of io.watched()) {
      if (disposed) return;
      if (!io.watched().some((x) => x.id === node.id)) continue; // it went away meanwhile
      try { await follow(node); } catch { /* away or older, or it cannot read its settings; the next round tries again */ }
    }
  };
  onMount(() => void watch());

  const timers = [setInterval(() => { if (!reading) void read(); }, READ_EVERY), setInterval(() => void watch(), WATCH_EVERY)];
  onCleanup(() => { disposed = true; timers.forEach(clearInterval); });

  /** `x` while the server it is of is the one shown. */
  const ofShown = <T extends { server: string | null }>(x: T | null) => (x && sameServer(x.server, io.server()) ? x : null);
  return {
    /** The accounts of the server shown; none while it was not read yet. */
    list: createMemo(() => accountsOf(state().kept, io.server())),
    /** Why it could not be read. */
    error: createMemo(() => ofShown(state().error)?.message ?? null),
    /** The number that is being switched to; null: none. 0 is one of another server, and none here can start meanwhile. */
    switching: createMemo(() => state().switching && (ofShown(state().switching)?.number ?? 0)),
    switchError: createMemo(() => ofShown(state().switchError)),
    /** The emails of the server shown in the order of AUTO-SWITCH → ORDER. */
    order: createMemo(() => orderOf(io.server() ?? "")),
    /** The settings of a server as they stand now, with what is being saved; undefined: not read yet. */
    settings: (id: string) => saving()[id] ?? confirmed()[id] ?? undefined,
    readSettings, saveSettings,
    refresh: () => void read(),
    /** A finished sign-in brought `server`'s list. */
    signedIn: (server: string | null, list: AccountList) => { accept(server, list); void read(); },
    switchTo,
    /** A refusal is the caller's to show. */
    remove: async (server: string | null, n: number) => accept(server, await io.api.accountsRemove(server, n)),
  };
}
