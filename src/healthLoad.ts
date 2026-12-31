/**
 * Asks Deck's Rust side for one node's System Health (`health_view`), every 5 s
 * and only while the screen is open and the window is shown. One question at a
 * time: another node or range ends the one before, and an answer to an old one
 * is nobody's. The last view stays beside an error, with its time: how old it is
 * is told, and it is never taken for a new one.
 * Rust answers at once with what is there and reads on for the last ticket: as
 * long as something is on its way it is asked again sooner, and who leaves ends
 * the reading too.
 */
import type { View } from "./health-rpc";

export interface HealthTransport {
  view: (ask: { server: string; range: number; detail: boolean; ticket: string }) => Promise<unknown>;
  /** Ends the question at once. */
  cancel: (ticket: string) => void;
  /** Asks for a measurement every second, or ends it; until when it runs. */
  detail: (server: string, on: boolean) => Promise<{ until: number | null }>;
}
export const EVERY_MS = 5000;
/** While the node's data are still on their way. */
export const SOON_MS = 1000;
export interface HealthAsk { server: string; range: number }
export interface HealthShown { ask: HealthAsk; view: View; /** By this computer's clock. */ at: number }
let tickets = 0;

export function createHealth(t: HealthTransport, changed: () => void, now: () => number = Date.now) {
  let ask: HealthAsk | null = null;
  let shown: HealthShown | null = null;
  let error: string | null = null;
  /** Of the question that is open; `held`: of the last one, for which Rust may still read. */
  let ticket: string | null = null;
  let held: string | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let visible = true;
  let detail: { server: string; until: number } | null = null;

  const drop = () => { clearTimeout(timer); timer = undefined; ticket = null; if (held !== null) { const old = held; held = null; t.cancel(old); } };
  const until = () => (detail && ask && detail.server === ask.server && detail.until > now() ? detail.until : null);
  const poll = () => {
    clearTimeout(timer);
    if (!ask || !visible) return;
    const mine = `h${++tickets}`, at = ask, began = now();
    ticket = held = mine;
    const next = (every: number) => { ticket = null; timer = setTimeout(poll, Math.max(500, every - (now() - began))); changed(); };
    t.view({ ...at, detail: until() !== null, ticket: mine }).then((v) => {
      if (ticket !== mine) return;
      const view = v as View;
      shown = { ask: at, view, at: now() };
      error = null;
      // `null` ends nothing: the node may not have said yet that it began. The lease ends by itself.
      if (view.detail_until !== null) detail = { server: at.server, until: view.detail_until };
      next(view.cover?.some((c) => c.loading) ? SOON_MS : EVERY_MS);
    }, (e) => {
      if (ticket !== mine) return;
      error = e instanceof Error ? e.message : String(e);
      next(EVERY_MS);
    });
  };

  return {
    shown: () => shown,
    error: () => error,
    /** What is on screen is of another range than the one asked for. */
    stale: () => !!shown && !!ask && shown.ask.range !== ask.range,
    /** Until when the node is measured every second, if it is. */
    detailUntil: until,
    open: (a: HealthAsk) => {
      if (ask && ask.server === a.server && ask.range === a.range) return;
      // Another node's figures are not this one's, not even for a moment.
      if (ask?.server !== a.server) shown = null;
      ask = a; error = null;
      drop(); poll(); changed();
    },
    again: () => { error = null; drop(); poll(); changed(); },
    /** The window was hidden or shown again. */
    show: (is: boolean) => { if (is === visible) return; visible = is; if (is) poll(); else drop(); },
    /** Throws what Deck said when it did not start. */
    setDetail: async (on: boolean) => {
      const server = ask?.server;
      if (server === undefined) return;
      const r = await t.detail(server, on);
      detail = on && r.until !== null ? { server, until: r.until } : null;
      if (ask?.server === server) { drop(); poll(); }
      changed();
    },
    stop: () => { drop(); ask = null; },
  };
}
export type Health = ReturnType<typeof createHealth>;
