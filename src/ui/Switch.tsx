/**
 * On / off for a setting that takes effect at once (no SAVE). A native button with
 * `role=switch`; one press calls `onChange` once, with the opposite of `checked`.
 * `label` is its accessible name: the row's words are not tied to it.
 */
export function Switch(p: { checked: boolean; onChange: (next: boolean) => void; label: string; disabled?: boolean }) {
  return <button class="sw" role="switch" aria-checked={p.checked} aria-label={p.label} disabled={p.disabled} onClick={() => p.onChange(!p.checked)} />;
}
