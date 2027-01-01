import { Show, type JSX } from "solid-js";
import { StateIcon } from "./Icon";

/**
 * What a card in the conversation asks for.
 * - `menu`: the CLI's own menu, mirrored (pick an option);
 * - `question`: Claude asks or wants a permission;
 * - `plan`: a plan to approve;
 * - `signin`: a sign-in the user must finish (Claude, GitHub).
 */
export type CardKind = "menu" | "question" | "plan" | "signin";

/** `fit`: as wide as the chat lets it. `fill`: the full width of its container (in a dialog). */
export type CardWidth = "fit" | "fill";

const KIND: Record<CardKind, string[]> = { menu: ["chat-menu"], question: ["chat-menu", "ask"], plan: ["chat-menu", "ask", "plan"], signin: ["chat-menu", "ask", "signin"] };

/**
 * A card that waits for the user: the framed block, its heading, then the body (text,
 * options, a field) and a `CardActions` row. The flow behind it is the caller's.
 */
export function ActionCard(p: { kind: CardKind; width?: CardWidth; heading: JSX.Element; children: JSX.Element }) {
  // `gh` is the historical name of the full-width card (first used by the GitHub sign-in).
  return (
    <div class={[...KIND[p.kind], ...(p.width === "fill" ? ["gh"] : [])].join(" ")}>
      <div class="cm-title"><Show when={p.kind !== "signin"}><StateIcon state="input" /></Show>{p.heading}</div>
      {p.children}
    </div>
  );
}

/**
 * A card's action row. `start`: the buttons at the left, after the note; `end`: the note at
 * the left, the buttons at the right.
 */
export function CardActions(p: { align?: "start" | "end"; note?: JSX.Element; children?: JSX.Element }) {
  const end = () => p.align === "end";
  return (
    <div class="cm-foot">{p.note}<Show when={end()}><span class="sp" /></Show>{p.children}<Show when={!end()}><span class="sp" /></Show></div>
  );
}
