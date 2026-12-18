/**
 * The appearance section's view model: what DECK CONFIG offers for theme,
 * colour mode and lexicon, which choices cannot be picked and why, and what is
 * shown when it differs from what is stored. Pure: the section passes the
 * registries, the stored preference, what the engine resolved and the active
 * set's words. Nothing here names a family, a mode or a set: a new family
 * (src/theme/registry.ts) or lexicon set (src/lexicon) appears without a change.
 */
import { DEFAULT_APPEARANCE, MODES, lexiconOf, type Appearance, type LexiconId, type ModePreference } from "./appearance";
import type { ColorMode, ThemeFamily } from "./theme/contract";
import type { Resolved } from "./theme/registry";
import type { ChoiceItem } from "./ui/ChoiceGroup";
import type { Terms } from "./lexicon";
import type { Wording } from "./lexicon/copy";

export interface AppearanceSources {
  /** What is stored. */
  pref: Appearance;
  /** Families that may be picked (`registry.offered(FIXTURES_ENABLED)`). */
  families: readonly ThemeFamily[];
  /** Complete modes of a family (`registry.modes`). */
  modesOf: (id: string) => readonly ColorMode[];
  /** What the engine shows now (`theme()`). */
  resolved: Pick<Resolved, "family" | "mode" | "familyFallback" | "modeFallback">;
  /** Registered lexicon sets and each one's own name. */
  lexicons: readonly { id: LexiconId; name: string }[];
  /** The active set's labels and sentences. */
  labels: Terms["appearance"];
  text: Pick<Wording["appearance"], "fixture" | "fixtureHint" | "modeMissing" | "systemNeedsBoth" | "modeFallback" | "systemNow" | "familyFallback">;
}

export interface ChoiceView<T extends string> {
  items: ChoiceItem<T>[];
  /** The stored value (it may be disabled, or match no item). */
  value: T;
  /** A line under the choice: what is shown instead and why, or a reason the row is limited. */
  note: string | null;
}

export interface AppearanceView {
  themes: ChoiceView<string>;
  modes: ChoiceView<ModePreference>;
  /** `inherited`: nothing is chosen; `value` is the shown family's own set, and picking it stores it. */
  lexicons: ChoiceView<LexiconId> & { inherited: boolean };
  /** Already the defaults (reset would change nothing). */
  isDefault: boolean;
  /** The defaults in words: `NETRUNNER · DARK · NETRUNNER`. */
  defaults: string;
}

/** A family's name as a label (the registry gives a product name; a label is upper case). */
const familyLabel = (f: Pick<ThemeFamily, "name">) => f.name.toUpperCase();

/** Pure. */
export function appearanceView(s: AppearanceSources): AppearanceView {
  const { pref, resolved, labels, text } = s;
  const shown = resolved.family;
  const shownName = familyLabel(shown);
  const modeLabel = (m: ModePreference) => labels[m];

  const themes: ChoiceView<string> = {
    items: s.families.map((f) => ({
      id: f.id,
      label: f.fixture ? `${familyLabel(f)} · ${text.fixture}` : familyLabel(f),
      title: f.fixture ? text.fixtureHint : undefined,
    })),
    value: pref.theme,
    note: resolved.familyFallback
      ? text.familyFallback(s.families.find((f) => f.id === pref.theme)?.name.toUpperCase() ?? pref.theme.toUpperCase(), shownName)
      : null,
  };

  // Modes are those of the family shown: a fallback family offers its own.
  const have = s.modesOf(shown.id);
  const both = have.includes("dark") && have.includes("light");
  const modeItems: ChoiceItem<ModePreference>[] = MODES.map((m) => {
    const ok = m === "system" ? both : have.includes(m);
    return {
      id: m, label: modeLabel(m), disabled: !ok,
      reason: ok ? undefined : m === "system" ? text.systemNeedsBoth(shownName) : text.modeMissing(shownName, modeLabel(m)),
    };
  });
  // The stored mode cannot be picked for this family (also System while the OS happens to ask
  // for the mode it has): say what is shown; the choice stays stored.
  const prefUnavailable = !!resolved.modeFallback || !!modeItems.find((i) => i.id === pref.mode)?.disabled;
  const modes: ChoiceView<ModePreference> = {
    items: modeItems,
    value: pref.mode,
    note: prefUnavailable
      ? text.modeFallback(modeLabel(pref.mode), shownName, modeLabel(resolved.mode))
      : pref.mode === "system"
        ? text.systemNow(modeLabel(resolved.mode))
        : (["dark", "light"] as const).filter((m) => !have.includes(m)).map((m) => text.modeMissing(shownName, modeLabel(m)))[0] ?? null,
  };

  const lexicons: ChoiceView<LexiconId> & { inherited: boolean } = {
    inherited: pref.lexicon === null,
    items: s.lexicons.map((l) => ({ id: l.id, label: l.name })),
    // Nothing chosen: the set shown (the family's own) is the one checked; picking it stores it.
    value: lexiconOf(pref, shown.lexicon),
    note: null,
  };

  const d = DEFAULT_APPEARANCE;
  const defFamily = s.families.find((f) => f.id === d.theme);
  const defLexId = lexiconOf(d, defFamily?.lexicon);
  const defLex = s.lexicons.find((l) => l.id === defLexId);
  return {
    themes, modes, lexicons,
    isDefault: pref.theme === d.theme && pref.mode === d.mode && lexiconOf(pref, shown.lexicon) === defLexId,
    defaults: [defFamily ? familyLabel(defFamily) : d.theme.toUpperCase(), modeLabel(d.mode), defLex?.name ?? defLexId.toUpperCase()].join(" · "),
  };
}
