import { For, createSignal, onCleanup } from "solid-js";
import { Button, Dialog, gridAfter } from "../ui";
import { DEFAULT_QUICKHACK_ICON, QUICKHACK_ICONS, iconKeyOf, type QuickhackIcon } from "../theme/quickhackIcons";
import { quickhacksArt } from "../theme/engine";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import type { Hack } from "../api";

/** A slot's icon as the shown theme draws it: the picture is a mask over the text colour, the chip round it is CSS. Decoration: its button carries the name. */
export function HackIcon(p: { icon: unknown; size: "tile" | "line" }) {
  const art = quickhacksArt;
  return (
    <span class={`hk-ico ${p.size}${art().frame === "chip" ? " framed" : ""}`} aria-hidden="true">
      <i style={{ "--pic": `url("${art().pictures[iconKeyOf(p.icon)]}")` }} />
    </span>
  );
}

const COLUMNS = 5;

/** CHANGE ICON: the twenty icons, five to a row, as the shown theme draws them. A pick is applied at once and closes it. */
export function IconPalette(p: { hack: Hack; onPick: (icon: QuickhackIcon) => void; onClose: () => void }) {
  const current = () => iconKeyOf(p.hack.icon);
  const [at, setAt] = createSignal(current());
  const els = new Map<QuickhackIcon, HTMLButtonElement>();
  const pick = (icon: QuickhackIcon) => { p.onPick(icon); p.onClose(); };
  const onKey = (e: KeyboardEvent) => {
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    const to = gridAfter(e.key, QUICKHACK_ICONS.indexOf(at()), QUICKHACK_ICONS.length, COLUMNS);
    if (to === null) return;
    e.preventDefault();
    e.stopPropagation();
    setAt(QUICKHACK_ICONS[to]);
    els.get(at())?.focus();
  };
  return (
    <Dialog onClose={() => p.onClose()} label={`${wording.quickhacks.changeIcon} /${p.hack.name}`} class="hk-icons-box" icon="nav.quickhacks" initialFocus={() => els.get(at())}
      title={wording.quickhacks.changeIcon} crumb={<span>› /{p.hack.name}</span>} footer="split"
      actions={<><Button disabled={current() === DEFAULT_QUICKHACK_ICON} onClick={() => pick(DEFAULT_QUICKHACK_ICON)}>{wording.quickhacks.resetIcon}</Button><Button keyName="Esc" onClick={() => p.onClose()}>{lexicon.verbs.cancel}</Button></>}>
      <div class="hk-icons" role="radiogroup" aria-label={wording.quickhacks.changeIcon}>
        <For each={QUICKHACK_ICONS}>{(icon) => {
          onCleanup(() => els.delete(icon));
          const name = () => wording.quickhacks.iconNames[icon];
          return (
            <button ref={(el) => els.set(icon, el)} type="button" role="radio" class="hk-pick" aria-checked={current() === icon} aria-label={name()} title={name()}
              tabindex={at() === icon ? 0 : -1} onFocus={() => setAt(icon)} onKeyDown={onKey} onClick={() => pick(icon)}>
              <HackIcon icon={icon} size="tile" />
            </button>
          );
        }}</For>
      </div>
    </Dialog>
  );
}
