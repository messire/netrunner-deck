/**
 * CYBERWARE › PERSONA: how a messenger's bot sounds (`deck.persona.*`, ADR
 * 0015). The node keeps the text and the plugins apply it; Deck edits it. An
 * edited text that is not saved yet lives here, so that it outlives the page.
 */
import { createSignal } from "solid-js";

/** A message waits no longer for its style (`WITHIN_MS` of the Slack plugins). */
export const LIMIT_MS = 5000;

export interface Persona {
  group: string;
  title: string;
  plugins: string[];
  enabled: boolean;
  text: string;
  /** Its plugins can show a styled message without sending it. */
  preview: boolean;
  /** The last message that went out plain because the style failed. */
  failure: { at_ms: number; why: string } | null;
}

export interface PreviewResult {
  text: string;
  /** Set: the whole message stayed plain. */
  why: string | null;
  /** The blocks that stayed plain. */
  left: { text: string; why: string }[];
  ms: number;
  /** The facts the persona got, null for one that is not known. */
  context?: Record<string, string | boolean | null>;
}

/** The circumstances PREVIEW can try; what each means for a message is the plugin's. */
export const SCENES = ["owner", "colleague", "first", "reply", "automatic", "delegated"] as const;
export type Scene = (typeof SCENES)[number];

type Drafts = Readonly<Record<string, string>>;
const keyOf = (server: string, group: string) => JSON.stringify([server, group]);

/** Pure. `text` as the draft of what is `saved`; the same text again is no draft. */
export function withDraft(drafts: Drafts, key: string, text: string, saved: string): Drafts {
  const { [key]: _, ...rest } = drafts;
  return text === saved ? rest : { ...rest, [key]: text };
}

/** Pure. Without the drafts of a node's bots that are gone: nothing could save them. */
export function withoutGone(drafts: Drafts, server: string, groups: string[]): Drafts {
  const kept = new Set(groups.map((g) => keyOf(server, g)));
  const entries = Object.entries(drafts).filter(([k]) => (JSON.parse(k) as string[])[0] !== server || kept.has(k));
  return entries.length === Object.keys(drafts).length ? drafts : Object.fromEntries(entries);
}

const [drafts, setDrafts] = createSignal<Drafts>({});

export const draftOf = (server: string, group: string): string | undefined => drafts()[keyOf(server, group)];
export const setDraft = (server: string, group: string, text: string, saved: string) => setDrafts((d) => withDraft(d, keyOf(server, group), text, saved));
export const dropGone = (server: string, groups: string[]) => setDrafts((d) => withoutGone(d, server, groups));
/** Whether one of these nodes has a text that is not saved. */
export const unsavedOn = (servers: string[]) => Object.keys(drafts()).some((k) => servers.includes((JSON.parse(k) as string[])[0]));
