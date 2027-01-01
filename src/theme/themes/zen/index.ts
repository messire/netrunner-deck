/**
 * Zen — ink on paper (ZEN-02 #28). Two variants painted on their own: Zen Dark is charcoal
 * ink with ivory text, Zen Light is rice paper with dark ink. Each has its own palette; the
 * tokens below name the same roles in both and read that palette, so a role means one thing
 * in both modes without one variant being the inversion of the other.
 *
 * Thematic accents (vermilion of the seal, sage, ochre) are kept apart from the semantic state
 * colours (danger is a carmine, not the seal's vermilion; success a moss, warning an ochre
 * deeper than the decorative one), so a screen never says "error" with a decoration colour.
 *
 * Brushwork comes from the contract's brush slots (src/theme/contract.ts › brush): masks and
 * strokes are fixed pictures generated once (scripts/zen-art), never geometry made per render.
 * Strokes are coloured per variant from strokes.ts as `data:` SVGs.
 */
import { quickhackArt } from "../../quickhackIcons";
import type { ThemeFamily, ThemeVariant, Tokens } from "../../contract";
import { DECK_PAGE, DECK_TYPE, NO_BRUSH } from "../../shared";
import { ruleBar, ruleSide, strokeActive, strokeHeading, type StrokeShape } from "./strokes";
import { ruleConnector, ruleTab } from "./lines";

/** Every colour a variant uses, by name; both palettes have the same names. */
interface Inks {
  "paper-0": string; "paper-1": string; "paper-2": string; "paper-3": string; "paper-4": string; "paper-field": string;
  ink: string; "ink-strong": string; "ink-soft": string; "ink-dim": string; "ink-faint": string; "ink-wash": string; "on-fill": string;
  rule: string; "rule-soft": string; "rule-field": string; "rule-quiet": string; "rule-stroke": string;
  vermilion: string; "vermilion-deep": string; "vermilion-ink": string; "vermilion-soft": string; "vermilion-wet": string; "vermilion-pressed": string;
  carmine: string; "carmine-ink": string; moss: string; "moss-ink": string; sage: string; "sage-ink": string; ochre: string; "ochre-ink": string;
  indigo: string; "indigo-ink": string; plum: string; umber: string; shade: string;
  focus: string; selection: string; "on-tint-accent": string; "on-tint-danger": string; "on-tint-success": string; "on-tint-warning": string;
  "t-bg": string; "t-fg": string; "t-cursor": string; "t-cursor-ink": string; "t-sel": string;
  "t-black": string; "t-red": string; "t-green": string; "t-yellow": string; "t-blue": string; "t-magenta": string; "t-cyan": string; "t-white": string;
  "t-br-black": string; "t-br-red": string; "t-br-green": string; "t-br-yellow": string; "t-br-blue": string; "t-br-magenta": string;
  "t-br-cyan": string; "t-br-white": string; "t-user": string; "t-agent": string;
}
type Ink = keyof Inks;

const DARK: Inks = {
  "paper-0": "#1f1d1a", "paper-1": "#24211d", "paper-2": "#2c2924", "paper-3": "#353029", "paper-4": "#3e3830", "paper-field": "#1a1816",
  ink: "#e9e0cf", "ink-strong": "#f4ecdc", "ink-soft": "#b3a893", "ink-dim": "#c8bda8", "ink-faint": "#8b8273", "ink-wash": "#e9e0cf", "on-fill": "#f6eee0",
  rule: "#4a443b", "rule-soft": "#3a352e", "rule-field": "#7a7163", "rule-quiet": "#958a76", "rule-stroke": "#8a8070",
  vermilion: "#a8462f", "vermilion-deep": "#963d2a", "vermilion-ink": "#e08466", "vermilion-soft": "#c9654a", "vermilion-wet": "#8a3623", "vermilion-pressed": "#6b2919",
  carmine: "#d9574d", "carmine-ink": "#ec8478", moss: "#9fb582", "moss-ink": "#b4c99a", sage: "#8ea38a", "sage-ink": "#8ea38a", ochre: "#d8a657", "ochre-ink": "#e6bd78",
  indigo: "#8fa9b8", "indigo-ink": "#a9c0cc", plum: "#b490a0", umber: "#a98c6c", shade: "#0b0a09",
  focus: "#e6c98f", selection: "#5a4636", "on-tint-accent": "#f5c6b4", "on-tint-danger": "#f8c1b8", "on-tint-success": "#d6e6c4", "on-tint-warning": "#f7e6c8",
  "t-bg": "#1a1816", "t-fg": "#e6dccb", "t-cursor": "#e08466", "t-cursor-ink": "#1a1816", "t-sel": "#4a3a2e",
  "t-black": "#2c2924", "t-red": "#d9574d", "t-green": "#9fb582", "t-yellow": "#d8a657", "t-blue": "#8fa9b8", "t-magenta": "#b490a0", "t-cyan": "#8ab3a6", "t-white": "#d6ccba",
  "t-br-black": "#7d7466", "t-br-red": "#ec8478", "t-br-green": "#b4c99a", "t-br-yellow": "#e6bd78", "t-br-blue": "#a9c0cc", "t-br-magenta": "#c9a6b5",
  "t-br-cyan": "#a3c8bb", "t-br-white": "#f4ecdc", "t-user": "#e6bd78", "t-agent": "#b4c99a",
};

const LIGHT: Inks = {
  "paper-0": "#f3ebdb", "paper-1": "#efe6d4", "paper-2": "#e7dcc8", "paper-3": "#ddd1bb", "paper-4": "#d3c6ae", "paper-field": "#f8f3e8",
  ink: "#2a2520", "ink-strong": "#1a1612", "ink-soft": "#685d50", "ink-dim": "#574d42", "ink-faint": "#857a6b", "ink-wash": "#3a3128", "on-fill": "#fbf6ec",
  rule: "#cfc1a8", "rule-soft": "#ddd0b8", "rule-field": "#8f8372", "rule-quiet": "#7f7363", "rule-stroke": "#7a6f62",
  vermilion: "#a8412b", "vermilion-deep": "#9a3a28", "vermilion-ink": "#983522", "vermilion-soft": "#c0654d", "vermilion-wet": "#883221", "vermilion-pressed": "#682517",
  carmine: "#a82c2c", "carmine-ink": "#9e2828", moss: "#4c6a3a", "moss-ink": "#435f33", sage: "#6b7f62", "sage-ink": "#526549", ochre: "#b8792a", "ochre-ink": "#8a4f10",
  indigo: "#3d5d74", "indigo-ink": "#355369", plum: "#7a4f62", umber: "#7b6146", shade: "#3c2d1e",
  focus: "#a86a1c", selection: "#e3c7a6", "on-tint-accent": "#621c0e", "on-tint-danger": "#6c1616", "on-tint-success": "#2a3d1f", "on-tint-warning": "#5e360a",
  "t-bg": "#f6f0e3", "t-fg": "#2a2520", "t-cursor": "#a33c26", "t-cursor-ink": "#f6f0e3", "t-sel": "#e3cfb2",
  "t-black": "#2a2520", "t-red": "#a82c2c", "t-green": "#4c6a3a", "t-yellow": "#8a5a12", "t-blue": "#3d5d74", "t-magenta": "#7a4f62", "t-cyan": "#3f6c66", "t-white": "#968b7c",
  "t-br-black": "#685d50", "t-br-red": "#c0493b", "t-br-green": "#5f8048", "t-br-yellow": "#a86e1e", "t-br-blue": "#4f7591", "t-br-magenta": "#94627a",
  "t-br-cyan": "#4f857d", "t-br-white": "#574d42", "t-user": "#8a4f10", "t-agent": "#435f33",
};

const asset = (name: string) => `url("${new URL(`../../../assets/zen/${name}`, import.meta.url).href}")`;

/** A stroke from strokes.ts as a `data:` SVG in one colour (the alpha of each piece is its opacity). */
const strokeOf = (s: StrokeShape, colour: string, alpha = 1) => {
  const paths = s.paths.map(([d, o]) => `<path d='${d}' fill='${colour}' fill-opacity='${+(o * alpha).toFixed(2)}' fill-rule='evenodd'/>`).join("");
  const svg = `<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 ${s.w} ${s.h}' preserveAspectRatio='none'>${paths}</svg>`;
  return `url("data:image/svg+xml,${svg.replace(/#/g, "%23").replace(/</g, "%3C").replace(/>/g, "%3E")}")`;
};

/**
 * The three-part brush of «Path of the Ronin» (#54, #55) as a whole `mask` value: where the brush
 * lands (`head` px), an even stretch of any width, where it lifts (`tail` px, dry bristles). The
 * ends keep their shape at any width; the label stays on the dense part.
 */
const brush = (head: number, tail: number) => [
  `${asset("mask-brush-head.svg")} left top/${head}px 100% no-repeat`, `${asset("mask-brush-tail.svg")} right top/${tail}px 100% no-repeat`,
  `${asset("mask-brush-body.svg")} ${head - 1}px top/calc(100% - ${head + tail - 2}px) 100% no-repeat`,
].join(",");

/** The same brush without its end: a region's title, whose tail is a part of its own (`panel-title-tail-mask`). */
const stroke = (head: number) => `${asset("mask-brush-head.svg")} left top/${head}px 100% no-repeat,${asset("mask-brush-body.svg")} ${head - 1}px top/calc(100% - ${head - 1}px) 100% no-repeat`;

/** A fill's mask: an even centre, a dry, ragged band `px` wide along each edge (whole `mask` value). */
const edges = (px: number) => [
  `${asset("mask-edge-top.svg")} left top/100% ${px}px no-repeat`, `${asset("mask-edge-bottom.svg")} left bottom/100% ${px}px no-repeat`,
  `${asset("mask-edge-left.svg")} left top/${px}px 100% no-repeat`, `${asset("mask-edge-right.svg")} right top/${px}px 100% no-repeat`,
  `linear-gradient(#fff,#fff) center/calc(100% - ${2 * px - 4}px) calc(100% - ${2 * px - 4}px) no-repeat`,
].join(",");
/** A rim's mask: a broken brush line `h` px high along the top and bottom, `v` px wide down the sides (whole `mask` value). */
const rims = (h: number, v: number) => [
  `${asset("mask-rim-h.svg")} left top/100% ${h}px no-repeat`, `${asset("mask-rim-h.svg")} left bottom/100% ${h}px no-repeat`,
  `${asset("mask-rim-v.svg")} left top/${v}px 100% no-repeat`, `${asset("mask-rim-v.svg")} right top/${v}px 100% no-repeat`,
].join(",");

function variant(mode: "dark" | "light", hex: Inks): ThemeVariant {
  const withAlpha = new Set<Ink>();
  const p = (h: Ink) => `var(--p-${h})`;
  const a = (h: Ink, alpha: string) => { withAlpha.add(h); return `rgba(var(--p-${h}-rgb),${alpha})`; };
  const channels = (h: string) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16)).join(",");
  const dark = mode === "dark";
  // Shadows on paper are warm and short; on charcoal they are deeper.
  const drop = (y: number, blur: number, alpha: string) => `0 ${y}px ${blur}px ${a("shade", alpha)}`;
  const s = dark ? [".45", ".5", ".55"] : [".14", ".18", ".22"];

  const tokens: Tokens = {
    // surface: paper of the variant; translucent ones let the washi through
    "surface-app": p("paper-0"),
    "surface-panel": p("paper-1"),
    "surface-field": p("paper-field"),
    "surface-control": p("paper-2"),
    "surface-chrome": a("paper-1", ".9"),
    "surface-tabstrip": "transparent",
    "surface-side-panel": a("paper-1", ".55"),
    "surface-terminal": a("t-bg", ".82"),
    "surface-plate-soft": a("paper-2", ".62"),
    "surface-plate-quiet": a("paper-2", ".45"),
    "surface-code": a("paper-field", ".85"),
    "surface-code-detail": a("paper-field", ".7"),
    "surface-well": a("ink", dark ? ".04" : ".035"),
    "surface-well-strong": a("ink", dark ? ".07" : ".06"),
    "surface-media": a("ink", ".08"),
    "surface-banner-danger": a("carmine", ".14"),
    "surface-badge": p("paper-3"),
    "surface-tint": a("ink", ".025"),
    // overlay
    "overlay-scrim": a("shade", dark ? ".66" : ".32"),
    "overlay-scrim-soft": a("shade", dark ? ".5" : ".22"),
    "overlay-scrim-strong": a("shade", dark ? ".82" : ".5"),
    "overlay-drop": a("paper-0", ".82"),
    "overlay-wash-side": a("paper-1", ".5"),
    "overlay-wash-main": a("paper-0", ".5"),
    "overlay-wash-page": a("paper-0", ".88"),
    "backdrop-dot": "transparent",
    // text
    "text-default": p("ink"),
    "text-muted": p("ink-soft"),
    "text-dim": p("ink-dim"),
    "text-accent": p("vermilion-ink"),
    "text-label": p("ochre-ink"),
    "text-heading": p("ink-strong"),
    "text-figure": p("ink-dim"),
    "text-highlight": p("vermilion-ink"),
    "text-on-highlight": p("on-fill"),
    "text-on-brand": p("on-fill"),
    "text-on-danger": dark ? p("paper-field") : p("on-fill"),
    "text-on-selected": p("on-fill"),
    "text-on-selected-muted": a("on-fill", ".86"),
    "text-on-solid": dark ? p("paper-field") : p("on-fill"),
    "text-on-attention": dark ? p("paper-field") : p("ink-strong"),
    "text-danger": p("carmine-ink"),
    "text-danger-control": p("carmine-ink"),
    "text-warning": p("ochre-ink"),
    "text-success": p("moss-ink"),
    "text-link": p("indigo-ink"),
    "text-link-hover": p("vermilion-ink"),
    "text-code-output": p("ink-dim"),
    "text-inactive-card": p("ink-soft"),
    "text-placeholder": p("ink-soft"),
    // line: hairlines that remain are quiet; the painted rules come from the brush slots
    "line-default": p("rule"),
    "line-subtle": p("rule-soft"),
    "line-field": p("rule-field"),
    "line-accent": p("rule-stroke"),
    "line-quiet": p("rule-quiet"),
    "line-brand": p("vermilion-soft"),
    "line-highlight": p("vermilion-ink"),
    "line-muted": p("ink-faint"),
    "line-frame": a("rule-stroke", ".45"),
    "line-frame-hover": p("rule-stroke"),
    "line-selected": p("vermilion-soft"),
    // accent: vermilion is the theme's, the rest are states
    "accent-primary": p("vermilion-ink"),
    "accent-brand": p("vermilion"),
    "accent-highlight": p("vermilion-deep"),
    "danger": p("carmine"),
    "danger-bg": a("carmine", ".14"),
    "warning": p("ochre"),
    "warning-bg": a("ochre", ".08"),
    "success": p("moss"),
    "info": p("indigo"),
    "attention": p("ochre"),
    // interactive
    "interactive-hover-bg": a("ink", ".07"),
    "interactive-hover-bg-soft": a("ink", ".055"),
    "interactive-hover-bg-faint": a("ink", ".04"),
    "interactive-hover-chrome": a("ink", ".08"),
    "interactive-hover-mix": p("ink-strong"),
    "interactive-press-mix": p("paper-0"),
    "focus-ring": p("focus"),
    "focus-field": p("vermilion-soft"),
    "focus-field-attention": p("ochre"),
    "selected-marker": p("vermilion-soft"),
    "checked-on": p("moss"),
    "checked-off": p("ink-faint"),
    "check-accent": p("vermilion-ink"),
    "invalid": p("carmine-ink"),
    "selection-text-bg": a("selection", dark ? ".85" : ".9"),
    "scrollbar-thumb": p("rule"),
    "scrollbar-thumb-hover": p("rule-quiet"),
    "opacity-disabled": ".42",
    // status: ink prints in state colours
    "status-run-working": p("moss"),
    "status-run-working-soft": p("sage-ink"),
    "status-run-blocked": p("ochre"),
    "status-run-blocked-emphasis": p("vermilion-soft"),
    "status-run-idle": p("ink-faint"),
    "status-run-idle-faint": dark ? p("ink-faint") : p("ink-soft"),
    "status-run-idle-soft": p("ink-soft"),
    "status-run-recent": p("ochre-ink"),
    "status-run-shell": p("indigo"),
    "status-daemon-running": p("indigo"),
    "status-daemon-done": p("moss-ink"),
    "status-daemon-failed": p("carmine-ink"),
    "status-daemon-stopped": p("ochre-ink"),
    "status-daemon-default": p("ink-soft"),
    "status-link-online": p("moss"),
    "status-link-connecting": p("ochre"),
    "status-link-degraded": p("umber"),
    "status-link-offline": p("carmine"),
    "status-link-off": p("ink-faint"),
    "status-link-new": p("indigo"),
    "status-quota-q0": p("sage"),
    "status-quota-q1": p("moss"),
    "status-quota-q2": p("ochre"),
    "status-quota-q3": p("vermilion-ink"),
    "quota-segment-off": a("ink", dark ? ".19" : ".17"),
    "status-sync-conflict": p("carmine-ink"),
    "status-sync-here": p("indigo"),
    "status-sync-there": p("ochre-ink"),
    "status-sync-new": p("moss-ink"),
    "status-sync-deleted": p("umber"),
    "status-sync-same": p("ink-soft"),
    "status-sync-summary": p("ochre-ink"),
    "status-step-default": p("indigo"),
    "status-step-ok": p("moss-ink"),
    "status-step-running": p("ochre-ink"),
    "status-step-error": p("carmine-ink"),
    "status-update-default": p("indigo"),
    "status-update-pending": p("ochre-ink"),
    "status-update-restored": p("moss-ink"),
    "status-update-failed": p("carmine-ink"),
    "status-git-behind": p("ochre-ink"),
    "status-git-ahead": p("indigo"),
    "status-archive-active": p("indigo"),
    "status-archive-restored": p("moss-ink"),
    "status-archive-failed": p("ochre-ink"),
    "status-archive-pending": p("ink-soft"),
    "status-file-uploading": p("ochre-ink"),
    "status-file-error": p("carmine-ink"),
    // entity
    "entity-repo": p("ink-strong"),
    "entity-worktree": p("sage-ink"),
    "entity-session": p("vermilion-ink"),
    "entity-pane": p("umber"),
    "entity-shell": p("ink-soft"),
    "entity-personal": p("ochre-ink"),
    "entity-agent": p("moss-ink"),
    "entity-user": p("ochre-ink"),
    "entity-branch": p("vermilion-ink"),
    "entity-skill": p("moss-ink"),
    "entity-command": p("plum"),
    // typography: a brush-like serif for headings, Golos for reading, JetBrains Mono for code
    "font-display": '"Shippori Mincho","Kurale","Yu Mincho","Hiragino Mincho ProN",Georgia,serif',
    "font-text": '"Golos Text Variable","Segoe UI",sans-serif',
    "font-mono": '"JetBrains Mono Variable","Cascadia Mono",monospace',
    "font-fault": "Consolas,monospace",
    "weight-display": "600",
    "case-display": "uppercase",
    "weight-medium": "500",
    "weight-strong": "600",
    "weight-control": "600",
    "weight-heavy": "700",
    "weight-extra": "700",
    "weight-black": "800",
    "tracking-fine": "0px",
    "tracking-meta": ".2px",
    "tracking-control": ".3px",
    "tracking-label": ".3px",
    "tracking-heading": ".5px",
    "tracking-display": ".6px",
    "tracking-wide": "1px",
    "border-hairline": "1px",
    "border-marker": "1.5px",
    "border-bar": "2px",
    "radius-inline": "3px",
    "radius-block": "4px",
    "radius-tile": "6px",
    "radius-media": "8px",
    // elevation
    "shadow-menu": drop(8, 24, s[0]),
    "shadow-dialog": drop(18, 40, s[1]),
    "shadow-popover": drop(6, 22, s[0]),
    "shadow-badge": drop(1, 3, s[0]),
    "glow-accent-soft": "transparent",
    "glow-media": "transparent",
    "glow-brand": "transparent",
    // tree: active session is a translucent ink stroke, worktrees lighter plates
    "run-fill-selected": p("vermilion-deep"),
    // panels
    "command-card-line": a("rule-stroke", ".45"),
    "command-card-line-personal": a("ochre", ".55"),
    "drop-target-fill": a("ochre", ".14"),
    "progress-track": a("ink", ".1"),
    "tag-fill": dark ? a("paper-3", ".85") : a("ink", ".05"),
    "tag-line": "transparent",
    "tag-count": p("ink-dim"),
    // chat: soft ink fills, no hard rims
    "chat-agent-rim": a("sage", ".45"),
    "chat-agent-fill": a("ink", dark ? ".05" : ".045"),
    "chat-user-rim": a("ochre", ".45"),
    "chat-user-fill": a("ochre", dark ? ".08" : ".1"),
    "chat-tool-rim": a("rule-stroke", ".35"),
    "chat-tool-fill": a("ink", ".035"),
    "chat-compact-fill": a("indigo", ".08"),
    "chat-question": p("vermilion-ink"),
    "chat-question-bg": a("vermilion-soft", ".06"),
    "chat-question-bg-hover": a("vermilion-soft", ".12"),
    "chat-blocked-bg": a("ochre", ".08"),
    "chat-prompt": p("vermilion-ink"),
    "chat-thumb-line": a("ink", ".15"),
    "chat-chip-line": a("ink", ".22"),
    "chat-badge-line": a("ink", ".28"),
    "code-inline-bg": a("ink", ".07"),
    "code-inline-line": "transparent",
    "composer-code-mark": a("ink", ".08"),
    // the chat's field (#55): paper, a thin broken brush line round it
    "composer-field": `${strokeOf(ruleBar, hex["rule-stroke"], 0.75)} left top/100% 3px no-repeat,${strokeOf(ruleBar, hex["rule-stroke"], 0.6)} right bottom/96% 3px no-repeat,${strokeOf(ruleSide, hex["rule-stroke"], 0.7)} left top/2px 100% no-repeat,${strokeOf(ruleSide, hex["rule-stroke"], 0.55)} right top/2px 100% no-repeat,${a("paper-field", dark ? ".7" : ".75")}`,
    "composer-code-ring": a("ink", ".18"),
    "diff-add-text": p("moss-ink"),
    "diff-add-bg": a("moss", ".1"),
    "diff-del-text": p("carmine-ink"),
    "diff-del-bg": a("carmine", ".09"),
    "xterm-bubble-agent-fill": a("sage", ".12"),
    "xterm-bubble-user-fill": a("ochre", ".12"),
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
    "term-font": '"JetBrains Mono Variable", "Cascadia Mono", Consolas, monospace',
    // Paper needs xterm to keep raw CLI colours readable; charcoal reads them as they are.
    "term-min-contrast": dark ? "1" : "4.5",
    // effects: none of the cyberpunk ones; the values are inert in case a layer is drawn
    "fx-channel-a": "transparent",
    "fx-channel-b": "transparent",
    "fx-slice-title": p("ink"),
    "fx-slice-a": "transparent",
    "fx-slice-b": "transparent",
    "fx-slice-c": "transparent",
    "fx-flash": "transparent",
    "fx-void": p("paper-0"),
    "fx-scan-light": "transparent",
    "fx-reveal-sweep": "transparent",
    "fx-title-fringe": "none",
    "fx-title-fringe-hot": "none",
    "fx-slice-fringe": "none",
    "fx-scanlines": "none",
    "fx-scanlines-hot": "none",
    "fx-badge-glow": "transparent",
    // shape: no chamfers or slants; brush masks give the edges
    "cut-control": "0px",
    "cut-control-small": "0px",
    "cut-message": "0px",
    "cut-state": "0px",
    "cut-state-mark": "0px",
    "cut-row": "0px",
    "cut-panel": "0px",
    "slant-tab": "0px",
    "slant-segment": "0px",
    // decoration: "The ronin's way" (#44), one picture per panel and mode, the ensō as the working glyph:
    // bamboo on the left, the ronin before the mountains in the middle (sun by day, moon by night),
    // the pagoda among pines on the right (its windows lit at night)
    "backdrop-pattern": "none",
    "backdrop-side": asset(`bg-left-${mode}.jpg`),
    "backdrop-main": asset(`bg-center-${mode}.jpg`),
    "backdrop-aside": asset(`bg-right-${mode}.jpg`),
    "glyph-working": asset(`enso-${mode}.webp`),
    // quota bar: discrete flat-brush prints
    "chart-fill": p("vermilion-ink"),
    "chart-empty": a("ink", dark ? ".13" : ".1"),
    "chart-mark": p("ink-strong"),
    "quota-segment": "9px",
    "quota-gap": "3px",
    "quota-segment-min": "6px",
    "quota-height": "10px",
    "quota-height-compact": "6px",
    "quota-glow": "0",
    // the ensō (#56): an open ring of the brush, the active arc in the quota colours over a quiet trace
    "quota-enso": asset("mask-enso.svg"),
    "quota-enso-size": "44px",
    "quota-enso-track": a("ink", dark ? ".16" : ".13"),
    // type: Deck's scale; the serif runs a touch larger for names and headings
    ...DECK_TYPE,
    ...DECK_PAGE,
    "size-heading": "14px",
    "size-heading-large": "15px",
    "size-title": "16px",
    "size-name": "13.5px",
    "size-name-large": "15px",
    "leading-message": "1.6",
    // brush
    // the selected run (#55): a wide vermilion stroke, dry at its right end; the dry part is
    // shorter than the row's padding, so the kind at the right stands on full ink (#32)
    // under text an even wash, dry brush only round its edges; the rim a separate broken line
    "mask-message": edges(12),
    "mask-message-rim": rims(3, 5),
    "mask-step": edges(8),
    "mask-step-rim": rims(2, 3),
    "mask-mark": asset("mask-mark.svg"),
    "mask-mark-frame": asset("mask-mark.svg"),
    "mask-segment": asset("mask-segment.svg"),
    "mask-segment-2": asset("mask-segment-2.svg"),
    "mask-segment-3": asset("mask-segment-3.svg"),
    "rule-side": strokeOf(ruleSide, hex["rule-stroke"]),
    "rule-side-width": "3px",
    "rule-bar": strokeOf(ruleBar, hex["rule-stroke"]),
    "rule-bar-width": "4px",
    "stroke-heading": strokeOf(strokeHeading, hex["rule-stroke"]),
    "stroke-heading-height": "5px",
    "stroke-active": strokeOf(strokeActive, hex["vermilion-soft"]),
    "stroke-active-height": "4px",
    // a short flourish under the current tab and filter, thinning to the right (#55)
    "stroke-active-width": "58%",
    "tab-current-fill": "transparent",
    "tab-current-ink": p("vermilion-ink"),
    "view-current-fill": "transparent",
    "view-current-ink": p("vermilion-ink"),
    // the open tool of the right strip: a strip of ink towards its panel
    "dock-current-fill": `${strokeOf(ruleSide, hex["ink-strong"])} left center/6px 100% no-repeat,${a("ink", ".07")}`,
    "dock-current-ink": p("ink-strong"),
    "chat-question-line": "transparent",
    // placed exactly as Netrunner's pictures: fixed to the window, sides 33.334vw wide, the centre covering
    "backdrop-side-place": NO_BRUSH["backdrop-side-place"],
    "backdrop-main-place": NO_BRUSH["backdrop-main-place"],
    "backdrop-aside-place": NO_BRUSH["backdrop-aside-place"],
    // no mist layer over the pictures
    "backdrop-aside-mist": NO_BRUSH["backdrop-aside-mist"],
    "backdrop-aside-mist-height": NO_BRUSH["backdrop-aside-mist-height"],
    "motion-blink": "2.6s ease-in-out infinite",
    // marks (ZEN-FIX): seals for the views, brush arrows and connectors, open outlines, state shapes, paper dialogs
    "view-glyph": '""',
    "seal-deck": asset("seal-deck.svg"),
    "seal-loadout": asset("seal-loadout.svg"),
    "seal-uplink": asset("seal-uplink.svg"),
    "seal-archive": asset("seal-archive.svg"),
    "seal-telemetry": asset("seal-telemetry.svg"),
    "seal-size": "15px",
    "seal-lift": "-2px",
    "seal-ink": dark ? p("vermilion-soft") : p("vermilion"),
    "arrow-clip": "none",
    "arrow-clip-filter": "none",
    "mask-arrow": asset("mask-arrow.svg"),
    "mask-arrow-filter": asset("mask-arrow-filter.svg"),
    "text-accent-on-tint": p("on-tint-accent"),
    "text-danger-on-tint": p("on-tint-danger"),
    "text-success-on-tint": p("on-tint-success"),
    "text-warning-on-tint": p("on-tint-warning"),
    "mask-state-working": asset("mask-state-working.svg"),
    "mask-state-blocked": asset("mask-state-blocked.svg"),
    "mask-state-recent": asset("mask-state-recent.svg"),
    "mask-state-idle": asset("mask-state-idle.svg"),
    "mask-state-shell": asset("mask-state-shell.svg"),
    "state-mark-border": "0px",
    "state-ink": "1",
    "cell-frame-weight": "0",
    "cell-frame-weight-hover": ".6",
    "status-run-idle-label": p("ink-soft"),
    "status-run-blocked-label": p("vermilion-ink"),
    // the tree's state mark keeps Zen's brush mark (#40 slots)
    "tree-mark-working": "var(--mask-state-working)",
    "tree-mark-blocked": "var(--mask-state-blocked)",
    "tree-mark-idle": "var(--mask-state-idle)",
    "tree-mark-shell": "var(--mask-state-shell)",
    "tree-mark-border": "0px",
    "tree-mark-ink": "1",
    "tab-overlap": "0px",
    "tab-fill": a("ink", dark ? ".035" : ".03"),
    "tab-fill-hover": a("ink", dark ? ".075" : ".065"),
    "rule-tab": strokeOf(ruleTab, hex["rule-stroke"], 0.8),
    "rule-tab-width": "3px",
    "dialog-frame": "transparent",
    "dialog-paper": `${asset(`washi-${mode}.jpg`)} left top/512px auto repeat,${p("paper-1")}`,
    // ragged left and right sides of the paper, solid between them
    "mask-dialog": `${asset("mask-paper-left.svg")} left top/10px 100% no-repeat,${asset("mask-paper-right.svg")} right top/10px 100% no-repeat,linear-gradient(#fff,#fff) center/calc(100% - 16px) 100% no-repeat`,
    "dialog-seal": asset(`seal-${mode}.webp`),
    "dialog-seal-size": "18px",
    "scroll-edge": `0 0 7px 1px ${a("shade", dark ? ".7" : ".35")}`,
    // level 1: a sheet of paper, ragged at its sides, closed by a brush line
    "panel-inset": "8px",
    "panel-gap": "10px",
    "panel-pad-x": "10px",
    "panel-pad-bottom": "12px",
    "panel-fill": a("paper-field", dark ? ".78" : ".84"),
    "panel-mask": `${asset("mask-paper-left.svg")} left top/10px 100% no-repeat,${asset("mask-paper-right.svg")} right top/10px 100% no-repeat,linear-gradient(#fff,#fff) center/calc(100% - 16px) 100% no-repeat`,
    "panel-head-height": "26px",
    "dialog-band": "0px",
    "panel-line": "transparent",
    "panel-frame": "var(--stroke-heading) center bottom/calc(100% - 20px) var(--stroke-heading-height) no-repeat",
    "panel-head-line": "transparent",
    "panel-head-fill": "transparent",
    "panel-hatch": "none",
    // level 2: calm rows, no brush; a wash of ink under the pointer, a short cinnabar seal at the left of the choice
    "row-fill": "transparent",
    "row-fill-hover": a("ink", dark ? ".08" : ".07"),
    "row-fill-selected": a("vermilion-soft", dark ? ".2" : ".15"),
    "row-line": "transparent",
    "row-line-selected": "transparent",
    "row-edge": dark ? p("vermilion-soft") : p("vermilion"),
    "row-edge-width": "4px",
    "row-edge-height": "16px",
    "row-ink-selected": p("on-tint-accent"),
    "line-divider": p("rule"),
    "choice-fill": a("vermilion-soft", dark ? ".24" : ".16"),
    "choice-line": dark ? p("vermilion-soft") : p("vermilion"),
    "choice-ink": p("on-tint-accent"),
    // Path of the Ronin (#54): the title on a horizontal stroke of ink about two thirds of the panel,
    // milky letters on black ink by day, dark letters on a pale stroke by night; a calligraphic face
    // with Cyrillic; the panel's seal after it
    "panel-title-fill": p("ink-strong"),
    "panel-title-ink": p("paper-0"),
    "panel-title-slant": "0px",
    "panel-title-pad": "17px",
    "panel-title-mask": stroke(34),
    "panel-title-tail-mask": `${asset("mask-brush-tail.svg")} 0 0/100% 100% no-repeat`,
    "panel-title-grow": "2",
    "panel-title-tail": "52px",
    "panel-title-font": '"Kurale","Shippori Mincho","Yu Mincho",Georgia,serif',
    "panel-title-size": "15px",
    "panel-title-weight": "400",
    "panel-seal-runs": asset("seal-runs.svg"),
    "panel-seal-identities": asset("seal-identities.svg"),
    "panel-seal-map": asset("seal-map.svg"),
    "panel-seal-size": "15px",
    // KeyButton (#38, #55): a short vermilion stroke, a light SEND on it, ENTER as a paper hanko
    "key-height": "26px",
    "key-cut": "0px",
    "key-line": p("vermilion-deep"),
    "key-fill": p("vermilion"),
    // a wetter, darker stroke under the pointer, darker still while pressed (#38)
    "key-fill-hover": p("vermilion-wet"),
    "key-fill-pressed": p("vermilion-pressed"),
    "key-label": p("on-fill"),
    "key-cap-fill": p("paper-field"),
    "key-cap-ink": p("ink-strong"),
    "key-mask": brush(24, 30),
    "key-cap-cut": "0px",
    "key-cap-mask": asset("mask-key-cap.svg"),
    "key-cap-tilt": "-2deg",
  };

  return {
    palette: { ...hex, ...Object.fromEntries([...withAlpha].map((h) => [`${h}-rgb`, channels(hex[h])])) },
    tokens,
    // Calm: ink seeps, mist clears, the ensō draws itself, a critical state pulses softly. No glitch, glow, scan or reveal sweep.
    motion: { glitch: false, breathe: false, glow: false, scan: false, pulse: true, reveal: false, cycle: true, ink: true, drift: true, scroll: true },
  };
}

/** #60: the icons are traced from the owner's drawings (branch assets/quickhack-icons-v1). */
const quickhacks = quickhackArt("none", (name) => new URL(`../../../assets/quickhacks/zen/${name}.svg`, import.meta.url).href);

export const zen: ThemeFamily = { id: "zen", name: "Zen", quickhacks, variants: { dark: variant("dark", DARK), light: variant("light", LIGHT) } };
