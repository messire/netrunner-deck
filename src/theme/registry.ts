/**
 * The registered theme families and how a stored preference becomes what is
 * shown. Adding a family = one file under themes/ and one line here; no screen
 * changes (docs/theming.md).
 */
import { DEFAULT_THEME, ID_PATTERN, type ColorMode, type ThemeFamily, type ThemeVariant } from "./contract";
import type { ModePreference } from "../appearance";
import type { IconArt } from "./icons";
import type { QuickhackArt } from "./quickhackIcons";
import { validateVariant } from "./validate";
import { netrunner } from "./themes/netrunner";
import { zen } from "./themes/zen";
import { classic } from "./themes/classic";
import { plain } from "./fixtures/plain";

export { DEFAULT_THEME };

export interface Resolved {
  family: ThemeFamily;
  mode: ColorMode;
  variant: ThemeVariant;
  /** The asked family is not shown: it is unknown, or none of its variants is complete. */
  familyFallback: null | "unknown-family" | "family-incomplete";
  /** The asked mode (after `system`) is not shown: the family lacks it. */
  modeFallback: null | "mode-unavailable";
}

export class ThemeRegistry {
  private families = new Map<string, ThemeFamily>();
  /** Problems of registered variants that are not offered because of them. */
  readonly problems = new Map<string, string[]>();

  constructor(families: ThemeFamily[] = []) { families.forEach((f) => this.register(f)); }

  register(f: ThemeFamily) {
    if (!ID_PATTERN.test(f.id)) throw new Error(`theme id ${f.id} is not an id`);
    if (this.families.has(f.id)) throw new Error(`theme ${f.id} registered twice`);
    for (const mode of ["dark", "light"] as const) {
      if (!(mode in f.variants)) continue;
      const p = validateVariant(f.variants[mode]);
      if (p.length) this.problems.set(`${f.id}/${mode}`, p);
    }
    this.families.set(f.id, f);
  }

  get(id: string): ThemeFamily | undefined { return this.families.get(id); }

  /** The family shown for a stored id: it, or the default when it is unknown or has no complete mode. */
  shownFamily(id: string): ThemeFamily | undefined {
    const f = this.families.get(id);
    return f && this.modes(id).length ? f : this.families.get(DEFAULT_THEME);
  }

  /** The family's QUICKHACKS icons, else the default family's. */
  quickhacksOf(f: ThemeFamily): QuickhackArt {
    const art = f.quickhacks ?? this.families.get(DEFAULT_THEME)?.quickhacks;
    if (!art) throw new Error("the default theme has no slot icons");
    return art;
  }

  /** The family's interface icons, else the default family's. */
  iconsOf(f: ThemeFamily): IconArt {
    const art = f.icons ?? this.families.get(DEFAULT_THEME)?.icons;
    if (!art) throw new Error("the default theme has no icons");
    return art;
  }

  /** Modes of a family that are complete. */
  modes(id: string): ColorMode[] {
    const f = this.families.get(id);
    if (!f) return [];
    return (["dark", "light"] as const).filter((m) => f.variants[m] && !this.problems.has(`${id}/${m}`));
  }

  /** Families the user may pick: at least one complete mode; fixtures only when asked. */
  offered(withFixtures = false): ThemeFamily[] {
    return [...this.families.values()].filter((f) => this.modes(f.id).length && (withFixtures || !f.fixture));
  }

  /**
   * What to show for a preference. Unknown or broken family → the default
   * family. `system` → the OS mode. A mode the family lacks → its other mode
   * (dark first). The preference itself is never changed here.
   */
  resolve(pref: { theme: string; mode: ModePreference }, systemDark: boolean): Resolved {
    let family = this.families.get(pref.theme);
    let familyFallback: Resolved["familyFallback"] = null;
    if (!family || !this.modes(family.id).length) {
      familyFallback = family ? "family-incomplete" : "unknown-family";
      family = this.families.get(DEFAULT_THEME);
    }
    if (!family) throw new Error("the default theme is not registered");
    const wanted: ColorMode = pref.mode === "system" ? (systemDark ? "dark" : "light") : pref.mode;
    const have = this.modes(family.id);
    // A broken default is still shown (its problems are logged) rather than a blank window.
    const pool: ColorMode[] = have.length ? have : (["dark", "light"] as const).filter((m) => family!.variants[m]);
    const mode = pool.includes(wanted) ? wanted : pool.includes("dark") ? "dark" : pool[0];
    return { family, mode, variant: family.variants[mode] as ThemeVariant, familyFallback, modeFallback: mode === wanted ? null : "mode-unavailable" };
  }
}

/** Test fixtures join only in development builds and tests; a release never ships them as choices. */
export const FIXTURES_ENABLED = !!import.meta.env?.DEV || import.meta.env?.MODE === "test";

/** Deck's registry. */
export const registry = new ThemeRegistry(FIXTURES_ENABLED ? [netrunner, zen, classic, plain] : [netrunner, zen, classic]);
if (registry.problems.size && typeof console !== "undefined") for (const [k, p] of registry.problems) console.error(`theme ${k} is incomplete:`, p);
