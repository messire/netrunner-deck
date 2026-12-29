/**
 * The theme contract (ADR 0010, docs/theming.md).
 *
 * A theme *family* (Netrunner, …) gives the style: shapes, type, effects,
 * decoration. Each family has up to two *variants*, one per colour mode. A
 * variant is complete or it is not offered: every token in TOKENS has a value,
 * and every effect has a yes/no.
 *
 * Layers:
 *   palette  — the variant's own raw values (`--p-*`), private to it;
 *   tokens   — the semantic and component roles every screen uses (`--<name>`);
 *   CSS      — shared components read tokens only (src/ui/*.css, src/styles.css).
 *
 * TS (xterm, canvas, native window) reads the same resolved values through
 * src/theme/engine.ts, so there is one source for CSS and JS.
 */

import type { QuickhackArt } from "./quickhackIcons";

/**
 * What a token's value is; validation and the JS adapters go by it. `paint` is a
 * fill that may be a colour or a gradient (a flat theme gives a plain colour).
 */
export type TokenKind = "color" | "paint" | "length" | "font" | "shadow" | "image" | "number" | "keyword" | "any";

/**
 * Every token a variant must define, by group, with its kind. A name is a
 * role, not a value: two roles that look the same today are still two names.
 * Values are CSS values; they may use `var(--p-…)` of the variant's palette
 * and `var(--…)` of another token (no fallbacks, no cycles).
 */
export const TOKEN_GROUPS = {
  surface: {
    "surface-app": "color", "surface-panel": "color", "surface-field": "color", "surface-field-translucent": "color", "surface-control": "color",
    "surface-chrome": "color", "surface-tabstrip": "color", "surface-side-panel": "color", "surface-terminal": "color", "surface-plate": "color",
    "surface-plate-soft": "color", "surface-plate-firm": "color", "surface-plate-quiet": "color", "surface-card": "color", "surface-inset": "color",
    "surface-code": "color", "surface-code-detail": "color", "surface-well": "color", "surface-well-strong": "color", "surface-media": "color",
    "surface-name-tab": "color", "surface-banner-danger": "color", "surface-badge": "color", "surface-tint": "color", "surface-on-selected": "color"
  },
  overlay: {
    "overlay-scrim": "color", "overlay-scrim-soft": "color", "overlay-scrim-strong": "color", "overlay-drop": "color", "overlay-wash-side": "color",
    "overlay-wash-main": "color", "overlay-wash-header": "color", "backdrop-dot": "color"
  },
  text: {
    "text-default": "color", "text-muted": "color", "text-dim": "color", "text-accent": "color", "text-label": "color", "text-heading": "color",
    "text-figure": "color", "text-highlight": "color", "text-on-highlight": "color", "text-on-brand": "color", "text-on-brand-accent": "color", "text-on-danger": "color",
    "text-on-selected": "color", "text-on-selected-muted": "color", "text-on-solid": "color", "text-on-attention": "color", "text-on-hover-solid": "color", "text-danger": "color",
    "text-danger-control": "color", "text-warning": "color", "text-success": "color", "text-link": "color", "text-link-hover": "color",
    "text-code-output": "color", "text-inactive-card": "color", "text-placeholder": "color"
  },
  line: {
    "line-default": "color", "line-subtle": "color", "line-field": "color", "line-accent": "color", "line-quiet": "color", "line-brand": "color",
    "line-highlight": "color", "line-muted": "color", "line-frame": "color", "line-frame-hover": "color", "line-frame-muted": "color",
    "line-selected": "color", "line-connector": "color"
  },
  accent: {
    "accent-primary": "color", "accent-brand": "color", "accent-highlight": "color", "danger": "color", "danger-bg": "color", "warning": "color",
    "warning-bg": "color", "success": "color", "info": "color", "attention": "color"
  },
  interactive: {
    "interactive-hover-bg": "color", "interactive-hover-bg-soft": "color", "interactive-hover-bg-faint": "color", "interactive-hover-chrome": "color",
    "interactive-hover-solid": "color", "interactive-hover-mix": "color", "interactive-press-mix": "color", "interactive-selected": "color",
    "interactive-checked": "color", "focus-ring": "color", "focus-field": "color", "focus-field-attention": "color", "selected-marker": "color",
    "checked-on": "color", "checked-off": "color", "check-accent": "color", "invalid": "color", "selection-text-bg": "color",
    "scrollbar-thumb": "color", "scrollbar-thumb-hover": "color", "opacity-disabled": "number"
  },
  status: {
    "status-run-working": "color", "status-run-working-soft": "color", "status-run-blocked": "color", "status-run-blocked-emphasis": "color",
    "status-run-idle": "color", "status-run-idle-faint": "color", "status-run-idle-soft": "color", "status-run-recent": "color",
    "status-run-shell": "color", "status-daemon-running": "color", "status-daemon-done": "color", "status-daemon-failed": "color",
    "status-daemon-stopped": "color", "status-daemon-default": "color", "status-link-online": "color", "status-link-connecting": "color",
    "status-link-degraded": "color", "status-link-offline": "color", "status-link-off": "color", "status-link-new": "color",
    "status-quota-q0": "color", "status-quota-q1": "color", "status-quota-q2": "color", "status-quota-q3": "color", "quota-segment-off": "color",
    "status-sync-conflict": "color", "status-sync-here": "color", "status-sync-there": "color", "status-sync-new": "color",
    "status-sync-deleted": "color", "status-sync-same": "color", "status-sync-summary": "color", "status-step-default": "color",
    "status-step-ok": "color", "status-step-running": "color", "status-step-error": "color", "status-update-default": "color",
    "status-update-pending": "color", "status-update-restored": "color", "status-update-failed": "color", "status-git-behind": "color",
    "status-git-ahead": "color", "status-archive-active": "color", "status-archive-restored": "color", "status-archive-failed": "color",
    "status-archive-pending": "color", "status-file-uploading": "color", "status-file-error": "color"
  },
  entity: {
    "entity-repo": "color", "entity-worktree": "color", "entity-session": "color", "entity-pane": "color", "entity-shell": "color",
    "entity-personal": "color", "entity-agent": "color", "entity-user": "color", "entity-branch": "color", "entity-skill": "color",
    "entity-command": "color"
  },
  typography: {
    "font-display": "font", "font-text": "font", "font-mono": "font", "font-fault": "font", "weight-display": "number", "case-display": "keyword",
    "weight-medium": "number", "weight-strong": "number", "weight-control": "number", "weight-heavy": "number", "weight-extra": "number",
    "weight-black": "number", "tracking-fine": "length", "tracking-meta": "length", "tracking-control": "length", "tracking-label": "length",
    "tracking-heading": "length", "tracking-display": "length", "tracking-wide": "length"
  },
  geometry: {
    "border-hairline": "length", "border-marker": "length", "border-bar": "length", "radius-inline": "length", "radius-block": "length",
    "radius-tile": "length", "radius-media": "length"
  },
  elevation: {
    "shadow-menu": "shadow", "shadow-menu-wide": "shadow", "shadow-palette": "shadow", "shadow-window": "shadow", "shadow-dialog": "shadow",
    "shadow-popover": "shadow", "shadow-dropdown": "shadow", "shadow-badge": "shadow", "glow-accent": "color", "glow-accent-soft": "color",
    "glow-media": "color", "glow-attention": "color", "glow-brand": "color"
  },
  tree: {
    "tree-row-line": "color", "tree-repo-line": "color", "tree-repo-bracket": "color", "tree-server-fill": "color", "tree-server-line": "color",
    "tree-session-fill-hover-flat": "color", "card-active-fill": "color", "card-number-line-inactive": "color", "tree-row-fill-hover": "paint",
    "tree-fill-selected": "paint", "tree-session-fill-hover": "paint", "tree-session-fill-selected": "paint", "tree-worktree-fill": "paint",
    "tree-worktree-fill-hover": "paint"
  },
  create: {
    "create-session-line": "color", "create-session-glow": "color", "create-worktree-line": "color", "create-worktree-line-hover": "color",
    "create-worktree-fill": "color", "create-worktree-fill-hover": "color", "create-worktree-glow": "color", "create-repo-line": "color",
    "create-repo-fill": "color", "create-repo-fill-hover": "color", "create-repo-glow-soft": "color", "create-account-line": "color",
    "create-account-fill": "color", "create-account-fill-hover": "color", "create-account-glow": "color", "create-account-glow-soft": "color"
  },
  panels: {
    "command-card-line": "color", "command-card-line-personal": "color", "command-card-fill-hover": "paint", "section-fill-hover": "color",
    "drop-target-fill": "color", "progress-track": "color", "tag-fill": "color", "tag-line": "color", "tag-count": "color"
  },
  chat: {
    "chat-agent-rim": "color", "chat-agent-fill": "color", "chat-user-rim": "color", "chat-user-fill": "color", "chat-tool-rim": "color",
    "chat-tool-fill": "color", "chat-compact-fill": "color", "chat-question": "color", "chat-question-bg": "color",
    "chat-question-bg-hover": "color", "chat-blocked-bg": "color", "chat-prompt": "color", "chat-thumb-line": "color", "chat-chip-line": "color",
    "chat-badge-line": "color", "code-inline-bg": "color", "code-inline-line": "color", "composer-code-mark": "color", "composer-field": "any",
    "composer-code-ring": "color", "diff-add-text": "color", "diff-add-bg": "color", "diff-del-text": "color", "diff-del-bg": "color",
    "xterm-bubble-agent-fill": "color", "xterm-bubble-user-fill": "color"
  },
  /**
   * The terminal (xterm, src/theme/terminal.ts): its ground and ink, caret,
   * selection, the 16 ANSI colours raw CLI output asks for by number, the tint
   * Deck gives dialogue text it frames, the IME composition box, its font and the
   * contrast floor xterm keeps between any glyph and its cell (1 = off).
   */
  terminal: {
    "term-background": "color", "term-foreground": "color", "term-cursor": "color", "term-cursor-accent": "color", "term-selection": "color",
    "term-black": "color", "term-red": "color", "term-green": "color", "term-yellow": "color", "term-blue": "color", "term-magenta": "color",
    "term-cyan": "color", "term-white": "color", "term-bright-black": "color", "term-bright-red": "color", "term-bright-green": "color",
    "term-bright-yellow": "color", "term-bright-blue": "color", "term-bright-magenta": "color", "term-bright-cyan": "color",
    "term-bright-white": "color", "term-dialogue-user": "color", "term-dialogue-agent": "color", "term-composition-bg": "color",
    "term-composition-fg": "color", "term-font": "font", "term-min-contrast": "number"
  },
  effects: {
    "fx-channel-a": "color", "fx-channel-b": "color", "fx-slice-title": "color", "fx-slice-a": "color", "fx-slice-b": "color",
    "fx-slice-c": "color", "fx-flash": "color", "fx-void": "color", "fx-scan-light": "color", "fx-scan-accent": "color",
    "fx-scan-accent-soft": "color", "fx-reveal-sweep": "paint", "fx-title-fringe": "shadow", "fx-title-fringe-hot": "shadow",
    "fx-slice-fringe": "shadow", "fx-scanlines": "image", "fx-scanlines-hot": "image", "fx-badge-glow": "color"
  },
  /**
   * Chamfers and slants (TH-03 #19): how far a corner is cut, or a slanted edge leans, by
   * purpose. Each clip-path reads its cut, and each diagonal edge drawn with a gradient
   * scales with it, so `0px` gives a plain rectangle with no diagonal anywhere.
   */
  shape: {
    "cut-control": "length", "cut-control-small": "length", "cut-mark": "length", "cut-chip": "length", "cut-state": "length",
    "cut-state-mark": "length", "cut-step": "length", "cut-row": "length", "cut-plate": "length", "cut-card": "length",
    "cut-menu-wide": "length", "cut-panel": "length", "cut-window": "length", "slant-tab": "length", "slant-plate": "length",
    "slant-name": "length", "slant-branch": "length", "slant-segment": "length", "slant-row-tab": "length"
  },
  /**
   * Decorative layers and pictures (TH-03 #19): backdrops, the backdrop pattern, frame
   * ornaments, the working glyph. `none` / `0px` leaves the layer out; nothing here carries
   * text or state.
   */
  decoration: {
    "backdrop-pattern": "image", "backdrop-side": "image", "backdrop-main": "image", "backdrop-aside": "image",
    "glyph-working": "image", "frame-corner": "length", "frame-bracket": "length", "frame-dash": "length"
  },
  /**
   * Type sizes and line heights by role (TH-08 #25). A role is what the text is (a session
   * name, metadata, a control label), not its number: roles that share a size today are still
   * two names, so a family can set them apart. Sizes are lengths (`px`, or `em` for text inside
   * running text), leadings unitless numbers. Line heights that fit text into a fixed box
   * (`20px`, `1`, `normal`) stay in CSS (docs/theming.md › Type and geometry).
   */
  type: {
    "size-text": "length", "size-text-small": "length", "size-text-dense": "length", "size-message": "length",
    "size-message-reading": "length", "size-document": "length", "size-heading": "length", "size-heading-large": "length",
    "size-title": "length", "size-name": "length", "size-name-large": "length", "size-name-medium": "length", "size-name-small": "length",
    "size-label": "length", "size-label-small": "length", "size-label-tiny": "length", "size-control": "length",
    "size-control-compact": "length", "size-badge": "length", "size-badge-compact": "length", "size-field": "length",
    "size-field-large": "length", "size-field-prompt": "length", "size-meta": "length", "size-meta-compact": "length",
    "size-caption": "length", "size-caption-tiny": "length", "size-micro": "length", "size-code": "length", "size-code-small": "length",
    "size-code-large": "length", "size-code-display": "length", "size-figure": "length", "size-figure-large": "length",
    "size-glyph": "length", "size-glyph-chrome": "length", "size-glyph-small": "length", "size-glyph-remove": "length",
    "size-glyph-remove-small": "length", "size-md-heading": "length", "size-md-code": "length",
    "leading-body": "number", "leading-field": "number", "leading-message": "number", "leading-message-dense": "number",
    "leading-code": "number", "leading-code-dense": "number", "leading-diff": "number", "leading-dense": "number", "leading-loose": "number"
  },
  /**
   * Metrics of the shared controls (TH-08 #25): Button / IconButton and Tag / Badge, regular
   * and compact. A square IconButton is as wide as it is high.
   */
  control: {
    "control-height": "length", "control-height-compact": "length", "control-pad": "length", "control-pad-compact": "length",
    "control-gap": "length", "control-gap-compact": "length", "mark-height": "length", "mark-height-compact": "length",
    "mark-pad": "length", "mark-pad-compact": "length", "mark-gap": "length", "mark-gap-compact": "length"
  },
  /**
   * Brush and ink (ZEN-02 #28), for families whose lines and fills are painted rather than
   * drawn: alpha masks laid over the existing decorative layers (a plate, a message, a control,
   * a state mark, a QuotaBar segment), strokes that replace straight rules (`border-image`),
   * underlines under headings and the active tab, the brand mark and where each backdrop sits.
   * `none` / `0px` leaves the shape as its clip-path and border draw it, so a family without
   * brushwork looks exactly as before. A mask never covers text, a focus ring or a hit area:
   * it is set on layers that carry none (pseudo-elements and empty marks).
   */
  brush: {
    "mask-plate": "image", "mask-plate-selected": "any", "mask-message": "any", "mask-message-rim": "any", "mask-step": "any",
    "mask-step-rim": "any", "mask-control": "image", "mask-mark": "image", "mask-mark-frame": "image", "mask-segment": "image",
    "mask-segment-2": "image", "mask-segment-3": "image",
    "rule-side": "image", "rule-side-width": "length", "rule-bar": "image", "rule-bar-width": "length",
    "stroke-heading": "image", "stroke-heading-height": "length", "stroke-active": "image", "stroke-active-height": "length", "stroke-active-width": "length",
    "plate-line": "color", "plate-fill": "color", "logo-fill": "paint", "logo-ink": "color", "tab-current-fill": "paint",
    "tab-current-ink": "color", "view-current-fill": "paint", "view-current-ink": "color", "chat-question-line": "color",
    "brand-mark": "image", "brand-mark-size": "length", "brand-mark-gap": "length",
    "backdrop-side-place": "any", "backdrop-main-place": "any", "backdrop-aside-place": "any",
    "backdrop-aside-mist": "image", "backdrop-aside-mist-height": "length", "motion-blink": "any"
  },
  /**
   * Marks and outlines (ZEN-FIX #31-#36). Each slot keeps a family without brushwork exactly as
   * it was (a glyph in the text, a clip-path arrow, a 1px rule, a dashed or solid frame, a square
   * state mark, overlapping tabs, a framed dialog) and lets another family paint the same element:
   *
   * - views: `view-glyph` is the text sign before a view's name (CSS `content`, a quoted string);
   *   `seal-<view>` a picture drawn in `seal-ink` in its place, `seal-size` wide, raised by `seal-lift`;
   * - fold arrows: `arrow-clip*` the shape a plain family cuts, `mask-arrow*` the stroke another paints;
   * - tree: `mask-connector` / `connector-height` the worktree rule and button lines, `rule-connector`
   *   the worktree's vertical guide (`border-image`); `create-edge` the border style of the dashed
   *   create frames, `plate-weight` / `outline-weight` how much of the drawn frames and of the open
   *   brush outline (`mask-outline`) the create buttons show (1 and 0 keep the frames);
   * - inks: `create-*-ink` the label of each create button, `text-on-status-active` on the account's
   *   ACTIVE mark (`status-active-line` round `status-active-fill`);
   * - session map: `mask-state-*` a shape per state, `state-mark-border` the square's contour,
   *   `state-ink` how much of the state colour fills the shape, `cell-frame-weight*` the cell's frame
   *   at rest and on hover, `status-run-idle-label` the idle label's ink;
 * - session tree (#40): `tree-mark-*` the mask of the state mark beside a session row, per state,
 *   `tree-mark-border` its contour, `tree-mark-ink` how much of the state colour fills it (a family
 *   with shapes per state gives the session map's shapes here, so the tree matches the legend);
   * - tabs: `tab-overlap` (negative: slanted tabs lie over each other), `tab-fill*`, `rule-tab`
   *   the stroke between two tabs;
   * - dialogs: `dialog-frame`, `dialog-paper`, `mask-dialog` (whole mask value), `dialog-seal`,
   *   `scroll-edge` the shadow along a scroll's moving edges (the `scroll` effect).
   */
  mark: {
    "view-glyph": "any", "seal-deck": "image", "seal-loadout": "image", "seal-uplink": "image", "seal-archive": "image", "seal-telemetry": "image",
    "seal-size": "length", "seal-lift": "length", "seal-ink": "color",
    "arrow-clip": "any", "arrow-clip-filter": "any", "mask-arrow": "image", "mask-arrow-filter": "image",
    "mask-connector": "image", "connector-height": "length", "rule-connector": "image", "rule-connector-width": "length",
    "create-edge": "keyword", "mask-outline": "image", "outline-weight": "number", "plate-weight": "number",
    "create-session-ink": "color", "create-session-fill": "color", "create-session-fill-hover": "color", "create-worktree-ink": "color", "create-repo-ink": "color", "create-account-ink": "color",
    "status-active-line": "color", "status-active-fill": "color", "text-on-status-active": "color",
    "text-accent-on-tint": "color", "text-danger-on-tint": "color", "text-success-on-tint": "color", "text-warning-on-tint": "color",
    "mask-state-working": "image", "mask-state-blocked": "image", "mask-state-recent": "image", "mask-state-idle": "image",
    "mask-state-shell": "image", "state-mark-border": "length", "state-ink": "number", "cell-frame-weight": "number",
    "cell-frame-weight-hover": "number", "status-run-idle-label": "color",
    "tree-mark-working": "image", "tree-mark-blocked": "image", "tree-mark-idle": "image", "tree-mark-shell": "image",
    "tree-mark-border": "length", "tree-mark-ink": "number",
    "tab-overlap": "length", "tab-fill": "color", "tab-fill-hover": "color", "rule-tab": "image", "rule-tab-width": "length",
    "dialog-frame": "color", "dialog-paper": "paint", "mask-dialog": "any", "dialog-seal": "image", "dialog-seal-size": "length",
    "scroll-edge": "shadow"
  },
  /**
   * The sidebar's panels (#37): RUNS, IDENTITIES and ACTIVITY MATRIX, each a panel with its header,
   * body and actions on one backing (docs/theming.md › Sidebar panels).
   */
  section: {
    "panel-gap": "length", "panel-pad-x": "length", "panel-pad-bottom": "length", "panel-fill": "paint", "panel-mask": "any",
    "panel-cut": "length", "panel-frame": "any", "panel-corner": "color", "panel-line": "color",
    "panel-head-line": "color", "panel-head-fill": "paint", "panel-head-pad": "length",
    "panel-title-fill": "color", "panel-title-ink": "color", "panel-title-slant": "length", "panel-title-pad": "length", "panel-rule": "color",
    "panel-title-mask": "any", "panel-title-grow": "number", "panel-title-tail": "length", "panel-title-font": "font", "panel-title-size": "length", "panel-title-weight": "number",
    "panel-seal-runs": "image", "panel-seal-identities": "image", "panel-seal-map": "image", "panel-seal-size": "length",
    "card-active-frame": "color", "create-side-weight": "number"
  },
  /** KeyButton (#38): a key cap and its action, [ENTER] SEND (docs/ui.md › KeyButton). */
  key: {
    "key-height": "length", "key-cut": "length", "key-line": "color", "key-fill": "color", "key-fill-hover": "color", "key-fill-pressed": "color", "key-label": "color",
    "key-cap-fill": "color", "key-cap-ink": "color", "key-cap-cut": "length", "key-cap-mask": "image", "key-cap-tilt": "any",
    "key-mask": "any"
  },
  /** The usage chart (#153): what is spent, the blocks above it, the mark at the exact value (also ShareBar's fill). */
  chart: {
    "chart-fill": "color", "chart-empty": "color", "chart-mark": "color"
  },
  /** QuotaBar geometry and the strength of its glow (docs/ui.md › QuotaBar). */
  quota: {
    "quota-segment": "length", "quota-gap": "length", "quota-segment-min": "length", "quota-height": "length",
    "quota-height-compact": "length", "quota-glow": "number",
    "quota-enso": "image", "quota-enso-size": "length", "quota-enso-track": "color"
  },
} as const satisfies Record<string, Record<string, TokenKind>>;

type Groups = typeof TOKEN_GROUPS;
export type TokenGroup = keyof Groups;
export type TokenName = { [G in TokenGroup]: keyof Groups[G] }[TokenGroup] & string;
export const TOKEN_KINDS: Readonly<Record<TokenName, TokenKind>> = Object.assign({}, ...Object.values(TOKEN_GROUPS));
export const TOKEN_NAMES: readonly TokenName[] = Object.keys(TOKEN_KINDS) as TokenName[];
export const tokensOfKind = (k: TokenKind): TokenName[] => TOKEN_NAMES.filter((n) => TOKEN_KINDS[n] === k);

/** Ids of families and palette keys: lower case, digits, dashes. */
export const ID_PATTERN = /^[a-z][a-z0-9-]{0,39}$/;
export const DEFAULT_THEME = "netrunner";

export type Tokens = Record<TokenName, string>;

/**
 * Optional effects a family may have. `false` means the family has no such
 * effect: its CSS animation is off and its timers/frames never start.
 * Reduced motion turns them all off on top of this.
 */
export const EFFECTS = ["glitch", "breathe", "glow", "scan", "pulse", "reveal", "cycle", "ink", "drift", "scroll"] as const;
export type Effect = (typeof EFFECTS)[number];
export type MotionPolicy = Record<Effect, boolean>;
/** Effects that move: reduced motion turns these off. Glow is light that does not move, so it stays. */
export const MOVING: ReadonlySet<Effect> = new Set<Effect>(["glitch", "breathe", "scan", "pulse", "reveal", "cycle", "ink", "drift", "scroll"]);

export type ColorMode = "dark" | "light";

export interface ThemeVariant {
  /** Raw values, emitted as `--p-<name>`; only this variant's tokens read them. */
  palette: Record<string, string>;
  tokens: Tokens;
  motion: MotionPolicy;
}

export interface ThemeFamily {
  /** Stable id, stored in preferences: never rename. */
  id: string;
  /** Shown in DECK CONFIG; a product name, not a lexicon term. */
  name: string;
  /** Registered for tests and development only; never offered to users. */
  fixture?: boolean;
  /**
   * The lexicon set shown with this family while the user has chosen none (an id of src/lexicon;
   * Netrunner's words when absent). An explicit choice always wins and is never reset (#40).
   */
  lexicon?: string;
  /** Its drawing of the QUICKHACKS icons (#60), the same in both modes. A family without one shows the default family's. */
  quickhacks?: QuickhackArt;
  /** A family may lack a mode; it is then not offered for that mode. */
  variants: Partial<Record<ColorMode, ThemeVariant>>;
}
