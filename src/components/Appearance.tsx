import { createMemo } from "solid-js";
import { appearance, resetAppearance, setLexiconPreference, setModePreference, setThemePreference } from "../appearance";
import { appearanceView } from "../appearanceView";
import { FIXTURES_ENABLED, registry } from "../theme/registry";
import { theme } from "../theme/engine";
import { LEXICON_IDS, lexicon, lexiconFor } from "../lexicon";
import { wording } from "../lexicon/copy";
import { Button, ChoiceGroup } from "../ui";
import SetRow from "./SetRow";

/**
 * DECK CONFIG › appearance: three independent choices (theme family, colour
 * mode, lexicon), each applied at once by the theme engine and the lexicon
 * provider, nothing re-created. What is offered comes from the registries
 * (`appearanceView`); a stored choice that cannot be shown stays stored and
 * the line under it says what is shown instead.
 */
export default function AppearancePage() {
  const view = createMemo(() => appearanceView({
    pref: appearance(),
    families: registry.offered(FIXTURES_ENABLED),
    modesOf: (id) => registry.modes(id),
    resolved: theme(),
    lexicons: LEXICON_IDS.map((id) => ({ id, name: lexiconFor(id).appearance.name })),
    labels: lexicon.appearance,
    text: wording.appearance,
  }));
  return (
    <>
      <SetRow label={lexicon.appearance.theme} hint={view().themes.note} live>
        <ChoiceGroup label={lexicon.appearance.theme} items={view().themes.items} value={view().themes.value} onChange={setThemePreference} />
      </SetRow>
      <SetRow label={lexicon.appearance.mode} hint={view().modes.note} live>
        <ChoiceGroup label={lexicon.appearance.mode} items={view().modes.items} value={view().modes.value} onChange={setModePreference} />
      </SetRow>
      <SetRow label={lexicon.appearance.lexicon} hint={view().lexicons.note} live>
        <ChoiceGroup label={lexicon.appearance.lexicon} items={view().lexicons.items} value={view().lexicons.value} inherited={view().lexicons.inherited} onChange={setLexiconPreference} />
      </SetRow>
      <SetRow label="" hint={wording.appearance.resetHint(view().defaults)}><Button onClick={resetAppearance}>{wording.appearance.reset}</Button></SetRow>
    </>
  );
}
