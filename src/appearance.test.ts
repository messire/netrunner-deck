import { afterAll, beforeEach, describe, expect, it } from "vitest";
import {
  APPEARANCE_KEY, DEFAULT_APPEARANCE, appearance, parseAppearance, reloadAppearance, resetAppearance, serializeAppearance,
  lexiconOf, setLexiconPreference, setModePreference, setThemePreference, shownLexicon, takeStorageEvent, type ModePreference,
} from "./appearance";
import { ThemeRegistry, registry } from "./theme/registry";
import { netrunner } from "./theme/themes/netrunner";
import { plain } from "./theme/fixtures/plain";

/** A localStorage of our own: the tests run without a DOM. */
const store = new Map<string, string>();
const fake = {
  getItem: (k: string) => store.get(k) ?? null,
  setItem: (k: string, v: string) => { store.set(k, String(v)); },
  removeItem: (k: string) => { store.delete(k); },
  clear: () => store.clear(),
};
(globalThis as { localStorage?: unknown }).localStorage = fake;
afterAll(() => { delete (globalThis as { localStorage?: unknown }).localStorage; });

const stored = () => JSON.parse(store.get(APPEARANCE_KEY) ?? "null");

beforeEach(() => {
  store.clear();
  // Other preferences Deck keeps next to it: never touched by appearance.
  store.set("deck.selectedPane", "herdr|w1:p1");
  store.set("deck.notify", '{"request":true}');
  reloadAppearance();
});

describe("appearance: stored record", () => {
  it("no record: today's Deck (Netrunner, dark, Netrunner words), nothing written until a change", () => {
    expect(appearance()).toEqual({ theme: "netrunner", mode: "dark", lexicon: null });
    expect(shownLexicon()).toBe("netrunner");
    expect(store.has(APPEARANCE_KEY)).toBe(false);
  });

  it("a change writes the versioned record and only that key", () => {
    setModePreference("light");
    expect(stored()).toEqual({ v: 1, theme: "netrunner", mode: "light" });
    expect(store.get("deck.selectedPane")).toBe("herdr|w1:p1");
    expect(store.get("deck.notify")).toBe('{"request":true}');
  });

  it("restored at start: what was chosen comes back", () => {
    setThemePreference("plain-fixture"); setModePreference("system"); setLexiconPreference("standard");
    const kept = store.get(APPEARANCE_KEY)!;
    store.clear(); store.set(APPEARANCE_KEY, kept);
    reloadAppearance();
    expect(appearance()).toEqual({ theme: "plain-fixture", mode: "system", lexicon: "standard" });
  });

  it("invalid ids are handled safely: each bad field takes its default, good ones stay", () => {
    for (const [raw, want] of [
      ['{"v":1,"theme":"plain-fixture","mode":"sepia","lexicon":"klingon"}', { theme: "plain-fixture", mode: "dark", lexicon: null }],
      ['{"v":1,"theme":42,"mode":"light","lexicon":"standard"}', { theme: "netrunner", mode: "light", lexicon: "standard" }],
      ['{"theme":"<script>","mode":null}', DEFAULT_APPEARANCE],
      ["not json", DEFAULT_APPEARANCE],
      ["null", DEFAULT_APPEARANCE],
      ['"netrunner"', DEFAULT_APPEARANCE],
    ] as const) {
      store.set(APPEARANCE_KEY, raw);
      reloadAppearance();
      expect(appearance(), raw).toEqual(want);
    }
  });

  it("migration: a record without a version is read as v1; a newer one field by field; nothing is written back by reading", () => {
    store.set(APPEARANCE_KEY, '{"theme":"netrunner","mode":"light","lexicon":"standard"}');
    reloadAppearance();
    expect(appearance()).toEqual({ theme: "netrunner", mode: "light", lexicon: "standard" });
    store.set(APPEARANCE_KEY, '{"v":9,"theme":"orbital","mode":"system","lexicon":"standard","accent":"teal"}');
    reloadAppearance();
    expect(appearance()).toEqual({ theme: "orbital", mode: "system", lexicon: "standard" });
    expect(store.get(APPEARANCE_KEY)).toContain('"v":9');
  });

  it("setters refuse what is not a valid value, and change nothing", () => {
    setThemePreference("../x"); setModePreference("sepia" as ModePreference); setLexiconPreference("klingon" as never);
    expect(appearance()).toEqual(DEFAULT_APPEARANCE);
    expect(store.has(APPEARANCE_KEY)).toBe(false);
  });

  it("reset touches appearance only", () => {
    setThemePreference("plain-fixture"); setModePreference("light"); setLexiconPreference("standard");
    resetAppearance();
    expect(appearance()).toEqual(DEFAULT_APPEARANCE);
    // Reset leaves no explicit lexicon: the record has no `lexicon` key (#40).
    expect(stored()).toEqual({ v: 1, theme: DEFAULT_APPEARANCE.theme, mode: DEFAULT_APPEARANCE.mode });
    expect(store.get("deck.selectedPane")).toBe("herdr|w1:p1");
    expect(store.get("deck.notify")).toBe('{"request":true}');
  });
});

describe("appearance: three independent choices", () => {
  it("each setter changes its own field only", () => {
    setLexiconPreference("standard");
    setThemePreference("plain-fixture");
    expect(appearance()).toEqual({ theme: "plain-fixture", mode: "dark", lexicon: "standard" });
    setModePreference("light");
    expect(appearance()).toEqual({ theme: "plain-fixture", mode: "light", lexicon: "standard" });
    setLexiconPreference("netrunner");
    expect(appearance()).toEqual({ theme: "plain-fixture", mode: "light", lexicon: "netrunner" });
  });

  it("Light → a family with Dark only → back: Light is shown again, the lexicon never moved", () => {
    const reg = new ThemeRegistry([netrunner, plain]);
    setLexiconPreference("standard");
    setThemePreference("plain-fixture");
    setModePreference("light");
    expect(reg.resolve(appearance(), true)).toMatchObject({ mode: "light", modeFallback: null });

    setThemePreference("netrunner");
    const there = reg.resolve(appearance(), true);
    expect(there.family.id).toBe("netrunner");
    expect(there.mode).toBe("dark");
    expect(there.modeFallback).toBe("mode-unavailable");
    // The preference is not rewritten by the fallback.
    expect(appearance()).toEqual({ theme: "netrunner", mode: "light", lexicon: "standard" });
    expect(stored()).toMatchObject({ mode: "light", lexicon: "standard" });

    setThemePreference("plain-fixture");
    expect(reg.resolve(appearance(), true)).toMatchObject({ mode: "light", modeFallback: null });
    expect(appearance()).toEqual({ theme: "plain-fixture", mode: "light", lexicon: "standard" });
  });

  it("an unknown family shows the default and keeps the id for a Deck that has it", () => {
    setThemePreference("orbital");
    const r = registry.resolve(appearance(), true);
    expect([r.family.id, r.familyFallback]).toEqual(["netrunner", "unknown-family"]);
    expect(appearance().theme).toBe("orbital");
  });
});

describe("appearance: another window's change (storage event)", () => {
  it("takes over the changed field and leaves the others as they are", () => {
    setThemePreference("plain-fixture");
    const before = appearance();
    expect(takeStorageEvent(APPEARANCE_KEY, serializeAppearance({ ...before, lexicon: "standard" }))).toBe(true);
    expect(appearance()).toEqual({ theme: "plain-fixture", mode: "dark", lexicon: "standard" });
  });

  it("the same record, another key, or junk: as safe as a start", () => {
    const now = appearance();
    expect(takeStorageEvent(APPEARANCE_KEY, serializeAppearance(now))).toBe(false);
    expect(appearance()).toBe(now);
    expect(takeStorageEvent("deck.notify", '{"theme":"plain-fixture"}')).toBe(false);
    expect(appearance()).toBe(now);
    setLexiconPreference("standard");
    expect(takeStorageEvent(APPEARANCE_KEY, "{broken")).toBe(true);
    expect(appearance()).toEqual(DEFAULT_APPEARANCE);
  });

  it("the record removed, or storage cleared: the defaults", () => {
    setModePreference("light");
    expect(takeStorageEvent(APPEARANCE_KEY, null)).toBe(true);
    expect(appearance()).toEqual(DEFAULT_APPEARANCE);
    setModePreference("light");
    expect(takeStorageEvent(null, null)).toBe(true);
    expect(appearance()).toEqual(DEFAULT_APPEARANCE);
  });

  it("parse and serialize agree", () => {
    const a = { theme: "plain-fixture", mode: "system", lexicon: "standard" } as const;
    expect(parseAppearance(serializeAppearance(a))).toEqual(a);
  });
});

describe("appearance: a family's own lexicon (#40)", () => {
  it("no explicit choice: Classic shows Standard, Netrunner and Zen show Netrunner words", () => {
    setThemePreference("classic");
    expect(appearance().lexicon).toBeNull();
    expect(shownLexicon()).toBe("standard");
    setThemePreference("zen");
    expect(shownLexicon()).toBe("netrunner");
    setThemePreference("netrunner");
    expect(shownLexicon()).toBe("netrunner");
    expect(stored()).not.toHaveProperty("lexicon");
  });

  it("an explicit choice is kept across theme and mode switches", () => {
    setLexiconPreference("zen");
    setThemePreference("classic"); setModePreference("light"); setModePreference("system");
    expect(shownLexicon()).toBe("zen");
    setLexiconPreference("netrunner");
    setThemePreference("zen"); setThemePreference("classic");
    expect(shownLexicon()).toBe("netrunner");
    expect(stored().lexicon).toBe("netrunner");
  });

  it("an existing record keeps its words: a stored lexicon is an explicit choice", () => {
    store.set(APPEARANCE_KEY, '{"v":1,"theme":"zen","mode":"light","lexicon":"netrunner"}');
    reloadAppearance();
    setThemePreference("classic");
    expect(shownLexicon()).toBe("netrunner");
  });

  it("lexiconOf: choice, then the family's set, then Netrunner's", () => {
    expect(lexiconOf({ lexicon: "zen" }, "standard")).toBe("zen");
    expect(lexiconOf({ lexicon: null }, "standard")).toBe("standard");
    expect(lexiconOf({ lexicon: null }, "klingon")).toBe("netrunner");
    expect(lexiconOf({ lexicon: null })).toBe("netrunner");
  });
});
