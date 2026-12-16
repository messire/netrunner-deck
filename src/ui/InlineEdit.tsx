import { splitProps, type JSX } from "solid-js";
import { focusSoon } from "./focus";

/** What leaving the field does: keep what was typed, or drop it. */
export type InlineEditBlur = "save" | "cancel";

type Native = Omit<JSX.InputHTMLAttributes<HTMLInputElement>, "onBlur" | "ref" | "value">;

/**
 * A name edited in place: the field takes the focus with its text selected once it is in
 * place, Enter saves, Esc cancels (and goes no further), and leaving the field does what
 * `blur` says. It ends once: a blur after Enter or Esc does nothing more. `class` and the
 * native attributes are the screen's (its look stays the screen's field); an `onKeyDown`
 * of the screen runs first.
 */
export function InlineEdit(props: Native & { value: string; blur: InlineEditBlur; onSave: (value: string) => void; onCancel: () => void }) {
  const [own, rest] = splitProps(props, ["value", "blur", "onSave", "onCancel", "onKeyDown"]);
  let done = false;
  const end = (value: string | null) => {
    if (done) return;
    done = true;
    if (value === null) own.onCancel(); else own.onSave(value);
  };
  const onKey: JSX.EventHandler<HTMLInputElement, KeyboardEvent> = (e) => {
    const k = own.onKeyDown;
    if (typeof k === "function") k(e);
    if (e.key === "Enter") end(e.currentTarget.value);
    else if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); end(null); }
  };
  return (
    <input {...rest} value={own.value} ref={(el) => { focusSoon(() => el, { select: true }); }}
      onKeyDown={onKey} onBlur={(e) => end(own.blur === "save" ? e.currentTarget.value : null)} />
  );
}
