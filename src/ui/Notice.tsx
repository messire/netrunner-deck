import type { JSX } from "solid-js";

/**
 * What a notice reports. Netrunner Dark draws `danger` as a red line of text, `warning`
 * and `success` as framed boxes.
 */
export type NoticeTone = "danger" | "warning" | "success";

/** A result or a problem in a dialog or card: an error, a consequence to know before acting, a finished job. */
export function Notice(p: { tone: NoticeTone; children: JSX.Element }) {
  return <>{p.tone === "danger" ? <div class="repo-error"><span>{p.children}</span></div> : <div class={p.tone === "warning" ? "xfer-warn" : "xfer-done"}>{p.children}</div>}</>;
}
