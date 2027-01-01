import type { JSX } from "solid-js";

/** What a notice reports: the sign before it (a cross, a triangle, a tick) and the edge say it too, not the colour alone. */
export type NoticeTone = "danger" | "warning" | "success";

/** A result or a problem in a dialog or a card: an error, a consequence to know before acting, a finished job. */
export function Notice(p: { tone: NoticeTone; children: JSX.Element }) {
  return <div class={`ui-notice t-${p.tone}`}><i aria-hidden="true" /><div>{p.children}</div></div>;
}
