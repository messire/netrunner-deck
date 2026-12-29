import { createEffect, createMemo, createSignal, on, onCleanup } from "solid-js";
import { api } from "./api";
import { dataOf, refused, type Part } from "./orch";

/** One method on one node, by its name after `deck.`. */
export const orch = <T>(node: string, method: string, params: Record<string, unknown> = {}) => api.machine<T>(node, `deck.${method}`, params);

/**
 * Asks when `key` changes, when told to, and `every` so many ms. An answer to an older question counts for nothing;
 * `null`: there is nothing to ask. The same answer again changes nothing on the screen.
 */
export function createPart<T>(key: () => string | null, ask: () => Promise<T>, every?: number) {
  const [part, setPart] = createSignal<Part<T>>({ is: "asking" }, { equals: (a, b) => JSON.stringify(a) === JSON.stringify(b) });
  let round = 0;
  const again = async () => {
    if (key() === null) return;
    const mine = ++round;
    try { const data = await ask(); if (mine === round) setPart({ is: "here", data }); } catch (e) { if (mine === round) setPart((had) => refused(had, e)); }
  };
  const asked = createMemo(key);
  createEffect(on(asked, () => { round++; setPart({ is: "asking" }); void again(); }));
  const timer = every ? setInterval(() => { if (part().is !== "absent") void again(); }, every) : undefined;
  onCleanup(() => { round++; clearInterval(timer); });
  /** An answer that says the same as the question would: of a change just made. */
  const put = (data: T) => { round++; setPart({ is: "here", data }); };
  return { part, data: () => dataOf(part()), again, put };
}
