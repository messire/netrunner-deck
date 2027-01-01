import { Button, Dialog } from "../ui";

/** One-line text prompt in Deck's own dialog style (centered veil; Enter OK, Esc cancel). */
export default function PromptBox(q: { title: string; value: string; placeholder?: string; okLabel?: string; ok: (v: string) => void; onClose: () => void }) {
  let input!: HTMLInputElement;
  // Read the callbacks before closing: once the owner's signal is null the accessor behind these props is gone.
  const submit = () => { const v = input.value.trim(); const ok = q.ok; q.onClose(); if (v) ok(v); };
  return (
    <Dialog onClose={() => q.onClose()} keys="box" keyStop="all" onEnter={submit} initialFocus={() => input} focus="select"
      title={<>{q.title}</>} icon="action.edit"
      actions={<><Button keyName="Esc" onClick={() => q.onClose()}>CANCEL</Button><Button keyName="Enter" variant="primary" onClick={submit}>{q.okLabel ?? "OK"}</Button></>}>
      <input ref={input} class="ui-field arc-q wide" value={q.value} placeholder={q.placeholder ?? ""} />
    </Dialog>
  );
}
