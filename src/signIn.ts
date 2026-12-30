/** The node itself said no, in its own words; anything else is a lost contact, and what runs there runs on. */
export const nodeRefused = (e: unknown) => /\bthe server refused\b/.test(String(e));

/**
 * Follows a sign-in on a node until it ends. Its job lives there: without contact it is asked about again, and never
 * started a second time. Throws only when it failed, ran out, or the node refuses to tell of it.
 * Of its answer only the `state` matters here; any that is not an end goes on.
 */
export async function followSignIn<S extends { state: string }>(first: S, p: { status: () => Promise<S>; alive: () => boolean; onAt: (s: S) => void; /** `null`: in contact again. */ onLost: (why: unknown | null) => void; wait: () => Promise<void>; ended: (s: S) => string }): Promise<"done" | "closed"> {
  for (let s = first; ;) {
    p.onAt(s);
    if (s.state === "done") return "done";
    if (s.state === "failed" || s.state === "expired") throw new Error(p.ended(s));
    for (;;) {
      await p.wait();
      if (!p.alive()) return "closed";
      try { s = await p.status(); } catch (e) { if (nodeRefused(e)) throw e; if (!p.alive()) return "closed"; p.onLost(e); continue; }
      if (!p.alive()) return "closed";
      p.onLost(null);
      break;
    }
  }
}
