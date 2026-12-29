import { quotaTier } from "./QuotaBar";

export interface QuotaEnsoProps {
  /** The same figure as the bar it stands for: 0..100, or null when there is none (not 0 %). */
  pct: number | null;
  /** The window it shows (5H): written under the figure, so the ring names its bar. */
  label: string;
}

/**
 * The quota ring (#56): an open brush ring beside an identity's bars, its arc growing clockwise
 * from the top in the bar's colours. Decoration: the bar beside it carries the figure for
 * assistive tech, so the ring is hidden from it. A theme without a ring (`quota-enso-size` 0)
 * shows nothing; a narrow panel hides it (styles.css).
 */
export function QuotaEnso(p: QuotaEnsoProps) {
  const pct = () => (p.pct == null ? null : Math.max(0, Math.min(100, Math.round(p.pct))));
  return (
    <span class={`ui-enso ${pct() == null ? "is-none" : quotaTier(pct()!)}${pct() === 100 ? " is-full" : ""}`} aria-hidden="true" style={{ "--pct": String(pct() ?? 0) }}>
      <b class="ui-enso-n">{pct() ?? "—"}<small>{pct() == null ? "" : "%"}</small></b>
      <span class="ui-enso-w">{p.label}</span>
    </span>
  );
}
