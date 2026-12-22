import { readFileSync, readdirSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { LEXICON_IDS } from "../lexicon";
import { wordingFor } from "../lexicon/copy";
import { DEFAULT_QUICKHACK_ICON, QUICKHACK_ICONS, QUICKHACK_NAMES, iconKeyOf } from "./quickhackIcons";
import { registry } from "./registry";

const dir = fileURLToPath(new URL("../assets/quickhacks/", import.meta.url));
describe("QUICKHACKS icons (#60)", () => {
  it("twenty keys, and an unknown, empty or absent one is the default", () => {
    expect(new Set(QUICKHACK_ICONS).size).toBe(20);
    for (const v of [undefined, null, "", "report", "quickhack.gone", 7]) expect(iconKeyOf(v)).toBe(DEFAULT_QUICKHACK_ICON);
    for (const k of QUICKHACK_ICONS) expect(iconKeyOf(k)).toBe(k);
  });
  it("20 × 3: every family draws every key with its own picture", () => {
    const all: string[] = [];
    for (const id of ["netrunner", "zen", "classic"] as const) {
      const art = registry.quickhacksOf(registry.get(id)!);
      expect(Object.keys(art.pictures).sort()).toEqual([...QUICKHACK_ICONS].sort());
      all.push(...Object.values(art.pictures));
    }
    expect(all.every(Boolean)).toBe(true);
    expect(new Set(all).size).toBe(60);
  });
  it("the files are one-colour vector masks, with nothing to load or run in them", () => {
    for (const family of ["netrunner", "zen", "classic"]) {
      expect(readdirSync(dir + family).sort()).toEqual(QUICKHACK_NAMES.map((n) => `${n}.svg`).sort());
      for (const n of QUICKHACK_NAMES) {
        const svg = readFileSync(`${dir}${family}/${n}.svg`, "utf8");
        expect(svg, `${family}/${n}`).toMatch(/viewBox=/);
        expect(svg, `${family}/${n}`).not.toMatch(/<script|<image|<text|href=|\son\w+=/);
      }
    }
  });
  it("every icon has a name in every lexicon", () => {
    for (const id of LEXICON_IDS) expect(Object.keys(wordingFor(id).quickhacks.iconNames).sort()).toEqual([...QUICKHACK_ICONS].sort());
  });
});
