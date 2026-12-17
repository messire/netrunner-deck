import { describe, expect, it, vi } from "vitest";
import { readFileSync } from "node:fs";
import { createSignal } from "solid-js";
import type { Appearance } from "../appearance";
import { mapInput } from "../keys";
import type { ThemeVariant } from "./contract";
import { createThemeEngine, resolveToken } from "./engine";
import { ThemeRegistry } from "./registry";
import { applyTerminalLook, dialogueLine, PAD_SGR, recolourDialogueLine, rgbOf, sgrForeground, TERMINAL_COLOURS, terminalLook, type ThemedTerminal } from "./terminal";
import { netrunner } from "./themes/netrunner";
import { plain } from "./fixtures/plain";
import { zen } from "./themes/zen";

const NR = netrunner.variants.dark!;
const VARIANTS: [string, ThemeVariant][] = [["netrunner/dark", NR], ["plain-fixture/dark", plain.variants.dark!], ["plain-fixture/light", plain.variants.light!],
  ["zen/dark", zen.variants.dark!], ["zen/light", zen.variants.light!]];

/** What TerminalView wrote literally at v0.21.1 (before TH-04): Netrunner Dark must give exactly this. */
const V0211 = {
  theme: {
    background: "#080406", foreground: "#cfe9ea", cursor: "#67E0E3", cursorAccent: "#120A10",
    selectionBackground: "#143A3C",
    black: "#120A10", red: "#FF2B4A", green: "#3FA7AA", yellow: "#FCEE0A", blue: "#67E0E3",
    magenta: "#C0132A", cyan: "#67E0E3", white: "#9BE8EA",
    brightBlack: "#7A5C6E", brightRed: "#FF6B7A", brightGreen: "#2BFF88", brightYellow: "#FFF6A8",
    brightBlue: "#9BE8EA", brightMagenta: "#FF2B4A", brightCyan: "#9BE8EA", brightWhite: "#FFFFFF",
  },
  fontFamily: '"JetBrains Mono Variable", "Cascadia Mono", Consolas, monospace',
  // xterm's default: no contrast correction
  minimumContrastRatio: 1,
  dialogue: { user: "\x1b[38;2;255;246;168m", agent: "\x1b[38;2;143;245;184m" },
};

const luminance = ([r, g, b]: number[]) => {
  const [R, G, B] = [r, g, b].map((x) => { const s = x / 255; return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4; });
  return 0.2126 * R + 0.7152 * G + 0.0722 * B;
};
const contrast = (a: string, b: string) => { const [x, y] = [luminance(rgbOf(a)), luminance(rgbOf(b))].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };

describe("terminal adapter", () => {
  it("maps every ITheme field Deck sets from a term-* token, in Netrunner and both fixture modes", () => {
    for (const [name, v] of VARIANTS) {
      const look = terminalLook(v);
      expect(Object.keys(look.theme).sort(), name).toEqual(Object.keys(TERMINAL_COLOURS).sort());
      for (const [field, token] of Object.entries(TERMINAL_COLOURS)) {
        expect(look.theme[field as keyof typeof look.theme], `${name} ${field}`).toBe(resolveToken(v, token));
        expect(look.theme[field as keyof typeof look.theme], `${name} ${field}`).toMatch(/^#[0-9a-f]{6}$/i);
      }
      expect(look.fontFamily, name).toBe(resolveToken(v, "term-font"));
      expect(look.minimumContrastRatio, name).toBeGreaterThanOrEqual(1);
    }
  });

  it("Netrunner Dark gives exactly v0.21.1's literal palette, font, contrast and dialogue tints", () => {
    expect(terminalLook(NR)).toEqual(V0211);
  });

  it("the fixture's terminal is its own: no ITheme colour or font of Netrunner's, and its modes differ", () => {
    const nr = new Set(Object.values(V0211.theme).map((c) => c.toLowerCase()));
    for (const mode of ["dark", "light"] as const) {
      const look = terminalLook(plain.variants[mode]!);
      expect(Object.values(look.theme).filter((c) => nr.has(c.toLowerCase())), mode).toEqual([]);
      expect(look.fontFamily, mode).not.toBe(V0211.fontFamily);
      expect(look.dialogue.user).not.toBe(V0211.dialogue.user);
    }
    expect(terminalLook(plain.variants.dark!).theme.background).not.toBe(terminalLook(plain.variants.light!).theme.background);
    expect([terminalLook(plain.variants.dark!).minimumContrastRatio, terminalLook(plain.variants.light!).minimumContrastRatio]).toEqual([1, 3]);
  });

  /**
   * Readability on the terminal's own ground (WCAG 2 contrast, a rough 3:1 for
   * the ANSI colours, 4.5:1 for the default ink and Deck's dialogue tints).
   * Known exception: `black` on a dark ground (programs use it as a background,
   * not as ink); nothing else may fall under, in either mode.
   */
  const ANSI = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
    "brightBlack", "brightRed", "brightGreen", "brightYellow", "brightBlue", "brightMagenta", "brightCyan", "brightWhite"] as const;
  const low = (v: ThemeVariant) => {
    const look = terminalLook(v), t = look.theme, bg = t.background, out: string[] = [];
    for (const c of ANSI) if (contrast(t[c], bg) < 3) out.push(`${c} ${contrast(t[c], bg).toFixed(2)}`);
    const rgb = (sgr: string) => `#${sgr.match(/\d+/g)!.slice(2).map((n) => Number(n).toString(16).padStart(2, "0")).join("")}`;
    const ink: [string, string, number][] = [["foreground", t.foreground, 4.5], ["dialogue user", rgb(look.dialogue.user), 4.5],
      ["dialogue agent", rgb(look.dialogue.agent), 4.5], ["cursor", t.cursor, 3]];
    for (const [n, c, min] of ink) if (contrast(c, bg) < min) out.push(`${n} ${contrast(c, bg).toFixed(2)}`);
    if (contrast(t.foreground, t.selectionBackground) < 4.5) out.push(`foreground on selection ${contrast(t.foreground, t.selectionBackground).toFixed(2)}`);
    if (contrast(t.cursorAccent, t.cursor) < 3) out.push(`cursorAccent on cursor ${contrast(t.cursorAccent, t.cursor).toFixed(2)}`);
    return out;
  };
  it("the fixture's light terminal: every ANSI colour, white and bright white included, reads on the light ground", () => {
    expect(low(plain.variants.light!)).toEqual([]);
  });
  it("the fixture's dark terminal: only black is under 3:1 (a background colour)", () => {
    expect(low(plain.variants.dark!).map((x) => x.split(" ")[0])).toEqual(["black"]);
  });
  it("Netrunner Dark as shipped: the pairs under the thresholds are the known ones", () => {
    expect(low(NR)).toEqual(["black 1.04"]);
  });

  it("refuses a terminal colour xterm would have to guess (translucent, mixed)", () => {
    const v: ThemeVariant = JSON.parse(JSON.stringify(plain.variants.dark!));
    v.tokens["term-red"] = "rgba(200,0,0,.5)";
    expect(() => terminalLook(v)).toThrow(/term|colour/);
    expect(sgrForeground("#fff")).toBe("\x1b[38;2;255;255;255m");
  });
});

describe("dialogue tints", () => {
  const user = V0211.dialogue.user, next = "\x1b[38;2;1;2;3m";
  it("swap Deck's tint where Deck put it and leave the program's own colours alone", () => {
    const body = `hello \x1b[38;2;255;246;168mraw\x1b[0m`;
    const line = dialogueLine(user, "   ", body);
    expect(line).toBe(`${user}${PAD_SGR}   ${user}${body}\x1b[39m`);
    expect(recolourDialogueLine(line, user, next)).toBe(dialogueLine(next, "   ", body));
    expect(recolourDialogueLine(dialogueLine(user, " ", ""), user, next)).toBe(dialogueLine(next, " ", ""));
  });
  it("leave any other line as it is", () => {
    for (const l of ["plain", `${user}text`, `${user}${PAD_SGR}  text`, ""]) expect(recolourDialogueLine(l, user, next)).toBe(l);
  });
});

describe("live switching", () => {
  /** A stand-in for xterm's Terminal: an options object that counts what is set, and a dispose spy. */
  const fakeTerminal = (initial: ThemedTerminal["options"]) => {
    const sets: string[] = [];
    const store = { ...initial };
    const options = new Proxy(store, { set: (o, k, v) => { sets.push(String(k)); (o as Record<string, unknown>)[k as string] = v; return true; } });
    return { options, dispose: vi.fn(), sets, buffer: ["line 1", "line 2"] };
  };

  it("applies a variant to every open terminal in place, only what changed, and never re-creates one", () => {
    const nr = terminalLook(NR), light = terminalLook(plain.variants.light!);
    const a = fakeTerminal({ theme: { ...nr.theme }, fontFamily: nr.fontFamily, minimumContrastRatio: 1 });
    const b = fakeTerminal({ theme: { ...nr.theme }, fontFamily: nr.fontFamily, minimumContrastRatio: 1 });
    expect(applyTerminalLook([a, b], nr)).toEqual({ fontChanged: false });
    expect([...a.sets, ...b.sets]).toEqual([]);
    expect(applyTerminalLook([a, b], light)).toEqual({ fontChanged: true });
    for (const t of [a, b]) {
      expect(t.options.theme).toEqual(light.theme);
      expect(t.options.fontFamily).toBe(light.fontFamily);
      expect(t.sets.sort()).toEqual(["fontFamily", "theme"].concat(light.minimumContrastRatio !== 1 ? ["minimumContrastRatio"] : []).sort());
      expect(t.dispose).not.toHaveBeenCalled();
      expect(t.buffer).toEqual(["line 1", "line 2"]);
    }
  });

  it("follows the engine: open, hidden and newly created terminals take each switch, A→B→A, without piling up listeners", () => {
    const [pref, setPref] = createSignal<Appearance>({ theme: "netrunner", mode: "dark", lexicon: "netrunner" });
    // The engine calls its listeners where it applies a variant to the document: give it a minimal one.
    const els = new Map<string, unknown>();
    const doc = { getElementById: (id: string) => els.get(id) ?? null, createElement: () => ({ id: "", textContent: "" }),
      head: { prepend: (el: { id: string }) => els.set(el.id, el) }, documentElement: { dataset: {}, setAttribute: () => {} } };
    const engine = createThemeEngine({ document: doc as never, appearance: pref, registry: new ThemeRegistry([netrunner, plain]) });
    const base = engine.listeners();
    const views: { term: ReturnType<typeof fakeTerminal>; unfollow: () => void }[] = [];
    /** What TerminalView does on mount: create with the current look, then follow. */
    const mount = () => {
      const look = terminalLook(engine.resolved().variant);
      const term = fakeTerminal({ theme: { ...look.theme }, fontFamily: look.fontFamily, minimumContrastRatio: look.minimumContrastRatio });
      const unfollow = engine.onThemeApplied((r) => { applyTerminalLook([term], terminalLook(r.variant)); });
      views.push({ term, unfollow });
      return term;
    };
    const shown = mount(), hidden = mount();
    expect(shown.sets).toEqual([]); // the first call is the variant it was created with
    setPref({ theme: "plain-fixture", mode: "light", lexicon: "netrunner" });
    const light = terminalLook(plain.variants.light!);
    for (const t of [shown, hidden]) expect(t.options.theme).toEqual(light.theme);
    const fresh = mount();
    expect(fresh.options.theme).toEqual(light.theme);
    expect(fresh.sets).toEqual([]);
    setPref({ theme: "netrunner", mode: "dark", lexicon: "netrunner" });
    for (const t of [shown, hidden, fresh]) {
      expect(t.options.theme).toEqual(V0211.theme);
      expect(t.options.fontFamily).toBe(V0211.fontFamily);
      expect(t.dispose).not.toHaveBeenCalled();
    }
    expect(engine.listeners()).toBe(base + 3);
    views.forEach((v) => v.unfollow());
    expect(engine.listeners()).toBe(base);
    engine.dispose();
  });
});

describe("boundaries", () => {
  it("tauri.conf.json's window background is Netrunner Dark's app surface (the only colour before any script runs)", () => {
    const conf = JSON.parse(readFileSync(new URL("../../src-tauri/tauri.conf.json", import.meta.url), "utf8"));
    const windows = conf.app.windows as { backgroundColor?: string }[];
    expect(windows.length).toBeGreaterThan(0);
    for (const w of windows) expect(w.backgroundColor?.toLowerCase()).toBe(resolveToken(NR, "surface-app").toLowerCase());
  });

  it("xterm's answer to an OSC colour query never reaches the pane: Deck's input mapping drops it", () => {
    // xterm answers OSC 10/11/4 from its theme through onData; TerminalView sends onData through mapInput.
    for (const reply of ["\x1b]10;rgb:cfcf/e9e9/eaea\x1b\\", "\x1b]11;rgb:0808/0404/0606\x07", "\x1b]4;1;rgb:ffff/2b2b/4a4a\x1b\\"]) {
      expect("drop" in mapInput(reply), JSON.stringify(reply)).toBe(true);
    }
  });
});
