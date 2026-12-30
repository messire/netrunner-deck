import { describe, expect, it } from "vitest";
import { runInNewContext } from "node:vm";
import { readFileSync } from "node:fs";
import { bootScript } from "./boot";
import { firstPaintVariant } from "./css";
import { cssFor, effectivePolicy } from "./engine";
import { EFFECTS, type ThemeFamily } from "./contract";
import { ThemeRegistry } from "./registry";
import { parseAppearance } from "../appearance";
import { netrunner } from "./themes/netrunner";
import { plain } from "./fixtures/plain";

const INLINE = "<inline default>";
/** Runs the script against a fake page: returns what it left in #deck-theme and on <html>. */
function boot(src: string, stored: string | null, os: { dark?: boolean; reduced?: boolean; noMatchMedia?: boolean } = {}) {
  const attrs: Record<string, string> = {};
  const style = { textContent: INLINE };
  const window = {
    matchMedia: os.noMatchMedia ? undefined : (q: string) => ({ matches: q.includes("color-scheme") ? os.dark ?? true : os.reduced ?? false }),
  };
  runInNewContext(src, {
    window, localStorage: { getItem: () => stored },
    document: { getElementById: (id: string) => (id === "deck-theme" ? style : null), documentElement: { setAttribute: (k: string, v: string) => { attrs[k] = v; } } },
  });
  return { css: style.textContent, attrs };
}

describe("first paint in the stored appearance (theme-boot.js)", () => {
  const families: ThemeFamily[] = [netrunner, plain];
  const src = bootScript(families);
  const reg = new ThemeRegistry(families);

  it("resolves every stored appearance as the registry and the engine do, and writes that variant", () => {
    const stored = [null, "", "{", "[]", '{"theme":"netrunner"}', '{"theme":"plain-fixture","mode":"light"}', '{"theme":"plain-fixture","mode":"dark"}',
      '{"theme":"plain-fixture","mode":"system"}', '{"theme":"netrunner","mode":"light"}', '{"theme":"nope","mode":"light"}', '{"theme":"Bad Id","mode":"dark"}',
      '{"theme":"plain-fixture","mode":"sepia"}', '{"theme":"__proto__","mode":"dark"}', '{"theme":"toString"}', '{"v":1,"theme":"plain-fixture","mode":"light","lexicon":"standard"}'];
    for (const s of stored) for (const dark of [true, false]) for (const reduced of [false, true]) {
      const r = reg.resolve(parseAppearance(s), dark);
      const got = boot(src, s, { dark, reduced });
      const fx = effectivePolicy(r.variant.motion, reduced);
      const want = {
        css: r.family.id === "netrunner" && r.mode === "dark" ? INLINE : cssFor(r.variant),
        attrs: { "data-theme": r.family.id, "data-mode": r.mode, ...Object.fromEntries(EFFECTS.map((e) => [`data-fx-${e}`, fx[e] ? "on" : "off"])) },
      };
      expect(got, `${s} dark=${dark} reduced=${reduced}`).toEqual(want);
    }
  });

  it("without matchMedia, system means dark (as the engine)", () => {
    expect(boot(src, '{"theme":"plain-fixture","mode":"system"}', { noMatchMedia: true }).attrs["data-mode"]).toBe("dark");
  });

  it("a release (Netrunner only) carries no variant's CSS and changes nothing of the first paint", () => {
    const release = bootScript([netrunner]);
    expect(release.length).toBeLessThan(2000);
    expect(release).not.toContain("--p-");
    expect(boot(release, '{"theme":"plain-fixture","mode":"light"}').css).toBe(INLINE);
    expect(boot(release, '{"theme":"plain-fixture","mode":"light"}').attrs["data-theme"]).toBe("netrunner");
  });

  it("writes no picture path: a variant's url() values become none, as in the inline copy", () => {
    const pictured: ThemeFamily = {
      ...plain,
      variants: {
        ...plain.variants,
        light: { ...plain.variants.light!, palette: { ...plain.variants.light!.palette, pic: 'url("/home/builder/deck/src/assets/x.png")' },
          tokens: { ...plain.variants.light!.tokens, "backdrop-main": 'url("/home/builder/deck/src/assets/bg.jpg")', "glyph-working": "var(--p-pic)" } },
      },
    };
    const script = bootScript([netrunner, pictured]);
    expect(script).not.toMatch(/url\(|\/home\/builder/);
    const css = boot(script, '{"theme":"plain-fixture","mode":"light"}').css;
    expect(css).toBe(cssFor(firstPaintVariant(pictured.variants.light!)));
    expect(css).toContain("--backdrop-main:none;");
    expect(css).toContain("--p-pic:none;");
    // The inline copy in index.html uses the same mapping.
    const vite = readFileSync(new URL("../../vite.config.ts", import.meta.url), "utf8");
    expect(vite).toMatch(/firstPaintVariant\(netrunner\.variants\.dark!\)/);
    expect(cssFor(firstPaintVariant(netrunner.variants.dark!))).not.toMatch(/url\(/);
  });

  it("never throws on a broken page: no storage, no style element", () => {
    expect(() => runInNewContext(src, { window: {}, localStorage: { getItem: () => { throw new Error("denied"); } }, document: { getElementById: () => null, documentElement: { setAttribute: () => {} } } })).not.toThrow();
    expect(() => runInNewContext(src, {})).not.toThrow();
  });

  it("is a file of its own, loaded before the app: the CSP (script-src 'self') allows no inline script", () => {
    const conf = JSON.parse(readFileSync(new URL("../../src-tauri/tauri.conf.json", import.meta.url), "utf8"));
    expect(conf.app.security.csp).toMatch(/script-src 'self';/);
    const vite = readFileSync(new URL("../../vite.config.ts", import.meta.url), "utf8");
    expect(vite).toMatch(/tag: "script", attrs: \{ src: "\/theme-boot\.js" \}/);
  });

  it("no form of the window is sent anywhere: the CSP says so itself, form-action does not come from default-src", () => {
    const { csp, devCsp } = JSON.parse(readFileSync(new URL("../../src-tauri/tauri.conf.json", import.meta.url), "utf8")).app.security;
    for (const policy of [csp, devCsp]) expect(policy.split("; ")).toContain("form-action 'none'");
  });
});
