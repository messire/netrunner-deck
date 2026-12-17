# ADR 0010: Themes, colour modes and lexicons are three separate choices

Status: accepted, 2026-12-16 (TH-01 #17; implemented through TH-07 #23)

## Context

Deck had one look (Netrunner, dark) written straight into `styles.css`, the
components and a few TS tables, and one set of words. We want more looks
later without rewriting screens, a light mode, and plain words for people who
do not want the Cyberpunk lexicon. These are different questions and must not
be one list of presets.

## Decision

Three independent settings, kept on the client only (`localStorage`
`deck.appearance`, versioned, `src/appearance.ts`), never on a deck-server,
an account or a permission:

| Setting | Values | Owner |
| --- | --- | --- |
| Theme family | stable id (`netrunner`) | `src/theme/registry.ts` |
| Colour mode | `dark`, `light`, `system` | `src/theme/engine.ts` |
| Lexicon | `netrunner`, `standard` | `src/lexicon/` |

Changing one never rewrites another. The stored preference and what is shown
are kept apart: a family without the asked mode shows its other mode and the
preference stays, so it comes back with a family that has it.

The user picks them in DECK CONFIG › OPTICS (TH-06 #22), three separate rows
whose choices come from the registries, never from a list in the screen; a
choice that cannot be shown is disabled with its reason, and a stored one that
falls back is shown as stored, with a line saying what is shown instead
([theming.md › Appearance settings](../theming.md#appearance-settings)).

### Theme engine

- **Contract** (`src/theme/contract.ts`). A family has up to two variants,
  one per mode. A variant is a private `palette` (raw values, `--p-*`), the
  full set of `tokens` (roles every screen uses, grouped: surfaces, text,
  lines, accents and states, interactive, domain statuses, typography,
  geometry, elevation, motion, decoration and assets, terminal, chat/code/diff)
  and a `motion` policy (which optional effects the family has).
- **Complete or not offered.** `validateVariant` checks every token, palette
  reference, `var()` cycle and effect switch. An incomplete variant is
  registered but never offered; an unknown id falls back to the default family.
  These are reported apart (`unknown-family`, `family-incomplete`,
  `mode-unavailable`). No variant is made by filtering another (no inverted dark
  as light).
- **One source for CSS and JS.** The engine writes the resolved variant as
  custom properties into one `<style id="deck-theme">` before the first render
  (`src/index.tsx` imports it first) and sets `data-theme`, `data-mode` and
  `data-fx-<effect>` on `<html>`. CSS reads `var(--token)`; TS surfaces (xterm,
  the native window, canvas) read `tokenValue()` / `theme()` from the same
  object. A change rewrites that element and those attributes only: no screen,
  terminal or session is created again.
- **Effects.** An effect runs when the family has it and, if it moves, reduced
  motion is off (`effectOn(e)` for JS, `data-fx-*` for CSS; `glow` stands
  still and stays). JS effects stop their timers and frames when it turns off,
  not just hide (`src/theme/fx.ts`).
- **No theme checks in screens.** Nothing outside `src/theme/` asks which
  theme is shown. Shapes, type and decoration are tokens too (a cut of 0 is a
  rectangle, `none` is no picture). Where markup would really differ, a shared
  component gets a variant slot, never a copy of a screen.
- **Test fixture.** `src/theme/fixtures/plain.ts`: neutral, square, system
  type, no effects or pictures, dark and light. Registered only in development
  builds and tests, never offered in a release. It exists to prove that a new
  family needs no screen changes.

### Lexicon provider

The approved Netrunner Lexicon v1 (#15, `docs/lexicon.md`) is one registered
set; Standard is the second. Labels are built on access from the active set,
so a switch updates every label without a restart. Words never change looks,
and looks never change words.

## Consequences

- Adding a family: a file under `src/theme/themes/`, one line in the
  registry (docs/theming.md). Adding a lexicon: a set in `src/lexicon/`.
- Netrunner Dark is the reference: every migration is compared with captures
  of v0.21.1 (`scripts/visual/`), and any unexplained difference blocks it.
- Netrunner Light, Classic, Zen, Arctic, Orbital are not part of this work.

## Addendum (2026-12-17, ZEN-02 #28)

Zen is the first family with both modes. To draw it without screen changes the contract grew three
generic groups: `type` and `control` (sizes, leadings and control metrics as roles, TH-08 #25) and
`brush` (masks on decorative layers, `border-image` rules, strokes, brand mark, backdrop placement,
blink timing). Families without brushwork spread `NO_BRUSH` and look exactly as before. Three
effects joined the policy: `cycle` (the working glyph, apart from `glitch`), `ink` and `drift`.
A third lexicon set, Zen, reuses Standard for every slot without an approved Zen term.

