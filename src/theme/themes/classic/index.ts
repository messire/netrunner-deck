/**
 * Classic — a compact working IDE (#40). Two variants painted on their own: Classic Light is a
 * white work area between light grey panels with a saturated blue accent; Classic Dark a dark work
 * area between graphite panels with a muted blue. Each has its own palette; the tokens below name
 * the same roles in both and read that palette, so one variant is never the other inverted.
 *
 * What it is not: no texture, neon, glow, glitch, brush, seal or scroll. Thin crisp borders, small
 * radii, outline icons and chevrons (icons.ts), calm type, and no effect at all; the only motion
 * left is the short functional transitions every family shares (reduced motion stops those too).
 *
 * The blue accent is the theme's; states keep their own colours (danger red, success green,
 * warning amber), and session states also have their own shape (icons.ts › state-*), so a state
 * reads without its colour, in the Session Map and in its legend alike.
 */
import { quickhackArt } from "../../quickhackIcons";
import type { ThemeFamily, ThemeVariant, Tokens } from "../../contract";
import { DECK_PAGE, DECK_TYPE, NO_BRUSH } from "../../shared";
import { icon, workingGlyph } from "./icons";

/** Every colour a variant uses, by name; both palettes have the same names. */
interface Inks {
  "bg-0": string; "bg-1": string; "bg-2": string; "bg-3": string; "bg-4": string; field: string;
  ink: string; "ink-strong": string; "ink-soft": string; "ink-dim": string; "ink-faint": string; "on-fill": string; "on-light": string;
  rule: string; "rule-soft": string; "rule-field": string; "rule-strong": string;
  blue: string; "blue-ink": string; "blue-fill": string; "blue-soft": string; "blue-wash": string; focus: string;
  red: string; "red-ink": string; green: string; "green-ink": string; amber: string; "amber-ink": string; caution: string;
  violet: string; "violet-ink": string; teal: string; "teal-ink": string; orange: string; grey: string; shade: string; selection: string;
  "on-tint-accent": string; "on-tint-danger": string; "on-tint-success": string; "on-tint-warning": string;
  "t-bg": string; "t-fg": string; "t-cursor": string; "t-cursor-ink": string; "t-sel": string;
  "t-black": string; "t-red": string; "t-green": string; "t-yellow": string; "t-blue": string; "t-magenta": string; "t-cyan": string; "t-white": string;
  "t-br-black": string; "t-br-red": string; "t-br-green": string; "t-br-yellow": string; "t-br-blue": string; "t-br-magenta": string;
  "t-br-cyan": string; "t-br-white": string; "t-user": string; "t-agent": string; "t-bubble-agent": string; "t-bubble-user": string;
}
type Ink = keyof Inks;

const LIGHT: Inks = {
  "bg-0": "#ffffff", "bg-1": "#f3f4f6", "bg-2": "#eaecef", "bg-3": "#dfe2e6", "bg-4": "#d3d7dc", field: "#ffffff",
  ink: "#1f2328", "ink-strong": "#0f1419", "ink-soft": "#555e68", "ink-dim": "#3d444d", "ink-faint": "#8b939c", "on-fill": "#ffffff", "on-light": "#1f2328",
  rule: "#d3d8de", "rule-soft": "#e4e7eb", "rule-field": "#737b84", "rule-strong": "#adb5bd",
  blue: "#0b5cd5", "blue-ink": "#0a54c2", "blue-fill": "#0b5cd5", "blue-soft": "#d6e4fb", "blue-wash": "#e9f1fd", focus: "#1a6ce8",
  red: "#cf222e", "red-ink": "#b3141f", green: "#1a7f37", "green-ink": "#146b2e", amber: "#b07800", "amber-ink": "#865b00", caution: "#e8a92a",
  violet: "#7748d0", "violet-ink": "#6639bd", teal: "#127c86", "teal-ink": "#0d6871", orange: "#bc4c00", grey: "#6e7781", shade: "#1f2328", selection: "#b9d3f8",
  "on-tint-accent": "#05316f", "on-tint-danger": "#6b0a11", "on-tint-success": "#0b3d1a", "on-tint-warning": "#4a3200",
  "t-bg": "#ffffff", "t-fg": "#1f2328", "t-cursor": "#0b5cd5", "t-cursor-ink": "#ffffff", "t-sel": "#cfe0fa",
  "t-black": "#24292f", "t-red": "#cf222e", "t-green": "#116329", "t-yellow": "#7d4e00", "t-blue": "#0550ae", "t-magenta": "#8250df", "t-cyan": "#1b7c83", "t-white": "#6e7781",
  "t-br-black": "#57606a", "t-br-red": "#a40e26", "t-br-green": "#1a7f37", "t-br-yellow": "#633c01", "t-br-blue": "#0969da", "t-br-magenta": "#6f42c1",
  "t-br-cyan": "#136d75", "t-br-white": "#4b535c", "t-user": "#865b00", "t-agent": "#146b2e", "t-bubble-agent": "#e8f2eb", "t-bubble-user": "#f7f2e6",
};

const DARK: Inks = {
  "bg-0": "#1e1f22", "bg-1": "#2b2d30", "bg-2": "#323438", "bg-3": "#3b3e43", "bg-4": "#45484e", field: "#1e1f22",
  ink: "#dfe1e5", "ink-strong": "#f1f2f4", "ink-soft": "#a3a9b0", "ink-dim": "#c2c6cc", "ink-faint": "#6f757c", "on-fill": "#ffffff", "on-light": "#16171a",
  rule: "#3c3f44", "rule-soft": "#333539", "rule-field": "#7b8189", "rule-strong": "#585c63",
  blue: "#6e9fe6", "blue-ink": "#7eaaeb", "blue-fill": "#2f5b9b", "blue-soft": "#2b3d58", "blue-wash": "#263243", focus: "#6e9fe6",
  red: "#e36b63", "red-ink": "#f08a83", green: "#62b57a", "green-ink": "#7cc690", amber: "#d4a03f", "amber-ink": "#e2b866", caution: "#d4a03f",
  violet: "#a98be0", "violet-ink": "#bba3e8", teal: "#4fb0b8", "teal-ink": "#71c4ca", orange: "#d98a4f", grey: "#8b9097", shade: "#0b0c0d", selection: "#2f4a72",
  "on-tint-accent": "#dce8fb", "on-tint-danger": "#fde0de", "on-tint-success": "#dcf2e2", "on-tint-warning": "#f8ecd2",
  "t-bg": "#1e1f22", "t-fg": "#dfe1e5", "t-cursor": "#7eaaeb", "t-cursor-ink": "#1e1f22", "t-sel": "#2f4a72",
  "t-black": "#3a3d41", "t-red": "#f0716a", "t-green": "#73c991", "t-yellow": "#e2c08d", "t-blue": "#6ea0ec", "t-magenta": "#c586c0", "t-cyan": "#4fc1c9", "t-white": "#c9ccd1",
  "t-br-black": "#7a7f86", "t-br-red": "#ff8f88", "t-br-green": "#8fe0a8", "t-br-yellow": "#f0d5a8", "t-br-blue": "#93bbf5", "t-br-magenta": "#d9a3d4",
  "t-br-cyan": "#7dd8de", "t-br-white": "#f1f2f4", "t-user": "#e2b866", "t-agent": "#7cc690", "t-bubble-agent": "#26312d", "t-bubble-user": "#342f26",
};

const SANS = '"Segoe UI",system-ui,-apple-system,"Golos Text Variable",Roboto,sans-serif';
const MONO = '"JetBrains Mono Variable","Cascadia Mono",Consolas,monospace';
const NO_FX = { glitch: false, breathe: false, glow: false, scan: false, pulse: false, reveal: false, cycle: false, ink: false, drift: false, scroll: false };

function variant(mode: "dark" | "light", hex: Inks): ThemeVariant {
  const withAlpha = new Set<Ink>();
  const p = (h: Ink) => `var(--p-${h})`;
  const a = (h: Ink, alpha: string) => { withAlpha.add(h); return `rgba(var(--p-${h}-rgb),${alpha})`; };
  const channels = (h: string) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16)).join(",");
  const dark = mode === "dark";
  // Short, soft shadows: a menu lifts off the page, nothing glows.
  const drop = (y: number, blur: number, alpha: string) => `0 ${y}px ${blur}px ${a("shade", alpha)}`;
  const s = dark ? [".42", ".5", ".55"] : [".12", ".16", ".2"];

  const tokens: Tokens = {
    // surface: one work area, panels a step lighter (dark) or greyer (light), all opaque
    "surface-app": p("bg-0"),
    "surface-panel": p("bg-1"),
    "surface-field": p("field"),
    "surface-control": p("bg-2"),
    "surface-chrome": p("bg-1"),
    "surface-tabstrip": p("bg-1"),
    "surface-side-panel": p("bg-1"),
    "surface-terminal": p("t-bg"),
    "surface-plate-soft": p("bg-1"),
    "surface-plate-quiet": p("bg-1"),
    "surface-code": dark ? p("bg-1") : p("bg-1"),
    "surface-code-detail": p("bg-1"),
    "surface-well": a("ink", dark ? ".04" : ".03"),
    "surface-well-strong": a("ink", dark ? ".07" : ".05"),
    "surface-media": a("ink", ".06"),
    "surface-banner-danger": a("red", ".12"),
    "surface-badge": p("bg-3"),
    "surface-tint": a("blue", ".04"),
    // overlay
    "overlay-scrim": a("shade", dark ? ".6" : ".32"),
    "overlay-scrim-soft": a("shade", dark ? ".45" : ".2"),
    "overlay-scrim-strong": a("shade", dark ? ".8" : ".5"),
    "overlay-drop": a("bg-0", ".85"),
    "overlay-wash-side": "transparent",
    "overlay-wash-main": "transparent",
    "overlay-wash-page": "transparent",
    "backdrop-dot": "transparent",
    // text
    "text-default": p("ink"),
    "text-muted": p("ink-soft"),
    "text-dim": p("ink-dim"),
    "text-accent": p("blue-ink"),
    "text-label": p("ink-soft"),
    "text-heading": p("ink-strong"),
    "text-figure": p("ink-dim"),
    "text-highlight": p("blue-ink"),
    "text-on-highlight": p("on-fill"),
    "text-on-brand": p("on-fill"),
    "text-on-danger": dark ? p("on-light") : p("on-fill"),
    "text-on-selected": p("on-fill"),
    "text-on-selected-muted": a("on-fill", ".86"),
    "text-on-solid": dark ? p("on-light") : p("on-fill"),
    "text-on-attention": dark ? p("on-light") : p("on-light"),
    "text-danger": p("red-ink"),
    "text-danger-control": p("red-ink"),
    "text-warning": p("amber-ink"),
    "text-success": p("green-ink"),
    "text-link": p("blue-ink"),
    "text-link-hover": dark ? p("ink-strong") : p("ink-strong"),
    "text-code-output": p("ink-dim"),
    "text-inactive-card": p("ink-soft"),
    "text-placeholder": p("ink-soft"),
    // line: thin and crisp
    "line-default": p("rule"),
    "line-subtle": p("rule-soft"),
    "line-field": p("rule-field"),
    "line-accent": p("blue"),
    "line-quiet": p("rule-field"),
    "line-brand": p("blue"),
    "line-highlight": p("blue"),
    "line-muted": p("rule-strong"),
    "line-frame": p("rule"),
    "line-frame-hover": p("rule-strong"),
    "line-selected": p("blue"),
    // accent: blue is the theme's, the rest are states
    "accent-primary": dark ? p("blue") : p("blue"),
    "accent-brand": p("blue-fill"),
    "accent-highlight": p("blue-fill"),
    "danger": p("red"),
    "danger-bg": a("red", ".12"),
    "warning": p("amber"),
    "warning-bg": a("amber", ".1"),
    "success": p("green"),
    "info": p("blue"),
    "attention": p("caution"),
    // interactive
    "interactive-hover-bg": a("ink", dark ? ".08" : ".06"),
    "interactive-hover-bg-soft": a("ink", dark ? ".06" : ".045"),
    "interactive-hover-bg-faint": a("ink", dark ? ".04" : ".03"),
    "interactive-hover-chrome": a("ink", dark ? ".08" : ".06"),
    "interactive-hover-mix": p("ink-strong"),
    "interactive-press-mix": p("bg-0"),
    "focus-ring": p("focus"),
    "focus-field": p("blue"),
    "focus-field-attention": p("amber"),
    "selected-marker": p("blue"),
    "checked-on": p("blue"),
    "checked-off": p("rule-field"),
    "check-accent": p("blue-ink"),
    "invalid": p("red-ink"),
    "selection-text-bg": p("selection"),
    "scrollbar-thumb": p("rule-strong"),
    "scrollbar-thumb-hover": p("ink-faint"),
    "opacity-disabled": ".45",
    // status
    "status-run-working": p("green"),
    "status-run-working-soft": p("green-ink"),
    "status-run-blocked": p("amber"),
    "status-run-blocked-emphasis": p("orange"),
    "status-run-idle": p("ink-faint"),
    "status-run-idle-faint": p("grey"),
    "status-run-idle-soft": p("ink-soft"),
    "status-run-recent": p("violet"),
    "status-run-shell": p("teal"),
    "status-daemon-running": p("blue"),
    "status-daemon-done": p("green-ink"),
    "status-daemon-failed": p("red-ink"),
    "status-daemon-stopped": p("amber-ink"),
    "status-daemon-default": p("ink-soft"),
    "status-link-online": p("green"),
    "status-link-connecting": p("amber"),
    "status-link-degraded": p("orange"),
    "status-link-offline": p("red"),
    "status-link-off": p("ink-faint"),
    "status-link-new": p("blue"),
    "status-quota-q0": p("blue"),
    "status-quota-q1": p("green"),
    "status-quota-q2": p("amber"),
    "status-quota-q3": p("red"),
    "quota-segment-off": p("bg-3"),
    "status-sync-conflict": p("red-ink"),
    "status-sync-here": p("blue"),
    "status-sync-there": p("violet"),
    "status-sync-new": p("green-ink"),
    "status-sync-deleted": p("orange"),
    "status-sync-same": p("ink-soft"),
    "status-sync-summary": p("amber-ink"),
    "status-step-default": p("blue"),
    "status-step-ok": p("green-ink"),
    "status-step-running": p("amber-ink"),
    "status-step-error": p("red-ink"),
    "status-update-default": p("blue"),
    "status-update-pending": p("amber-ink"),
    "status-update-restored": p("green-ink"),
    "status-update-failed": p("red-ink"),
    "status-git-behind": p("amber-ink"),
    "status-git-ahead": p("blue"),
    "status-archive-active": p("blue"),
    "status-archive-restored": p("green-ink"),
    "status-archive-failed": p("amber-ink"),
    "status-archive-pending": p("ink-soft"),
    "status-file-uploading": p("amber-ink"),
    "status-file-error": p("red-ink"),
    // entity
    "entity-repo": p("ink-strong"),
    "entity-worktree": p("teal-ink"),
    "entity-session": p("blue-ink"),
    "entity-pane": p("violet-ink"),
    "entity-shell": p("ink-soft"),
    "entity-personal": p("amber-ink"),
    "entity-agent": p("green-ink"),
    "entity-user": p("amber-ink"),
    "entity-branch": p("violet-ink"),
    "entity-skill": p("green-ink"),
    "entity-command": p("violet-ink"),
    // typography: the system UI face, no capitals forced, quiet weights and no letter spacing
    "font-display": SANS,
    "font-text": SANS,
    "font-mono": MONO,
    "font-fault": MONO,
    "weight-display": "600",
    "case-display": "none",
    "weight-medium": "500",
    "weight-strong": "600",
    "weight-control": "500",
    "weight-heavy": "600",
    "weight-extra": "600",
    "weight-black": "700",
    "tracking-fine": "0px",
    "tracking-meta": "0px",
    "tracking-control": "0px",
    "tracking-label": ".2px",
    "tracking-heading": ".2px",
    "tracking-display": "0px",
    "tracking-wide": ".5px",
    // geometry: small radii
    "border-hairline": "1px",
    "border-marker": "2px",
    "border-bar": "2px",
    "radius-inline": "3px",
    "radius-block": "4px",
    "radius-tile": "6px",
    "radius-media": "6px",
    // elevation
    "shadow-menu": drop(4, 14, s[0]),
    "shadow-dialog": drop(12, 36, s[1]),
    "shadow-popover": drop(4, 14, s[0]),
    "shadow-badge": "none",
    "glow-accent-soft": "transparent",
    "glow-media": "transparent",
    "glow-brand": "transparent",
    // tree: the current session is the editor's blue selection; hover a light wash
    "run-fill-selected": p("blue-fill"),
    // create: plain bordered buttons
    // panels
    "command-card-line": p("rule"),
    "command-card-line-personal": a("amber", ".6"),
    "drop-target-fill": a("blue", ".12"),
    "progress-track": p("bg-3"),
    "tag-fill": p("bg-2"),
    "tag-line": p("rule"),
    "tag-count": p("ink-soft"),
    // chat: messages as bordered blocks, the user's tinted blue
    "chat-agent-rim": p("rule"),
    "chat-agent-fill": p("bg-1"),
    "chat-user-rim": a("blue", ".45"),
    "chat-user-fill": p("blue-wash"),
    "chat-tool-rim": p("rule-soft"),
    "chat-tool-fill": p("bg-0"),
    "chat-compact-fill": a("violet", ".08"),
    "chat-question": p("blue-ink"),
    "chat-question-bg": a("blue", ".06"),
    "chat-question-bg-hover": a("blue", ".12"),
    "chat-blocked-bg": a("amber", ".1"),
    "chat-prompt": p("blue-ink"),
    "chat-thumb-line": p("rule"),
    "chat-chip-line": p("rule"),
    "chat-badge-line": p("rule-strong"),
    "code-inline-bg": a("ink", dark ? ".09" : ".06"),
    "code-inline-line": "transparent",
    "composer-code-mark": a("ink", ".07"),
    "composer-code-ring": p("rule"),
    "diff-add-text": p("green-ink"),
    "diff-add-bg": a("green", ".12"),
    "diff-del-text": p("red-ink"),
    "diff-del-bg": a("red", ".1"),
    // opaque: the bubble's frame colour lies under its fill (styles.css › .xterm .dlg)
    "xterm-bubble-agent-fill": p("t-bubble-agent"),
    "xterm-bubble-user-fill": p("t-bubble-user"),
    // terminal: opaque, its own ANSI set per variant
    "term-background": p("t-bg"),
    "term-foreground": p("t-fg"),
    "term-cursor": p("t-cursor"),
    "term-cursor-accent": p("t-cursor-ink"),
    "term-selection": p("t-sel"),
    "term-black": p("t-black"),
    "term-red": p("t-red"),
    "term-green": p("t-green"),
    "term-yellow": p("t-yellow"),
    "term-blue": p("t-blue"),
    "term-magenta": p("t-magenta"),
    "term-cyan": p("t-cyan"),
    "term-white": p("t-white"),
    "term-bright-black": p("t-br-black"),
    "term-bright-red": p("t-br-red"),
    "term-bright-green": p("t-br-green"),
    "term-bright-yellow": p("t-br-yellow"),
    "term-bright-blue": p("t-br-blue"),
    "term-bright-magenta": p("t-br-magenta"),
    "term-bright-cyan": p("t-br-cyan"),
    "term-bright-white": p("t-br-white"),
    "term-dialogue-user": p("t-user"),
    "term-dialogue-agent": p("t-agent"),
    "term-composition-bg": p("t-fg"),
    "term-composition-fg": p("t-bg"),
    "term-font": MONO,
    // A white terminal needs xterm to keep raw CLI colours readable; the dark one reads them as they are.
    "term-min-contrast": dark ? "1" : "4.5",
    // effects: none; the values are inert in case a layer is drawn
    "fx-channel-a": "transparent",
    "fx-channel-b": "transparent",
    "fx-slice-title": p("ink"),
    "fx-slice-a": "transparent",
    "fx-slice-b": "transparent",
    "fx-slice-c": "transparent",
    "fx-flash": "transparent",
    "fx-void": p("bg-0"),
    "fx-scan-light": "transparent",
    "fx-reveal-sweep": "transparent",
    "fx-title-fringe": "none",
    "fx-title-fringe-hot": "none",
    "fx-slice-fringe": "none",
    "fx-scanlines": "none",
    "fx-scanlines-hot": "none",
    "fx-badge-glow": "transparent",
    // shape: rectangles, no chamfer or slant anywhere
    "cut-control": "0px",
    "cut-control-small": "0px",
    "cut-message": "0px",
    "cut-state": "0px",
    "cut-state-mark": "0px",
    "cut-row": "0px",
    "cut-panel": "0px",
    "slant-tab": "0px",
    "slant-segment": "0px",
    // decoration: no backdrop, pattern or ornament; the working glyph a still ring
    "backdrop-pattern": "none",
    "backdrop-side": "none",
    "backdrop-main": "none",
    "backdrop-aside": "none",
    "glyph-working": workingGlyph(dark ? hex["bg-4"] : hex["bg-3"], hex.blue),
    // quota bar: flat rectangular segments, no glow
    "chart-fill": p("blue"),
    "chart-empty": p("bg-3"),
    "chart-mark": p("ink-strong"),
    "quota-segment": "8px",
    "quota-gap": "2px",
    "quota-segment-min": "5px",
    "quota-height": "8px",
    "quota-height-compact": "5px",
    "quota-glow": "0",
    // type: Deck's scale
    ...DECK_TYPE,
    ...DECK_PAGE,
    // brush, marks, panels, key: the plain family's slots, then Classic's own pictures and frames
    ...NO_BRUSH,
    "tab-current-fill": p("bg-0"),
    "tab-current-ink": p("ink-strong"),
    "view-current-fill": p("bg-0"),
    "view-current-ink": p("ink-strong"),
    // the open tool of the right strip: the fill of a selection and the blue line towards its panel
    "dock-current-fill": `linear-gradient(${p("blue")},${p("blue")}) left center/2px 100% no-repeat,${p("blue-soft")}`,
    "dock-current-ink": p("on-tint-accent"),
    "stroke-active": `linear-gradient(${p("blue")},${p("blue")})`,
    "stroke-active-height": "2px",
    "chat-question-line": a("blue", ".45"),
    // no blinking: a blocked state is told by its colour and its shape
    "motion-blink": "0s",
    // views: outline icons in place of the Netrunner glyph
    "view-glyph": '""',
    "seal-deck": icon("deck"),
    "seal-loadout": icon("loadout"),
    "seal-uplink": icon("uplink"),
    "seal-archive": icon("archive"),
    "seal-telemetry": icon("telemetry"),
    "seal-size": "15px",
    "seal-lift": "-3px",
    "seal-ink": "currentColor",
    // chevrons for folding, a funnel for "active only"
    "arrow-clip": "none",
    "arrow-clip-filter": "none",
    "mask-arrow": icon("chevron"),
    "mask-arrow-filter": icon("filter"),
    // tree and create buttons: solid hairline frames
    // the account's ACTIVE mark: a blue pill with white text
    "text-accent-on-tint": p("on-tint-accent"),
    "text-danger-on-tint": p("on-tint-danger"),
    "text-success-on-tint": p("on-tint-success"),
    "text-warning-on-tint": p("on-tint-warning"),
    // session states: a shape each, filled with the state colour
    "mask-state-working": icon("state-working"),
    "mask-state-blocked": icon("state-blocked"),
    "mask-state-recent": icon("state-recent"),
    "mask-state-idle": icon("state-idle"),
    "mask-state-shell": icon("state-shell"),
    "state-mark-border": "0px",
    "state-ink": "1",
    "cell-frame-weight": "1",
    "cell-frame-weight-hover": "1",
    "status-run-idle-label": p("ink-soft"),
    // the tree's state mark beside a session row: the same shapes as the session map and its legend
    "tree-mark-working": "var(--mask-state-working)",
    "tree-mark-blocked": "var(--mask-state-blocked)",
    "tree-mark-idle": "var(--mask-state-idle)",
    "tree-mark-shell": "var(--mask-state-shell)",
    "tree-mark-border": "0px",
    "tree-mark-ink": "1",
    // tabs: side by side, each on its own fill, a 1px rule between two
    "tab-overlap": "0px",
    "tab-fill": p("bg-1"),
    "tab-fill-hover": p("bg-2"),
    "rule-tab": `linear-gradient(${p("rule")},${p("rule")})`,
    "rule-tab-width": "1px",
    // dialogs: a plain panel with a hairline frame
    "dialog-frame": p("rule-strong"),
    "dialog-paper": p("bg-1"),
    // level 1: regions touch; a grey header strip and a 1px divider part them
    "panel-inset": "0px",
    "panel-gap": "0px",
    "panel-pad-x": "6px",
    "panel-pad-bottom": "8px",
    "panel-fill": "transparent",
    "panel-line": "transparent",
    "panel-frame": "none",
    "panel-head-line": p("rule"),
    "panel-head-fill": p("bg-2"),
    "panel-title-fill": "transparent",
    "panel-title-ink": p("ink-dim"),
    "panel-title-slant": "0px",
    "panel-title-pad": "8px",
    "panel-title-size": "12px",
    "panel-hatch": "none",
    // level 2: nothing at rest, a grey wash under the pointer, pale blue and a blue edge for the choice
    "row-fill": "transparent",
    "row-fill-hover": a("ink", dark ? ".07" : ".055"),
    "row-fill-selected": p("blue-soft"),
    "row-line": "transparent",
    "row-line-selected": "transparent",
    "row-edge": p("blue"),
    "row-edge-width": "3px",
    "row-edge-height": "100%",
    "row-ink-selected": dark ? p("ink-strong") : p("on-tint-accent"),
    "line-divider": p("rule"),
    "choice-fill": p("blue-soft"),
    "choice-line": p("blue"),
    "choice-ink": p("on-tint-accent"),
    // KeyButton (#38): a plain bordered button, the key a small grey keycap
    "key-height": "26px",
    "key-cut": "0px",
    "key-line": p("rule-field"),
    "key-fill": p("bg-2"),
    "key-label": p("ink"),
    "key-cap-fill": p("bg-0"),
    "key-cap-ink": p("ink-soft"),
    "key-cap-cut": "0px",
    "key-cap-mask": "none",
    "key-cap-tilt": "0deg",
  };

  return {
    palette: { ...hex, ...Object.fromEntries([...withAlpha].map((h) => [`${h}-rgb`, channels(hex[h])])) },
    tokens,
    motion: NO_FX,
  };
}

/** Standard words unless the user picked a set: an IDE speaks plainly. */
/** #60: the icons are traced from the owner's drawings (branch assets/quickhack-icons-v1). */
const quickhacks = quickhackArt("none", (name) => new URL(`../../../assets/quickhacks/classic/${name}.svg`, import.meta.url).href);

export const classic: ThemeFamily = { id: "classic", name: "Classic", lexicon: "standard", quickhacks, variants: { dark: variant("dark", DARK), light: variant("light", LIGHT) } };
