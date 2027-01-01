/** The interface's icons (#234): every key is drawn by every family, and a state keeps its shape. */
import { readdirSync, readFileSync, existsSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { ICON_KEYS, OUTLINES, type Drawing } from "./icons";
import { registry } from "./registry";

const FAMILIES = ["netrunner", "classic", "zen"] as const;
const artOf = (id: string) => registry.iconsOf(registry.get(id)!);
/** The box a drawing's points span, curves by their handles. */
function box(d: string) {
  const x: number[] = [], y: number[] = [];
  let at = [0, 0];
  for (const m of d.matchAll(/([MLHVCQZ])([^MLHVCQZ]*)/g)) {
    const a = (m[2].match(/-?[\d.]+/g) ?? []).map(Number);
    if (m[1] === "Z") continue;
    if (m[1] === "H") at = [a[0], at[1]]; else if (m[1] === "V") at = [at[0], a[0]];
    else { for (let i = 0; i < a.length; i += 2) { x.push(a[i]); y.push(a[i + 1]); } at = a.slice(-2); }
    x.push(at[0]); y.push(at[1]);
  }
  return [Math.min(...x), Math.min(...y), Math.max(...x), Math.max(...y)];
}

describe("icons", () => {
  it.each(FAMILIES)("%s draws every key, inside the 16 grid", (id) => {
    const art = artOf(id);
    for (const k of ICON_KEYS) {
      const d: Drawing = art.drawings[k];
      expect(d.line || d.fill || d.ink || d.mask, k).toBeTruthy();
      if (d.mask) { expect(existsSync(fileURLToPath(new URL(`../assets/zen/${d.mask.split("/").pop()}`, import.meta.url))), k).toBe(true); continue; }
      for (const s of [d.line, d.fill, d.ink]) if (s) {
        expect(s, k).not.toMatch(/NaN|undefined|Infinity/);
        const [x0, y0, x1, y1] = box(s);
        expect(Math.min(x0, y0), k).toBeGreaterThanOrEqual(-0.8);
        expect(Math.max(x1, y1), k).toBeLessThanOrEqual(16.8);
      }
    }
  });
  it("a family without icons of its own shows the default family's", () => expect(registry.iconsOf(registry.get("plain-fixture")!)).toBe(artOf("netrunner")));
  it("the common outlines use only what a brush can read", () => {
    for (const d of Object.values(OUTLINES) as Drawing[]) for (const s of [d.line, d.fill]) if (s) expect(s).toMatch(/^[MLHVCZ\d.\- ]+$/);
  });
  it("no two states look the same: their shapes differ, not only their colours", () => {
    for (const id of FAMILIES) {
      const seen = ICON_KEYS.filter((k) => k.startsWith("state.")).map((k) => JSON.stringify(artOf(id).drawings[k]));
      expect(new Set(seen).size).toBe(seen.length);
    }
  });
  it("every key is asked for by name somewhere, or waits for its screen", () => {
    // Screens that still write characters (#235, #243); a key leaves the list when its screen takes it.
    const WAITING: string[] = ["nav.settings", "nav.quickhacks", "nav.constructs", "nav.tasks", "nav.search", "action.left", "action.right", "action.show", "action.conceal", "action.enter", "action.bookmarked"];
    const src = fileURLToPath(new URL("../", import.meta.url));
    const text = readdirSync(src, { recursive: true, encoding: "utf8" }).filter((f) => /\.tsx?$/.test(f) && !/\.test\.|theme\/icons|kit\//.test(f.replace(/\\/g, "/"))).map((f) => readFileSync(src + f, "utf8")).join("\n");
    expect(ICON_KEYS.filter((k) => !WAITING.includes(k) && !text.includes(k) && !(k.startsWith("state.") && text.includes(`"${k.slice(6)}"`)))).toEqual([]);
  });
});
