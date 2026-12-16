/**
 * The terminal's look from the theme (TH-04 #20): the adapter from a theme
 * variant to xterm's options, and the switch that keeps every open terminal in
 * step with the shown variant.
 *
 * xterm paints its cells itself (DOM renderer: inline styles and generated
 * classes), so it cannot read CSS custom properties: the values are resolved
 * here from the `term-*` tokens (contract.ts, group `terminal`) and handed over
 * as `ITheme`, `fontFamily` and `minimumContrastRatio`. Raw CLI output is never
 * touched: the ANSI colours are the palette a program asks for by number, and
 * 256-colour / truecolor output stays exactly what the program wrote.
 */
import type { ITheme } from "@xterm/xterm";
import type { ThemeVariant, TokenName } from "./contract";
import { resolveToken } from "./engine";

/** Every `ITheme` field Deck sets, and the token it comes from. */
export const TERMINAL_COLOURS = {
  background: "term-background",
  foreground: "term-foreground",
  cursor: "term-cursor",
  cursorAccent: "term-cursor-accent",
  selectionBackground: "term-selection",
  black: "term-black",
  red: "term-red",
  green: "term-green",
  yellow: "term-yellow",
  blue: "term-blue",
  magenta: "term-magenta",
  cyan: "term-cyan",
  white: "term-white",
  brightBlack: "term-bright-black",
  brightRed: "term-bright-red",
  brightGreen: "term-bright-green",
  brightYellow: "term-bright-yellow",
  brightBlue: "term-bright-blue",
  brightMagenta: "term-bright-magenta",
  brightCyan: "term-bright-cyan",
  brightWhite: "term-bright-white",
} as const satisfies Partial<Record<keyof ITheme, TokenName>>;

export type TerminalColourField = keyof typeof TERMINAL_COLOURS;

/** What a terminal looks like in one variant. */
export interface TerminalLook {
  theme: Required<Pick<ITheme, TerminalColourField>>;
  fontFamily: string;
  minimumContrastRatio: number;
  /** SGR sequences Deck puts before the dialogue text it frames (`\x1b[38;2;r;g;bm`). */
  dialogue: { user: string; agent: string };
}

const HEX = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i;

/** `#rgb` / `#rrggbb` → [r, g, b]; anything else is refused (xterm and SGR need an opaque colour). */
export function rgbOf(colour: string): [number, number, number] {
  const m = HEX.exec(colour.trim());
  if (!m) throw new Error(`terminal colour ${colour} is not #rgb or #rrggbb`);
  const h = m[1].length === 3 ? [...m[1]].map((c) => c + c).join("") : m[1];
  return [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16)) as [number, number, number];
}

/** The 24-bit foreground SGR of an opaque colour. */
export const sgrForeground = (colour: string) => `\x1b[38;2;${rgbOf(colour).join(";")}m`;

/** The adapter: a variant's `term-*` tokens, resolved through its palette and other tokens. */
export function terminalLook(v: ThemeVariant): TerminalLook {
  const theme = {} as TerminalLook["theme"];
  for (const [field, token] of Object.entries(TERMINAL_COLOURS) as [TerminalColourField, TokenName][]) {
    const value = resolveToken(v, token).trim();
    rgbOf(value); // opaque hex only: refuse anything xterm would have to guess
    theme[field] = value;
  }
  const ratio = Number(resolveToken(v, "term-min-contrast"));
  return {
    theme,
    fontFamily: resolveToken(v, "term-font").trim(),
    minimumContrastRatio: Number.isFinite(ratio) && ratio >= 1 ? Math.min(21, ratio) : 1,
    dialogue: { user: sgrForeground(resolveToken(v, "term-dialogue-user")), agent: sgrForeground(resolveToken(v, "term-dialogue-agent")) },
  };
}

/** The part of an xterm `Terminal` the switch touches: its options, nothing else. */
export interface ThemedTerminal {
  options: { theme?: ITheme; fontFamily?: string; minimumContrastRatio?: number };
}

/**
 * Puts a look on terminals in place: only the options that differ are set, so
 * xterm repaints its cells from the new palette and keeps the buffer, the
 * scrollback, the selection, the cursor and the focus. Never disposes or
 * re-creates anything. Returns whether the font changed (the cell size may
 * then change: the caller refits).
 */
export function applyTerminalLook(terms: ThemedTerminal[], look: TerminalLook): { fontChanged: boolean } {
  let fontChanged = false;
  for (const term of terms) {
    const o = term.options;
    const cur = o.theme as Record<string, unknown> | undefined;
    if (!cur || (Object.keys(look.theme) as TerminalColourField[]).some((k) => cur[k] !== look.theme[k])) o.theme = { ...look.theme };
    if (o.minimumContrastRatio !== look.minimumContrastRatio) o.minimumContrastRatio = look.minimumContrastRatio;
    if (o.fontFamily !== look.fontFamily) { o.fontFamily = look.fontFamily; fontChanged = true; }
  }
  return { fontChanged };
}

/**
 * A dialogue line as TerminalView writes it: the speaker's tint, the padding in
 * palette colour 16 (its own DOM class, so a selection skips it), the tint again,
 * the text, default foreground. Defined here so the recolouring below knows it.
 */
export const PAD_SGR = "\x1b[38;5;16m";
export const dialogueLine = (tint: string, pad: string, body: string) => `${tint}${PAD_SGR}${pad}${tint}${body}\x1b[39m`;

/**
 * The same line with Deck's tint swapped (`from` → `to`) where Deck put it, and
 * only there: the program's own colours inside `body` are left as written. A
 * line that is not in the dialogue form comes back unchanged.
 */
export function recolourDialogueLine(line: string, from: string, to: string): string {
  if (from === to || !line.startsWith(from + PAD_SGR)) return line;
  let i = from.length + PAD_SGR.length;
  while (line[i] === " ") i++;
  if (!line.startsWith(from, i)) return line;
  return `${to}${PAD_SGR}${line.slice(from.length + PAD_SGR.length, i)}${to}${line.slice(i + from.length)}`;
}
