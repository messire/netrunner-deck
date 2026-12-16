import { describe, expect, it } from "vitest";
import { createRoot, createSignal } from "solid-js";
import { fxTimers, whileOn } from "./fx";
import { fakeClock } from "./testing";
import { createThemeEngine } from "./engine";
import { ThemeRegistry } from "./registry";
import { netrunner } from "./themes/netrunner";
import { plain } from "./fixtures/plain";
import type { Appearance } from "../appearance";
import { calmGlitch, runGlitch, type GlitchEl, type GlitchParts } from "../components/glitchRun";
import { createEntrance, INIT_MS, REVEAL_MS, STAGGER_MS, type EntrancePhase } from "../components/entrance";

const fakeEl = (): GlitchEl & { classes: Set<string> } => {
  const classes = new Set<string>();
  return { classes, style: { transform: "", clipPath: "", opacity: "", color: "" }, classList: { add: (c) => classes.add(c), remove: (c) => classes.delete(c) } };
};
const fakeGlitch = () => {
  const parts = { root: fakeEl(), base: fakeEl(), red: fakeEl(), cyan: fakeEl(), slices: Array.from({ length: 7 }, fakeEl) };
  return parts as GlitchParts & { root: ReturnType<typeof fakeEl> };
};
const inline = (g: GlitchParts) => [g.base, g.red, g.cyan, ...g.slices].map((e) => [e.style.transform, e.style.clipPath, e.style.color].join("")).join("");

describe("fx timers", () => {
  it("count what is pending, forget what ran, cancel all at once", () => {
    const c = fakeClock();
    const t = fxTimers(c.clock);
    let ran = 0;
    t.later(() => ran++, 10);
    t.later(() => ran++, 20);
    t.frame(() => ran++);
    expect(t.size).toBe(3);
    c.advance(16);
    expect([ran, t.size]).toEqual([2, 1]);
    t.clear();
    expect([t.size, c.pending(), c.stats.cleared]).toEqual([0, 0, 1]);
  });

  it("whileOn: on starts once, off cancels every timer and calls stop, on again starts clean", () => {
    const c = fakeClock();
    const [on, setOn] = createSignal(true);
    let starts = 0, stops = 0;
    const dispose = createRoot((d) => {
      whileOn(on, (t) => {
        starts++;
        const tick = () => t.later(tick, 100);
        tick();
        t.frame(() => {});
        return () => stops++;
      }, c.clock);
      return d;
    });
    c.advance(1000);
    expect([starts, c.pending()]).toEqual([1, 1]);
    setOn(false);
    expect([stops, c.pending()]).toEqual([1, 0]);
    c.advance(5000);
    expect(c.stats.ran).toBe(11); // the frame and ten ticks before it went off; nothing after
    setOn(true);
    setOn(true);
    expect([starts, c.pending()]).toEqual([2, 2]);
    dispose();
    expect([stops, c.pending()]).toEqual([2, 0]);
    expect(c.stats.scheduled - c.stats.ran - c.stats.cleared).toBe(0);
  });
});

describe("effects follow the theme", () => {
  const env = () => {
    const mqs = new Map<string, { matches: boolean; fns: ((e: { matches: boolean }) => void)[] }>();
    return {
      mqs,
      matchMedia: (q: string) => {
        const m = mqs.get(q) ?? { matches: q.includes("dark"), fns: [] };
        mqs.set(q, m);
        return { get matches() { return m.matches; }, addEventListener: (_: string, fn: (e: { matches: boolean }) => void) => m.fns.push(fn) };
      },
      flip(q: string, matches: boolean) { const m = mqs.get(q)!; m.matches = matches; m.fns.forEach((f) => f({ matches })); },
    };
  };

  it("netrunner → plain → netrunner: the glitch stops, its frame is wiped, then it comes back once; no timer or listener leaks", () => {
    const c = fakeClock();
    const f = env();
    const [pref, setPref] = createSignal<Appearance>({ theme: "netrunner", mode: "dark", lexicon: "netrunner" });
    const e = createThemeEngine({ matchMedia: f.matchMedia as never, appearance: pref, registry: new ThemeRegistry([netrunner, plain]) });
    const g = fakeGlitch();
    let starts = 0;
    const dispose = createRoot((d) => { whileOn(() => e.motion().glitch, (t) => { starts++; return runGlitch(g, t); }, c.clock); return d; });

    // Run until a burst is on screen.
    for (let i = 0; i < 2000 && !g.root.classes.has("hot"); i++) c.advance(5);
    expect(g.root.classes.has("hot")).toBe(true);
    expect(inline(g)).not.toBe("");
    expect(c.pending()).toBe(1);

    setPref({ theme: "plain-fixture", mode: "dark", lexicon: "netrunner" });
    expect(c.pending()).toBe(0);
    expect(g.root.classes.has("hot")).toBe(false);
    expect(inline(g)).toBe("");
    expect([g.red, g.cyan, ...g.slices].every((x) => x.style.opacity === "0")).toBe(true);
    const ranOff = c.stats.ran;
    c.advance(20_000);
    expect(c.stats.ran).toBe(ranOff);

    setPref({ theme: "netrunner", mode: "dark", lexicon: "netrunner" });
    expect([starts, c.pending()]).toEqual([2, 1]);
    c.advance(20_000);
    expect(c.pending()).toBe(1); // one chain, never two

    // Reduced motion at run time stops it the same way, and lifting it restarts it.
    f.flip("(prefers-reduced-motion: reduce)", true);
    expect(c.pending()).toBe(0);
    expect(inline(g)).toBe("");
    f.flip("(prefers-reduced-motion: reduce)", false);
    expect([starts, c.pending()]).toEqual([3, 1]);

    dispose();
    expect(c.pending()).toBe(0);
    expect(e.listeners()).toBe(0);
    for (const m of f.mqs.values()) expect(m.fns.length).toBe(1);
    e.dispose();
    expect(c.stats.scheduled).toBe(c.stats.ran + c.stats.cleared);
  });

  it("the end of a burst only hides the copies; switching off also wipes their offsets", () => {
    const g = fakeGlitch();
    g.red.style.transform = "translate(3px,0)";
    g.slices[0].style.clipPath = "inset(1% 0 2% 0)";
    calmGlitch(g);
    expect(g.red.style.transform).not.toBe("");
    const c = fakeClock();
    const t = fxTimers(c.clock);
    const stop = runGlitch(g, t);
    t.clear();
    stop();
    expect(inline(g)).toBe("");
  });

  it("the agents' entrance: queued steps go when the effect goes off, waiting rows show at once", () => {
    const c = fakeClock();
    const [on, setOn] = createSignal(true);
    const phase = new Map<string, EntrancePhase>();
    const set = (k: string, v: EntrancePhase | null) => { if (v) phase.set(k, v); else phase.delete(k); };
    let en!: ReturnType<typeof createEntrance>;
    const dispose = createRoot((d) => { en = createEntrance({ on, set, clock: c.clock }); return d; });
    {
      en.enter("a", 0);
      en.enter("b", 0);
      expect(en.pending()).toBe(6);
      c.advance(STAGGER_MS + 10);
      expect([phase.get("a"), phase.get("b")]).toEqual(["init", "init"]);
      setOn(false);
      expect([en.pending(), c.pending(), phase.size]).toEqual([0, 0, 0]);
      en.enter("c", 0);
      expect([en.pending(), phase.size]).toEqual([0, 0]);
      setOn(true);
      en.enter("d", 10_000);
      expect(phase.get("d")).toBe("wait");
      c.advance(INIT_MS + REVEAL_MS + 10);
      expect([phase.size, en.pending()]).toEqual([0, 0]);
    }
    dispose();
    expect(c.pending()).toBe(0);
  });
});
