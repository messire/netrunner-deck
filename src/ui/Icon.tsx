import { Show } from "solid-js";
import type { IconKey, StateName } from "../theme/icons";
import { iconArt } from "../theme/engine";

/** 16 for rows and buttons, 20 and 24 where an icon stands alone. */
export type IconSize = 16 | 20 | 24;

/**
 * A pictogram by what it means (src/theme/icons.ts), in the text's colour and the shown theme's
 * hand. Always decoration: the control it stands in has the name.
 */
export function Icon(p: { name: IconKey; size?: IconSize; class?: string }) {
  const size = () => p.size ?? 16;
  const art = iconArt;
  const d = () => art().drawings[p.name];
  const cls = (own: string) => (p.class ? `${own} ${p.class}` : own);
  return (
    <Show when={d().mask} fallback={
      <svg class={cls("ui-icon")} data-icon={p.name} width={size()} height={size()} viewBox="0 0 16 16" aria-hidden="true">
        <Show when={d().fill}>{(x) => <path class="ui-icon-f" d={x()} />}</Show>
        <Show when={d().ink}>{(x) => <path class="ui-icon-i" d={x()} />}</Show>
        <Show when={d().line}>{(x) => <path class="ui-icon-l" d={x()} stroke-width={art().weight} stroke-linecap={art().cap} stroke-linejoin={art().join} />}</Show>
      </svg>
    }>
      {(url) => <i class={cls("ui-icon is-seal")} data-icon={p.name} aria-hidden="true" style={{ width: `${size()}px`, height: `${size()}px`, "--pic": `url("${url()}")` }} />}
    </Show>
  );
}

/**
 * The same drawing as a picture in one colour, for the signs that a long list repeats hundreds of times:
 * a background costs no element and no layer of its own. A seal (a picture file) has none.
 */
export function iconPicture(name: IconKey, color: string): string {
  const { drawings, weight, cap, join } = iconArt(), d = drawings[name];
  const path = (x: string | undefined, paint: string) => (x ? `<path d="${x}" ${paint}/>` : "");
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none">${path(d.fill, `fill="${color}" fill-rule="evenodd"`)}${path(d.ink, `fill="${color}"`)}${path(d.line, `stroke="${color}" stroke-width="${weight}" stroke-linecap="${cap}" stroke-linejoin="${join}"`)}</svg>`;
  return d.mask ? "none" : `url("data:image/svg+xml,${encodeURIComponent(svg)}")`;
}

/**
 * What is known of a run, a bot, a task or a link, as its shape in the state's colour: the one mark
 * for it, wherever it stands. The shape says it without the colour; the word stands beside it or in
 * the control's name. `pulse`: it waits for the user and blinks as the theme does.
 */
export function StateIcon(p: { state: StateName; size?: IconSize; pulse?: boolean; /** Over, or no longer seen: dimmed. */ past?: boolean; class?: string }) {
  return <Icon name={`state.${p.state}`} size={p.size} class={["ui-state", `is-${p.state}`, p.pulse && "is-pulse", p.past && "is-past", p.class].filter(Boolean).join(" ")} />;
}

/**
 * The state of a run (a session, a chat, a tab of them): the theme's own mark for it where it has one (`IconArt.runs`),
 * else the common sign. Bots, tasks and links keep `StateIcon`. `plain`: in the ink of what it stands on.
 */
export function RunMark(p: { state: StateName; size?: IconSize; pulse?: boolean; plain?: boolean; class?: string }) {
  const own = () => iconArt().runs?.[p.state];
  const cls = () => [!p.plain && `ui-state is-${p.state}`, p.pulse && "is-pulse", p.class].filter(Boolean).join(" ");
  return (
    <Show when={own()} fallback={<Icon name={`state.${p.state}`} size={p.size} class={`ui-run ${cls()}`} />}>
      {(d) => (
        <svg class={`ui-icon ui-run ${cls()}`} data-icon={`run.${p.state}`} width={p.size ?? 16} height={p.size ?? 16} viewBox="0 0 16 16" aria-hidden="true">
          <Show when={d().fill}>{(x) => <path class="ui-icon-f" d={x()} />}</Show>
          <Show when={d().line}>{(x) => <path class="ui-icon-l" d={x()} stroke-width="1" vector-effect="non-scaling-stroke" />}</Show>
        </svg>
      )}
    </Show>
  );
}

/** The fold's chevron: to the right when closed, turned down when open. */
export function FoldIcon(p: { open: boolean }) {
  return <Icon name="nav.fold" class={p.open ? "ui-fold is-open" : "ui-fold"} />;
}

/** What an action came to, in one line beside its button. */
export function Outcome(p: { of: { text: string; bad?: boolean } }) {
  return <span class="ui-outcome" classList={{ "is-bad": p.of.bad }}><StateIcon state={p.of.bad ? "failed" : "done"} />{p.of.text}</span>;
}
