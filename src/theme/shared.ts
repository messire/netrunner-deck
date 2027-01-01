/**
 * Values several families start from (TH-08 #25, ZEN-02 #28). A family spreads them into its
 * tokens and overrides what it draws differently; nothing here is read by a screen.
 *
 * - `DECK_TYPE`: Deck's type scale and control metrics (Netrunner Dark's; densities of #233).
 *   A family with other type changes roles, not numbers in CSS (docs/theming.md › Type and geometry).
 * - `PLAIN_CARD`: a bot is a row like any other, not a card (#252).
 * - `NO_BRUSH`: no brushwork. Masks and strokes are `none`, the role fills read the roles they
 *   always were, and the backdrops sit where Netrunner's pictures sit.
 */
import type { TokenName } from "./contract";

type Part = Partial<Record<TokenName, string>>;

export const DECK_TYPE = {
  "size-text": "14px", "size-text-small": "13px", "size-text-dense": "13.5px", "size-message": "16px", "size-message-reading": "14.5px",
  "size-document": "15px", "size-heading": "14px", "size-heading-large": "14px", "size-title": "15px", "size-name": "13px",
  "size-name-large": "14px", "size-name-medium": "14px", "size-name-small": "13px", "size-label": "12px", "size-label-small": "12px",
  "size-label-tiny": "11px", "size-control": "12px", "size-control-compact": "11px", "size-badge": "11px", "size-badge-compact": "10px",
  "size-field": "12px", "size-field-large": "15px", "size-meta": "11.5px", "size-meta-compact": "11px",
  "size-caption": "10.5px", "size-caption-tiny": "10px", "size-micro": "9px", "size-code": "12.5px", "size-code-small": "12px",
  "size-code-large": "13px", "size-code-display": "20px", "size-figure": "13px", "size-figure-large": "13px", "size-glyph": "16px",
  "size-glyph-chrome": "15px", "size-glyph-small": "12.5px", "size-glyph-remove": "14px", "size-glyph-remove-small": "13px",
  "size-md-heading": "1.05em", "size-md-code": ".88em",
  "leading-body": "1.5", "leading-field": "1.4", "leading-message": "1.55", "leading-message-dense": "1.45", "leading-code": "1.5",
  "leading-code-dense": "1.45", "leading-diff": "1.55", "leading-dense": "1.35", "leading-loose": "1.6",
  "control-height": "26px", "control-height-compact": "22px", "control-pad": "10px", "control-pad-compact": "7px",
  "control-gap": "6px", "control-gap-compact": "4px", "mark-height": "18px", "mark-height-compact": "16px",
  "mark-pad": "6px", "mark-pad-compact": "4px", "mark-gap": "6px", "mark-gap-compact": "4px",
} as const satisfies Part;

/** The page's measures (#233): the same in every family, unless it says otherwise. */
export const DECK_PAGE = {
  "bar-title": "38px", "bar-tabs": "30px", "bar-keys": "26px", "row-tree": "28px", "row-tree-gap": "2px", "row-table": "28px", "row-menu": "26px",
  "space-1": "4px", "space-2": "8px", "space-3": "12px", "space-4": "16px",
} as const satisfies Part;

export const NO_BRUSH = {
  "mask-message-rim": "none", "mask-mark": "none", "mask-mark-frame": "none", "mask-segment": "none",
  "mask-segment-2": "none", "mask-segment-3": "none",
  "rule-side": "none", "rule-side-width": "0px", "rule-bar": "none", "rule-bar-width": "0px", "field-rule": "none",
  "stroke-heading": "none", "stroke-heading-height": "0px", "stroke-active": "none", "stroke-active-height": "0px", "stroke-active-width": "100%",
  "tab-current-fill": "var(--accent-highlight)", "tab-current-ink": "var(--text-on-highlight)",
  "view-current-fill": "var(--accent-brand)", "view-current-ink": "var(--text-on-brand)", "dock-current-fill": "var(--accent-brand)", "dock-current-ink": "var(--text-on-brand)",
  "chat-question-line": "var(--chat-question)",
  "backdrop-side-place": "left top/33.334vw auto no-repeat fixed", "backdrop-main-place": "center top/cover no-repeat fixed",
  "backdrop-aside-place": "right top/33.334vw auto no-repeat fixed",
  "backdrop-aside-mist": "none", "backdrop-aside-mist-height": "0px", "motion-blink": "1.2s steps(2,start) infinite",
  // marks (ZEN-FIX): the glyph, clip-path arrows, 1px rules, dashed and solid frames, square marks, overlapping tabs
  "seal-ink": "transparent",
  "text-accent-on-tint": "var(--text-accent)", "text-danger-on-tint": "var(--text-danger-control)", "text-success-on-tint": "var(--text-success)",
  "text-warning-on-tint": "var(--text-warning)",
  "run-mark-working": "var(--status-run-working)", "run-mark-idle": "var(--status-run-idle-soft)",
  "cell-frame-weight": "1", "cell-frame-weight-hover": "1", "cell-ring": "100%", "cell-ring-cut": "var(--cut-state)",
  "status-run-idle-label": "var(--status-run-idle-soft)", "status-run-blocked-label": "var(--status-run-blocked-emphasis)",
  "tab-overlap": "-8px", "tab-fill": "transparent", "tab-fill-hover": "transparent", "rule-tab": "none", "rule-tab-width": "0px",
  "dialog-frame": "var(--line-brand)", "dialog-band": "0px", "dialog-paper": "var(--surface-panel)", "mask-dialog": "none", "dialog-seal": "none",
  "dialog-seal-size": "0px", "scroll-edge": "none",
  "dialog-tone": "var(--accent-primary)", "dialog-edge": "var(--dialog-tone)", "dialog-frame-tone": "0%", "dialog-rule": "linear-gradient(var(--line-divider),var(--line-divider)) center bottom/100% 1px no-repeat",
  "dialog-head-fill": "transparent", "dialog-foot-fill": "transparent", "dialog-foot-line": "transparent",
  // regions (#233): no seals and no brush under a title; the title in the display type at its size
  "panel-mask": "none", "panel-head-height": "26px", "panel-title-mask": "none", "panel-title-tail-mask": "none", "panel-title-grow": "0", "panel-title-tail": "0px",
  "panel-title-font": "var(--font-display)", "panel-title-size": "var(--size-heading)", "panel-title-weight": "var(--weight-display)",
  "panel-seal-runs": "none", "panel-seal-identities": "none", "panel-seal-map": "none", "panel-seal-size": "0px",
  // KeyButton (#38): a thin accent contour with the control's cuts, a solid accent key cap
  "key-height": "26px", "key-cut": "var(--cut-control)", "key-line": "var(--accent-primary)", "key-fill": "var(--surface-field)",
  "key-fill-hover": "color-mix(in srgb,var(--key-line) 16%,var(--key-fill))", "key-fill-pressed": "color-mix(in srgb,var(--key-line) 32%,var(--key-fill))",
  "key-label": "var(--text-accent)", "key-cap-fill": "var(--accent-primary)", "key-cap-ink": "var(--text-on-solid)",
  "key-cap-cut": "3px", "key-cap-mask": "none", "key-cap-tilt": "0deg", "key-mask": "none",
  // the chat's field (#55) has no frame of its own; no quota ring (#56)
  "composer-field": "none", "quota-enso": "none", "quota-enso-size": "0px", "quota-enso-track": "transparent",
} as const satisfies Part;

/** A bot where the family has no cards (#252): a plain row, the state's sign alone, no picture of its kind. */
export const PLAIN_CARD = {
  "card-fill": "var(--row-fill)", "card-line": "var(--row-line)", "card-cut": "var(--cut-row)", "card-pad": "3px", "card-gap": "var(--row-tree-gap)",
  "card-mark": "16px", "card-mark-rows": "auto", "card-kind": "none", "card-kind-fill": "transparent", "card-kind-line": "transparent", "card-kind-ink": "var(--text-muted)",
} as const satisfies Part;
