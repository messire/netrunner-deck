import { For, createMemo, type Accessor, type JSX } from "solid-js";

/**
 * Rows of a list whose items are other objects each time it is built: a row
 * belongs to an id and stays as long as that is in the list, with its focus,
 * its folds and a click in progress; `item` is what stands there now. (Unlike
 * `kept` it copies nothing: for long lists, and items that are read live.)
 */
export function Rows<T extends { id: string }>(p: { each: readonly T[]; children: (item: Accessor<T>, index: Accessor<number>) => JSX.Element }) {
  const byId = createMemo(() => new Map(p.each.map((x) => [x.id, x])));
  const ids = createMemo(() => [...byId().keys()]);
  return (
    <For each={ids()}>{(id, i) => {
      const item = createMemo<T>((was) => byId().get(id) ?? was, byId().get(id)!);
      return p.children(item, i);
    }}</For>
  );
}
