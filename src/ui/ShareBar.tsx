import { Scale } from "./Scale";

/** A share of a whole with its figure. In one colour: a share warns of nothing. */
export function ShareBar(p: { /** 0..100; null: not known. */ pct: number | null; text: string }) {
  return <span class="share-bar"><span class="sb-scale"><Scale pct={p.pct} /></span><span class="sb-pc">{p.text}</span></span>;
}
