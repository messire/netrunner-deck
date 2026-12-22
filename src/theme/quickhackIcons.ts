/**
 * The twenty QUICKHACKS icons (#60). A slot stores only a key
 * (`quickhack.<name>`); the shown theme family gives the picture for it
 * (`ThemeFamily.quickhacks`), so a theme switch keeps the choice. The order
 * is the palette's: five to a row.
 */
export const QUICKHACK_NAMES = [
  "report", "feedback", "analysis", "kill", "broadcast",
  "monitor", "debug", "launch", "security", "hunt",
  "unlock", "processor", "database", "scan", "tools",
  "branch", "shock", "raven", "fire", "target",
] as const;
export type QuickhackName = (typeof QUICKHACK_NAMES)[number];
export type QuickhackIcon = `quickhack.${QuickhackName}`;
export const QUICKHACK_ICONS: readonly QuickhackIcon[] = QUICKHACK_NAMES.map((n) => `quickhack.${n}` as const);
export const DEFAULT_QUICKHACK_ICON: QuickhackIcon = "quickhack.report";

/** The key to show for what a slot has stored: itself, or the default when it is absent, empty or not known here. */
export const iconKeyOf = (stored: unknown): QuickhackIcon =>
  (QUICKHACK_ICONS as readonly unknown[]).includes(stored) ? (stored as QuickhackIcon) : DEFAULT_QUICKHACK_ICON;

/** A family's own drawing of the set. */
export interface QuickhackArt {
  /** `chip`: each icon sits in a drawn chip with contacts; `none`: the picture alone. */
  frame: "chip" | "none";
  /** Picture files, one-colour, used as masks: the ink is the text colour, so both modes share one set. */
  pictures: Readonly<Record<QuickhackIcon, string>>;
}

export const quickhackArt = (frame: QuickhackArt["frame"], file: (name: QuickhackName) => string): QuickhackArt => ({
  frame,
  pictures: Object.fromEntries(QUICKHACK_NAMES.map((n) => [`quickhack.${n}`, file(n)])) as Record<QuickhackIcon, string>,
});
