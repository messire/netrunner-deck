import { DockHead } from "./SideDock";
import { lexicon } from "../lexicon";

/** CONSTRUCTS (#76): the bots of every linked node. */
export default function Constructs() {
  return <><DockHead tab="constructs" /><div class="hk-list"><div class="hk-empty">▞ {lexicon.empty.constructs}</div></div></>;
}
