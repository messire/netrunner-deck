import { describe, expect, it } from "vitest";
import { appearanceView, type AppearanceSources } from "./appearanceView";
import type { Appearance, LexiconId } from "./appearance";
import { ThemeRegistry } from "./theme/registry";
import type { ThemeFamily, ThemeVariant } from "./theme/contract";
import { netrunner } from "./theme/themes/netrunner";
import { plain } from "./theme/fixtures/plain";
import { LEXICON_IDS, lexiconFor } from "./lexicon";
import { wordingFor } from "./lexicon/copy";

/** A family with Light only (made from the fixture's light variant), and one whose only variant is broken. */
const lightOnly: ThemeFamily = { id: "light-only", name: "Daylight", variants: { light: plain.variants.light } };
const broken: ThemeFamily = { id: "broken", name: "Broken", variants: { dark: { ...plain.variants.dark!, tokens: {} as ThemeVariant["tokens"] } } };

function sources(pref: Appearance, opts: { families?: ThemeFamily[]; fixtures?: boolean; systemDark?: boolean; words?: LexiconId } = {}): AppearanceSources {
  const reg = new ThemeRegistry(opts.families ?? [netrunner, plain]);
  const words = opts.words ?? "netrunner";
  return {
    pref,
    families: reg.offered(opts.fixtures ?? true),
    modesOf: (id) => reg.modes(id),
    resolved: reg.resolve(pref, opts.systemDark ?? true),
    lexicons: LEXICON_IDS.map((id) => ({ id, name: lexiconFor(id).appearance.name })),
    labels: lexiconFor(words).appearance,
    text: wordingFor(words).appearance,
  };
}
const view = (pref: Appearance, opts?: Parameters<typeof sources>[1]) => appearanceView(sources(pref, opts));
const NR: Appearance = { theme: "netrunner", mode: "dark", lexicon: "netrunner" };
const state = (items: { id: string; disabled?: boolean }[]) => items.map((i) => `${i.id}${i.disabled ? "×" : ""}`);

describe("appearance view: from the registries", () => {
  it("default: Netrunner Dark Netrunner; Light and System cannot be picked, and the line says why", () => {
    const v = view(NR);
    expect(v.themes.items.map((i) => i.label)).toEqual(["NETRUNNER", "PLAIN · TEST FIXTURE"]);
    expect(v.themes.value).toBe("netrunner");
    expect(v.themes.note).toBeNull();
    expect(state(v.modes.items)).toEqual(["dark", "light×", "system×"]);
    expect(v.modes.items.map((i) => i.label)).toEqual(["DARK", "LIGHT", "SYSTEM"]);
    expect(v.modes.items[1].reason).toBe("NETRUNNER has no LIGHT variant");
    expect(v.modes.items[2].reason).toBe("SYSTEM follows the OS and needs DARK and LIGHT; NETRUNNER has only one");
    expect(v.modes.note).toBe("NETRUNNER has no LIGHT variant");
    expect(v.lexicons.items.map((i) => `${i.id}:${i.label}`)).toEqual(["netrunner:NETRUNNER", "standard:STANDARD", "zen:ZEN"]);
    expect(v.lexicons.value).toBe("netrunner");
    expect(v.isDefault).toBe(true);
    expect(v.defaults).toBe("NETRUNNER · DARK · NETRUNNER");
  });

  it("the test fixture is offered only where fixtures are (development), and marked as one", () => {
    expect(view(NR, { fixtures: false }).themes.items.map((i) => i.id)).toEqual(["netrunner"]);
    const fx = view(NR).themes.items.find((i) => i.id === "plain-fixture")!;
    expect(fx.label).toContain("TEST FIXTURE");
    expect(fx.title).toMatch(/development builds only/);
  });

  it("a family with both modes offers all three; System says what the OS asks for now", () => {
    const v = view({ theme: "plain-fixture", mode: "system", lexicon: "netrunner" }, { systemDark: false });
    expect(state(v.modes.items)).toEqual(["dark", "light", "system"]);
    expect(v.modes.note).toBe("follows the OS · LIGHT now");
    expect(view({ theme: "plain-fixture", mode: "light", lexicon: "netrunner" }).modes.note).toBeNull();
  });

  it("a stored mode the family lacks: still the stored value, disabled, and the line says what is shown", () => {
    const v = view({ theme: "netrunner", mode: "light", lexicon: "standard" });
    expect(v.modes.value).toBe("light");
    expect(v.modes.items.find((i) => i.id === "light")?.disabled).toBe(true);
    expect(v.modes.note).toBe("LIGHT is not available for NETRUNNER — showing DARK; your choice is kept");
    expect(v.lexicons.value).toBe("standard");
  });

  it("System on a family with one mode is a fallback even while the OS asks for that mode", () => {
    for (const systemDark of [true, false]) {
      const v = view({ theme: "netrunner", mode: "system", lexicon: "netrunner" }, { systemDark });
      expect(v.modes.note).toBe("SYSTEM is not available for NETRUNNER — showing DARK; your choice is kept");
    }
  });

  it("a family with Light only: Dark and System cannot be picked", () => {
    const v = view({ theme: "light-only", mode: "dark", lexicon: "netrunner" }, { families: [netrunner, lightOnly] });
    expect(v.themes.items.map((i) => i.id)).toEqual(["netrunner", "light-only"]);
    expect(state(v.modes.items)).toEqual(["dark×", "light", "system×"]);
    expect(v.modes.note).toBe("DARK is not available for DAYLIGHT — showing LIGHT; your choice is kept");
  });

  it("an unknown family id: no theme is checked, the line names it and the default shown; modes are the default's", () => {
    const v = view({ theme: "orbital", mode: "dark", lexicon: "netrunner" });
    expect(v.themes.items.some((i) => i.id === v.themes.value)).toBe(false);
    expect(v.themes.note).toBe("ORBITAL is not available in this Deck — showing NETRUNNER; your choice is kept");
    expect(state(v.modes.items)).toEqual(["dark", "light×", "system×"]);
  });

  it("an incomplete family is never offered; a stored one falls back with its name", () => {
    const v = view({ theme: "broken", mode: "dark", lexicon: "netrunner" }, { families: [netrunner, broken] });
    expect(v.themes.items.map((i) => i.id)).toEqual(["netrunner"]);
    expect(v.themes.note).toBe("BROKEN is not available in this Deck — showing NETRUNNER; your choice is kept");
  });

  it("words follow the active set; lexicon choices keep each set's own name", () => {
    const v = view({ theme: "netrunner", mode: "light", lexicon: "standard" }, { words: "standard" });
    expect(v.modes.items.map((i) => i.label)).toEqual(["DARK", "LIGHT", "SYSTEM"]);
    expect(v.lexicons.items.map((i) => i.label)).toEqual(["NETRUNNER", "STANDARD", "ZEN"]);
    expect(v.modes.note).toBe("LIGHT is not available for NETRUNNER — showing DARK; your choice is kept");
    expect(v.isDefault).toBe(false);
  });

  it("a new family or lexicon needs no change here: whatever is registered is offered, in order", () => {
    const extra: ThemeFamily = { id: "arctic", name: "Arctic", variants: { dark: netrunner.variants.dark, light: plain.variants.light } };
    const s = sources(NR, { families: [netrunner, extra] });
    const v = appearanceView({ ...s, lexicons: [...s.lexicons, { id: "corpo" as LexiconId, name: "CORPO" }] });
    expect(v.themes.items.map((i) => i.label)).toEqual(["NETRUNNER", "ARCTIC"]);
    expect(v.lexicons.items.map((i) => i.label)).toEqual(["NETRUNNER", "STANDARD", "ZEN", "CORPO"]);
  });

  it("independence: the view of one choice does not depend on another's value", () => {
    const a = view({ theme: "plain-fixture", mode: "light", lexicon: "netrunner" });
    const b = view({ theme: "plain-fixture", mode: "light", lexicon: "standard" });
    expect([a.themes, a.modes]).toEqual([b.themes, b.modes]);
    const c = view({ theme: "netrunner", mode: "light", lexicon: "standard" });
    expect(c.lexicons).toEqual(b.lexicons);
  });
});

describe("appearance view: a family's own lexicon (#40)", () => {
  it("nothing chosen: the family's set is checked as inherited, so picking it stores it", () => {
    const own: ThemeFamily = { ...plain, id: "own-words", name: "Own", fixture: false, lexicon: "standard" };
    const v = view({ theme: "own-words", mode: "dark", lexicon: null }, { families: [netrunner, own] });
    expect(v.lexicons.value).toBe("standard");
    expect(v.lexicons.inherited).toBe(true);
    expect(view({ theme: "own-words", mode: "dark", lexicon: "standard" }, { families: [netrunner, own] }).lexicons.inherited).toBe(false);
    expect(view({ ...NR, lexicon: null }).lexicons.value).toBe("netrunner");
  });
});
