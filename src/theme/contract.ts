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

import type { IconArt } from "./icons";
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
    "surface-app": "color", "surface-panel": "color", "surface-field": "color", "surface-control": "color",
    "surface-chrome": "color", "surface-tabstrip": "color", "surface-side-panel": "color", "surface-terminal": "color",
    "surface-plate-soft": "color", "surface-plate-quiet": "color",
    "surface-code": "color", "surface-code-detail": "color", "surface-well": "color", "surface-well-strong": "color", "surface-media": "color",
    "surface-banner-danger": "color", "surface-badge": "color", "surface-tint": "color",
  },
  overlay: {
    "overlay-scrim": "color", "overlay-scrim-soft": "color", "overlay-scrim-strong": "color", "overlay-drop": "color", "overlay-wash-side": "color",
    "overlay-wash-main": "color", "overlay-wash-page": "color", "backdrop-dot": "color"
  },
  text: {
    "text-default": "color", "text-muted": "color", "text-dim": "color", "text-accent": "color", "text-label": "color", "text-heading": "color",
    "text-figure": "color", "text-highlight": "color", "text-on-highlight": "color", "text-on-brand": "color", "text-on-danger": "color",
    "text-on-selected": "color", "text-on-selected-muted": "color", "text-on-solid": "color", "text-on-attention": "color", "text-danger": "color",
    "text-danger-control": "color", "text-warning": "color", "text-success": "color", "text-link": "color", "text-link-hover": "color",
    "text-code-output": "color", "text-inactive-card": "color", "text-placeholder": "color"
  },
  line: {
    "line-default": "color", "line-subtle": "color", "line-field": "color", "line-accent": "color", "line-quiet": "color", "line-brand": "color",
    "line-highlight": "color", "line-muted": "color", "line-frame": "color", "line-frame-hover": "color",
    "line-selected": "color",
  },
  accent: {
    "accent-primary": "color", "accent-brand": "color", "accent-highlight": "color", "danger": "color", "danger-bg": "color", "warning": "color",
    "warning-bg": "color", "success": "color", "info": "color", "attention": "color"
  },
  interactive: {
    "interactive-hover-bg": "color", "interactive-hover-bg-soft": "color", "interactive-hover-bg-faint": "color", "interactive-hover-chrome": "color",
    "interactive-hover-mix": "color", "interactive-press-mix": "color",
    "focus-ring": "color", "focus-field": "color", "focus-field-attention": "color", "selected-marker": "color",
    "checked-on": "color", "checked-off": "color", "check-accent": "color", "invalid": "color", "selection-text-bg": "color",
    "scrollbar-thumb": "color", "scrollbar-thumb-hover": "color", "opacity-disabled": "number"
  },
  status: {
    "status-run-working": "color", "status-run-working-soft": "color", "status-run-blocked": "color", "status-run-blocked-emphasis": "color",
    "status-run-idle-soft": "color", "status-run-recent": "color",
    "status-run-shell": "color", "status-daemon-running": "color", "status-daemon-done": "color", "status-daemon-failed": "color",
    "status-daemon-stopped": "color", "status-daemon-default": "color", "status-link-online": "color", "status-link-connecting": "color",
    "status-link-degraded": "color", "status-link-offline": "color", "status-link-off": "color", "status-link-new": "color",
    "status-quota-q0": "color", "status-quota-q1": "color", "status-quota-q2": "color", "status-quota-q3": "color", "quota-segment-off": "color",
    "status-sync-conflict": "color", "status-sync-here": "color", "status-sync-there": "color", "status-sync-new": "color",
    "status-sync-deleted": "color", "status-sync-same": "color", "status-sync-summary": "color",
    "status-step-running": "color", "status-update-default": "color",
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
    "shadow-menu": "shadow", "shadow-dialog": "shadow",
    "shadow-popover": "shadow", "shadow-badge": "shadow", "glow-accent-soft": "color",
    "glow-media": "color", "glow-brand": "color"
  },
  tree: {
    "run-fill-selected": "paint",
  },
  panels: {
    "command-card-line": "color", "command-card-line-personal": "color",
    "drop-target-fill": "color", "tag-fill": "color", "tag-line": "color", "tag-count": "color"
  },
  chat: {
    "chat-agent-rim": "color", "chat-agent-fill": "color", "chat-report-edge": "color", "chat-report-rim": "color", "chat-report-fill": "color", "chat-report-task": "color", "chat-user-rim": "color", "chat-user-fill": "color", "chat-tool-rim": "color",
    "chat-tool-fill": "color", "chat-question": "color", "chat-question-bg": "color",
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
    "fx-slice-c": "color", "fx-flash": "color", "fx-void": "color", "fx-scan-light": "color",
    "fx-reveal-sweep": "paint", "fx-title-fringe": "shadow", "fx-title-fringe-hot": "shadow",
    "fx-slice-fringe": "shadow", "fx-scanlines": "image", "fx-scanlines-hot": "image", "fx-badge-glow": "color"
  },
  /**
   * Chamfers and slants (TH-03 #19): how far a corner is cut, or a slanted edge leans, by
   * purpose. Each clip-path reads its cut, and each diagonal edge drawn with a gradient
   * scales with it, so `0px` gives a plain rectangle with no diagonal anywhere.
   */
  shape: {
    "cut-control": "length", "cut-control-small": "length", "cut-row": "length", "cut-message": "length", "cut-state": "length",
    "cut-panel": "length", "slant-tab": "length", "slant-segment": "length"
  },
  /**
   * Decorative layers and pictures (TH-03 #19): backdrops, the backdrop pattern, frame
   * ornaments, the working glyph. `none` / `0px` leaves the layer out; nothing here carries
   * text or state.
   */
  decoration: {
    "backdrop-pattern": "image", "backdrop-side": "image", "backdrop-main": "image", "backdrop-aside": "image",
    "glyph-working": "image",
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
    "size-field-large": "length", "size-meta": "length", "size-meta-compact": "length",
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
   * the line a field is written on (`field-rule`, whole background layers), underlines under headings and the active tab, the brand mark and where each backdrop sits.
   * `none` / `0px` leaves the shape as its clip-path and border draw it, so a family without
   * brushwork looks exactly as before. A mask never covers text, a focus ring or a hit area:
   * it is set on layers that carry none (pseudo-elements and empty marks).
   */
  brush: {
    "mask-message-rim": "any", "mask-mark": "image", "mask-mark-frame": "image", "mask-segment": "image",
    "mask-segment-2": "image", "mask-segment-3": "image",
    "rule-side": "image", "rule-side-width": "length", "rule-bar": "image", "rule-bar-width": "length", "field-rule": "any",
    "stroke-heading": "image", "stroke-heading-height": "length", "stroke-active": "image", "stroke-active-height": "length", "stroke-active-width": "length",
    "tab-current-fill": "paint",
    "tab-current-ink": "color", "view-current-fill": "paint", "view-current-ink": "color", "dock-current-fill": "paint", "dock-current-ink": "color", "chat-question-line": "color",
    "backdrop-side-place": "any", "backdrop-main-place": "any", "backdrop-aside-place": "any",
    "backdrop-aside-mist": "image", "backdrop-aside-mist-height": "length", "motion-blink": "any"
  },
  /**
   * Marks and outlines (ZEN-FIX #31-#36). Each slot keeps a family without brushwork exactly as
   * it was (a glyph in the text, a clip-path arrow, a 1px rule, overlapping tabs, a framed dialog) and lets another family paint the same element:
   *
   * - `seal-ink` the ink of a family's seals;
   * - a run's mark (`RunMark`): `run-mark-*` its colour at work and at rest;
   * - session map: `cell-frame-weight*` the cell's frame
   *   at rest and on hover, `cell-ring` its size (`100%`: the cell's own; else a contour close round the mark) and `cell-ring-cut` its cut corner, `status-run-idle-label` and `status-run-blocked-label` the ink of those words;
   * - tabs: `tab-overlap` (negative: slanted tabs lie over each other), `tab-fill*`, `rule-tab`
   *   the stroke between two tabs;
   * - dialogs and the notices over the page: `dialog-frame`, `dialog-band` the bar at the left in the tone's colour (0: the sign
   *   alone says it), `dialog-tone` that of a neutral one's sign, `dialog-edge` that of a neutral dialog's bar,
   *   `dialog-frame-tone` how much of the bar's colour the dialog's contour takes (0%: `dialog-frame` as it is, 100%: one colour, the state's too), `dialog-paper`, `mask-dialog` (whole mask value), `dialog-seal`, `dialog-rule`
   *   the divider under the heading (a background layer), `dialog-head-fill`, `dialog-foot-fill` and `dialog-foot-line` the strips above and below,
   *   `scroll-edge` the shadow along a scroll's moving edges (the `scroll` effect).
   */
  mark: {
    "seal-ink": "color",
    "text-accent-on-tint": "color", "text-danger-on-tint": "color", "text-success-on-tint": "color", "text-warning-on-tint": "color",
    "run-mark-working": "color", "run-mark-idle": "color",
    "cell-frame-weight": "number", "cell-ring": "any", "cell-ring-cut": "length",
    "cell-frame-weight-hover": "number", "status-run-idle-label": "color", "status-run-blocked-label": "color",
    "tab-overlap": "length", "tab-fill": "color", "tab-fill-hover": "color", "rule-tab": "image", "rule-tab-width": "length",
    "dialog-frame": "color", "dialog-band": "length", "dialog-paper": "paint", "mask-dialog": "any", "dialog-seal": "image", "dialog-seal-size": "length",
    "dialog-tone": "color", "dialog-edge": "color", "dialog-frame-tone": "length", "dialog-rule": "any", "dialog-head-fill": "paint", "dialog-foot-fill": "paint", "dialog-foot-line": "color",
    "scroll-edge": "shadow"
  },
  /**
   * The page's own measures (#233): the bars, the rows, and the steps of the 4px grid every
   * padding and gap is taken from. A family may differ by a pixel or two, never by a screen.
   */
  page: {
    "bar-title": "length", "bar-tabs": "length", "bar-keys": "length",
    "row-tree": "length", "row-tree-gap": "length", "row-table": "length", "row-menu": "length",
    "space-1": "length", "space-2": "length", "space-3": "length", "space-4": "length"
  },
  /**
   * Level 1, a region (#233): a sidebar panel, a dock panel, a block of a screen, a dialog. One contour
   * (`panel-line`) with one cut corner (`cut-panel`), the theme's ornament over it (`panel-frame`: a short
   * thick piece of an edge, a closing brush line), the title on its ledge (`panel-title-*`) and what
   * follows it (`panel-hatch`; Zen's seals stand there). `panel-inset` is the room round a region: 0 where
   * regions touch and a divider parts them (docs/theming.md › The three levels).
   */
  region: {
    "panel-inset": "length", "panel-gap": "length", "panel-pad-x": "length", "panel-pad-bottom": "length", "panel-fill": "color", "panel-mask": "any",
    "panel-line": "color", "panel-frame": "any", "panel-head-height": "length", "panel-head-line": "color", "panel-head-fill": "paint",
    "panel-title-fill": "color", "panel-title-ink": "color", "panel-title-slant": "length", "panel-title-pad": "length", "panel-hatch": "any",
    "panel-title-mask": "any", "panel-title-tail-mask": "any", "panel-title-grow": "number", "panel-title-tail": "length", "panel-title-font": "font", "panel-title-size": "length", "panel-title-weight": "number",
    "panel-seal-runs": "image", "panel-seal-identities": "image", "panel-seal-map": "image", "panel-seal-size": "length"
  },
  /**
   * Level 2, an interactive row (#233): a session, a file, a bot, a line of a menu or a table. Quiet at
   * rest; the pointer gives a weak fill; selected is a weak fill and an edge at the left (`row-edge*`: a
   * strip as high as the row, or a short seal). The chosen RUN alone is a whole plate (`run-fill-selected`).
   * `line-divider` parts nested data, level 3, which has no box at all.
   * A row of a thing with a life of its own, a bot, may be a compact card (`card-*`, #252): a contour with
   * its cut corner and a tile with the picture of its kind (`card-kind`: `none` or `grid`). Without one the
   * state's sign stands alone at the first line (`card-mark`: 16px, `card-mark-rows`: `auto`).
   */
  row: {
    "row-fill": "paint", "row-fill-hover": "paint", "row-fill-selected": "paint", "row-line": "color", "row-line-selected": "color",
    "row-edge": "color", "row-edge-width": "length", "row-edge-height": "length", "row-ink-selected": "color", "line-divider": "color",
    "card-fill": "paint", "card-line": "color", "card-cut": "length", "card-pad": "length", "card-gap": "length",
    "card-mark": "length", "card-mark-rows": "any", "card-kind": "any", "card-kind-fill": "color", "card-kind-line": "color", "card-kind-ink": "color",
    "choice-fill": "color", "choice-line": "color", "choice-ink": "color"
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

/**
 * A run tree of framed plates (REPOSITORIES, src/styles/tree-plates.css): what a family that draws one
 * gives it, as `--tree-<name>` on the tree alone. Colours at rest, pointed at, chosen; cuts and slants.
 */
export const TREE_PLATE_VARS = [
  "plate", "plate-firm", "connector", "chosen",
  "server-line", "server-fill", "server-hover", "server-tab",
  "repo-line", "repo-bracket", "worktree-fill", "worktree-hover", "run-hover", "run-chosen",
  "new-run-line", "new-run-fill", "new-run-hover", "new-run-glow",
  "new-worktree-line", "new-worktree-fill", "new-worktree-hover", "new-worktree-glow", "new-worktree-run",
  "new-repo-line", "new-repo-fill", "new-repo-hover", "new-repo-glow", "new-repo-glow-soft", "scan",
  "cut-card", "cut-run", "slant", "tracking", "tracking-wide",
] as const;
export type TreePlates = Record<(typeof TREE_PLATE_VARS)[number], string>;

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
  /** Its hand for the interface's icons (#234), the same in both modes. A family without one shows the default family's. */
  icons?: IconArt;
  /** Draws REPOSITORIES as framed plates with its own brackets, connectors and create lines (#259). Without it: quiet rows. */
  tree?: TreePlates;
  /** A family may lack a mode; it is then not offered for that mode. */
  variants: Partial<Record<ColorMode, ThemeVariant>>;
}
