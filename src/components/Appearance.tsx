import { createMemo } from "solid-js";
import { appearance, resetAppearance, setLexiconPreference, setModePreference, setThemePreference } from "../appearance";
import { appearanceView } from "../appearanceView";
import { FIXTURES_ENABLED, registry } from "../theme/registry";
import { theme } from "../theme/engine";
import { LEXICON_IDS, lexicon, lexiconFor } from "../lexicon";
import { wording } from "../lexicon/copy";
import { Button, ChoiceGroup } from "../ui";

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
      <div class="chat-defaults looks">
        <span class="lbl">{lexicon.appearance.theme}</span>
        <div class="looks-row">
          <ChoiceGroup label={lexicon.appearance.theme} items={view().themes.items} value={view().themes.value} onChange={setThemePreference} />
          <span class="micro" aria-live="polite">{view().themes.note ?? ""}</span>
        </div>
        <span class="lbl">{lexicon.appearance.mode}</span>
        <div class="looks-row">
          <ChoiceGroup label={lexicon.appearance.mode} items={view().modes.items} value={view().modes.value} onChange={setModePreference} />
          <span class="micro" aria-live="polite">{view().modes.note ?? ""}</span>
        </div>
        <span class="lbl">{lexicon.appearance.lexicon}</span>
        <div class="looks-row">
          <ChoiceGroup label={lexicon.appearance.lexicon} items={view().lexicons.items} value={view().lexicons.value} inherited={view().lexicons.inherited} onChange={setLexiconPreference} />
          <span class="micro" aria-live="polite">{view().lexicons.note ?? ""}</span>
        </div>
      </div>
      <div class="add">
        <Button onClick={resetAppearance}>{wording.appearance.reset}</Button>
        <span class="micro">{wording.appearance.resetHint(view().defaults)}</span>
      </div>
    </>
  );
}
