/**
 * Tells the user what the nodes say is new (docs/adr/0017-node-sync.md), and
 * the nodes that they know. A node repeats an item until it is told so: an
 * item is confirmed only once it was shown (or could not be, three times), or
 * a rule says that it is nobody's business. What vanishes before that (it was answered, or the link broke) is
 * not confirmed, and is new again if it comes back. What was shown is not
 * shown twice, however often its node repeats it.
 */
import type { News, Told } from "./node";

export interface Item { server: string; news: News }
export interface NewsOf { server: string; live: boolean; news: readonly News[] }

export interface TellerIO {
  /** `show`; `drop`: not for the user, by a rule; `wait`: its chat is not in the tree yet. Asked when it is told. */
  verdict: (x: Item) => "show" | "drop" | "wait";
  /** One notification of all of these; `again`: only what failed to be shown before. */
  show: (items: Item[], again: boolean) => Promise<unknown>;
  told: (server: string, items: Told[]) => unknown;
  later?: (work: () => void, ms: number) => unknown;
  now?: () => number;
}

/** What comes together is one notification. Right after a server was linked the others may be about to say what they have, too. */
const SOON_MS = 150, LINKED_MS = 2000, JUST_LINKED_MS = 5000;
/** A chat that is not in the tree of a live server by then is closed. */
const GONE_MS = 30_000;
/** A notification that fails after these too will not come (they are switched off): the requests are in the lists anyway. */
const RETRY_MS = [3000, 10_000];
const MAX_DEALT = 2000;

interface Entry extends Item {
  key: string;
  state: "new" | "showing" | "dealt";
  /** Its node does not say it any more, while it is being shown. */
  gone: boolean;
  tries: number;
  notBefore: number;
  /** Since when its chat is looked for. */
  waits: number | null;
  /** The link it was confirmed over. */
  over: number;
}

export function createNewsTeller(io: TellerIO) {
  const later = io.later ?? setTimeout, now = io.now ?? Date.now;
  const entries = new Map<string, Entry>();
  /** Keys of what the user knows, newest last, whether their nodes say it now or not. */
  const dealt = new Set<string>();
  /** The links that are up: which one it is, and since when. */
  const links = new Map<string, { nth: number; since: number }>();
  let nth = 0;

  let due: { at: number } | null = null;
  /** Looks at them at `at`, or before: never later than was said already. */
  function wake(at: number) {
    if (due && due.at <= at) return;
    const mine = (due = { at });
    later(() => { if (due === mine) { due = null; tell(); } }, Math.max(0, at - now()));
  }

  /** Tells the nodes of what is dealt with; again over a new link, since the one before may have lost it. */
  function confirm() {
    const out = new Map<string, Told[]>();
    for (const e of entries.values()) {
      const link = links.get(e.server);
      if (e.state !== "dealt" || !link || e.over === link.nth) continue;
      e.over = link.nth;
      const { session, what, id, at } = e.news;
      out.set(e.server, [...(out.get(e.server) ?? []), { session, what, id, at }]);
    }
    for (const [server, items] of out) io.told(server, items);
  }
  function deal(e: Entry) {
    e.state = "dealt";
    dealt.delete(e.key); dealt.add(e.key);
    if (dealt.size > MAX_DEALT) dealt.delete(dealt.values().next().value!);
    if (e.gone) entries.delete(e.key);
  }

  function tell() {
    const at = now();
    const list: Entry[] = [];
    for (const e of entries.values()) {
      if (e.state !== "new") continue;
      if (e.notBefore > at) { wake(e.notBefore); continue; }
      const verdict = io.verdict(e);
      if (verdict === "show") { list.push(e); continue; }
      if (verdict === "wait") {
        // (Only a live server's tree says that a chat is not there.)
        if (!links.has(e.server)) { e.waits = null; continue; }
        e.waits ??= at;
        if (at - e.waits < GONE_MS) { wake(e.waits + GONE_MS); continue; }
      }
      deal(e);
    }
    confirm();
    if (!list.length) return;
    const again = list.every((e) => e.tries > 0);
    for (const e of list) e.state = "showing";
    io.show(list.map(({ server, news }) => ({ server, news })), again).then(() => { list.forEach(deal); confirm(); }, (why) => {
      const givenUp: Entry[] = [];
      for (const e of list) {
        if (e.gone) { entries.delete(e.key); continue; }
        const wait = RETRY_MS[e.tries++];
        if (wait === undefined) { givenUp.push(e); continue; }
        e.state = "new";
        e.notBefore = now() + wait;
        wake(e.notBefore);
      }
      if (!givenUp.length) return;
      console.warn(`notifications do not work, ${givenUp.length} not shown: ${String(why)}`);
      givenUp.forEach(deal);
      confirm();
    });
  }

  /** What the connected nodes say now; called whenever that, or the tree, is another. */
  function look(nodes: readonly NewsOf[]) {
    const at = now(), present = new Set<string>();
    const there = new Set(nodes.filter((n) => n.live).map((n) => n.server));
    for (const server of links.keys()) if (!there.has(server)) links.delete(server);
    for (const server of there) if (!links.has(server)) links.set(server, { nth: ++nth, since: at });
    for (const { server, news } of nodes) for (const x of news) {
      const key = JSON.stringify([server, x.session, x.what, x.id]);
      present.add(key);
      const had = entries.get(key);
      if (had) { had.news = x; had.gone = false; if (had.waits !== null && had.state === "new") wake(at + SOON_MS); continue; }
      entries.set(key, { server, news: x, key, state: dealt.has(key) ? "dealt" : "new", gone: false, tries: 0, notBefore: 0, waits: null, over: 0 });
      if (!dealt.has(key)) wake(at + (at - (links.get(server)?.since ?? 0) < JUST_LINKED_MS ? LINKED_MS : SOON_MS));
    }
    for (const [key, e] of entries) if (!present.has(key)) { if (e.state === "showing") e.gone = true; else entries.delete(key); }
    confirm();
  }

  return { look, stop: () => { due = { at: -Infinity }; } };
}
