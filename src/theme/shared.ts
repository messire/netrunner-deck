/**
 * Values several families start from (TH-08 #25, ZEN-02 #28). A family spreads them into its
 * tokens and overrides what it draws differently; nothing here is read by a screen.
 *
 * - `DECK_TYPE`: Deck's type scale and control metrics as v0.21.1 drew them (Netrunner Dark).
 *   A family with other type changes roles, not numbers in CSS (docs/theming.md › Type and geometry).
 * - `NO_BRUSH`: no brushwork. Masks and strokes are `none`, the role fills read the roles they
 *   always were, and the backdrops sit where Netrunner's pictures sit.
 */
import type { TokenName } from "./contract";

type Part = Partial<Record<TokenName, string>>;

export const DECK_TYPE = {
  "size-text": "14px", "size-text-small": "13px", "size-text-dense": "13.5px", "size-message": "16px", "size-message-reading": "14.5px",
  "size-document": "15px", "size-heading": "14px", "size-heading-large": "15px", "size-title": "16px", "size-name": "14px",
  "size-name-large": "16px", "size-name-medium": "15px", "size-name-small": "13px", "size-label": "12.5px", "size-label-small": "12px",
  "size-label-tiny": "11px", "size-control": "13px", "size-control-compact": "11px", "size-badge": "12px", "size-badge-compact": "10px",
  "size-field": "12.5px", "size-field-large": "15px", "size-field-prompt": "17px", "size-meta": "11.5px", "size-meta-compact": "11px",
  "size-caption": "10.5px", "size-caption-tiny": "10px", "size-micro": "9px", "size-code": "12.5px", "size-code-small": "12px",
  "size-code-large": "14px", "size-code-display": "26px", "size-figure": "13px", "size-figure-large": "14px", "size-glyph": "16px",
  "size-glyph-chrome": "15px", "size-glyph-small": "12.5px", "size-glyph-remove": "14px", "size-glyph-remove-small": "13px",
  "size-md-heading": "1.05em", "size-md-code": ".88em",
  "leading-body": "1.5", "leading-field": "1.4", "leading-message": "1.55", "leading-message-dense": "1.45", "leading-code": "1.5",
  "leading-code-dense": "1.45", "leading-diff": "1.55", "leading-dense": "1.35", "leading-loose": "1.6",
  "control-height": "29px", "control-height-compact": "21px", "control-pad": "13px", "control-pad-compact": "8px",
  "control-gap": "8px", "control-gap-compact": "6px", "mark-height": "21px", "mark-height-compact": "16px",
  "mark-pad": "8px", "mark-pad-compact": "5px", "mark-gap": "8px", "mark-gap-compact": "5px",
} as const satisfies Part;

export const NO_BRUSH = {
  "mask-plate": "none", "mask-plate-selected": "none", "mask-message": "none", "mask-message-rim": "none", "mask-step": "none",
  "mask-step-rim": "none", "mask-control": "none", "mask-mark": "none", "mask-mark-frame": "none", "mask-segment": "none",
  "mask-segment-2": "none", "mask-segment-3": "none",
  "rule-side": "none", "rule-side-width": "0px", "rule-bar": "none", "rule-bar-width": "0px",
  "stroke-heading": "none", "stroke-heading-height": "0px", "stroke-active": "none", "stroke-active-height": "0px", "stroke-active-width": "100%",
  "plate-line": "var(--line-accent)", "plate-fill": "var(--surface-panel)",
  "logo-fill": "var(--accent-brand)", "logo-ink": "var(--text-on-brand)",
  "tab-current-fill": "var(--accent-highlight)", "tab-current-ink": "var(--text-on-highlight)",
  "view-current-fill": "var(--accent-brand)", "view-current-ink": "var(--text-on-brand)",
  "chat-question-line": "var(--chat-question)",
  "brand-mark": "none", "brand-mark-size": "0px", "brand-mark-gap": "0px",
  "backdrop-side-place": "left top/33.334vw auto no-repeat fixed", "backdrop-main-place": "center top/cover no-repeat fixed",
  "backdrop-aside-place": "right top/33.334vw auto no-repeat fixed",
  "backdrop-aside-mist": "none", "backdrop-aside-mist-height": "0px", "motion-blink": "1.2s steps(2,start) infinite",
  // marks (ZEN-FIX): the glyph, clip-path arrows, 1px rules, dashed and solid frames, square marks, overlapping tabs
  "view-glyph": '"▞"', "seal-deck": "none", "seal-loadout": "none", "seal-uplink": "none", "seal-archive": "none", "seal-telemetry": "none",
  "seal-size": "0px", "seal-lift": "0px", "seal-ink": "transparent",
  "arrow-clip": "polygon(2px 0,12px 6px,2px 12px)", "arrow-clip-filter": "polygon(6px 1px,11px 6px,6px 11px,1px 6px)",
  "mask-arrow": "none", "mask-arrow-filter": "none",
  "mask-connector": "none", "connector-height": "1px", "rule-connector": "none", "rule-connector-width": "0px",
  "create-edge": "dashed", "mask-outline": "none", "outline-weight": "0", "plate-weight": "1",
  "create-session-ink": "var(--text-label)", "create-session-fill": "var(--surface-plate-quiet)",
  "create-session-fill-hover": "var(--interactive-hover-bg-soft)", "create-worktree-ink": "var(--entity-worktree)", "create-repo-ink": "var(--entity-repo)",
  "create-account-ink": "var(--text-accent)",
  "status-active-line": "var(--accent-primary)", "status-active-fill": "var(--card-active-fill)", "text-on-status-active": "var(--text-accent)",
  "text-accent-on-tint": "var(--text-accent)", "text-danger-on-tint": "var(--text-danger-control)", "text-success-on-tint": "var(--text-success)",
  "text-warning-on-tint": "var(--text-warning)",
  "mask-state-working": "none", "mask-state-blocked": "none", "mask-state-recent": "none", "mask-state-idle": "none", "mask-state-shell": "none",
  "state-mark-border": "1.5px", "state-ink": "0", "cell-frame-weight": "1", "cell-frame-weight-hover": "1",
  "status-run-idle-label": "var(--status-run-idle-faint)",
  "tree-mark-working": "var(--mask-mark)", "tree-mark-blocked": "var(--mask-mark)", "tree-mark-idle": "var(--mask-mark)",
  "tree-mark-shell": "var(--mask-mark)", "tree-mark-border": "1.5px", "tree-mark-ink": "0",
  "tab-overlap": "-8px", "tab-fill": "transparent", "tab-fill-hover": "transparent", "rule-tab": "none", "rule-tab-width": "0px",
  "dialog-frame": "var(--line-brand)", "dialog-paper": "var(--surface-panel)", "mask-dialog": "none", "dialog-seal": "none",
  "dialog-seal-size": "0px", "scroll-edge": "none",
  // sidebar panels (#37): a red title plate and rule, an open frame of corner strokes and broken sides, a cut corner
  "panel-gap": "14px", "panel-pad-x": "8px", "panel-pad-bottom": "12px", "panel-fill": "var(--surface-card)", "panel-mask": "none",
  "panel-cut": "var(--cut-panel)", "panel-corner": "var(--accent-brand)", "panel-line": "var(--line-frame-muted)",
  "panel-frame": "linear-gradient(var(--panel-corner),var(--panel-corner)) left top/14px 2px no-repeat,linear-gradient(var(--panel-corner),var(--panel-corner)) left top/2px 14px no-repeat,linear-gradient(var(--panel-corner),var(--panel-corner)) right top/14px 2px no-repeat,linear-gradient(var(--panel-corner),var(--panel-corner)) right top/2px 14px no-repeat,linear-gradient(var(--panel-corner),var(--panel-corner)) left bottom/14px 2px no-repeat,linear-gradient(var(--panel-corner),var(--panel-corner)) left bottom/2px 14px no-repeat,linear-gradient(var(--panel-corner),var(--panel-corner)) right var(--panel-cut) bottom 0/14px 2px no-repeat,linear-gradient(var(--panel-corner),var(--panel-corner)) right 0 bottom var(--panel-cut)/2px 14px no-repeat,linear-gradient(to top left,transparent calc(50% - 1.2px),var(--panel-corner) calc(50% - 1.2px) calc(50% + 1.2px),transparent calc(50% + 1.2px)) right bottom/var(--panel-cut) var(--panel-cut) no-repeat,linear-gradient(transparent 24px,var(--panel-line) 24px 38%,transparent 38% 46%,var(--panel-line) 46% calc(100% - 24px),transparent calc(100% - 24px)) left top/1px 100% no-repeat,linear-gradient(transparent 24px,var(--panel-line) 24px 52%,transparent 52% 60%,var(--panel-line) 60% calc(100% - var(--panel-cut) - 24px),transparent calc(100% - var(--panel-cut) - 24px)) right top/1px 100% no-repeat,linear-gradient(90deg,transparent 24px,var(--panel-line) 24px 30%,transparent 30% 36%,var(--panel-line) 36% calc(100% - var(--panel-cut) - 24px),transparent calc(100% - var(--panel-cut) - 24px)) left bottom/100% 1px no-repeat",
  "panel-head-line": "transparent", "panel-head-fill": "transparent", "panel-head-pad": "0px",
  "panel-title-fill": "var(--accent-brand)", "panel-title-ink": "var(--text-on-brand)", "panel-title-slant": "var(--slant-plate)",
  "panel-title-pad": "12px", "panel-rule": "var(--line-frame)",
  // Path of the Ronin (#54): no brush under the title, no seals; the title in the display type at its size
  "panel-title-mask": "none", "panel-title-grow": "0", "panel-title-tail": "0px", "panel-title-font": "var(--font-display)",
  "panel-title-size": "var(--size-heading)", "panel-title-weight": "var(--weight-display)", "panel-seal-runs": "none", "panel-seal-identities": "none", "panel-seal-map": "none", "panel-seal-size": "0px", "card-active-frame": "var(--accent-primary)", "create-side-weight": ".35",
  // KeyButton (#38): a thin accent contour with the control's cuts, a solid accent key cap
  "key-height": "28px", "key-cut": "6px", "key-line": "var(--accent-primary)", "key-fill": "var(--surface-field)",
  "key-fill-hover": "color-mix(in srgb,var(--key-line) 16%,var(--key-fill))", "key-fill-pressed": "color-mix(in srgb,var(--key-line) 32%,var(--key-fill))",
  "key-label": "var(--text-accent)", "key-cap-fill": "var(--accent-primary)", "key-cap-ink": "var(--text-on-solid)",
  "key-cap-cut": "3px", "key-cap-mask": "none", "key-cap-tilt": "0deg", "key-mask": "var(--mask-control) 0 0/100% 100% no-repeat",
  // the chat's field (#55) has no frame of its own; no quota ring (#56)
  "composer-field": "none", "quota-enso": "none", "quota-enso-size": "0px", "quota-enso-track": "transparent",
} as const satisfies Part;
