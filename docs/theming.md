# Theming: families, colour modes, lexicons

Decision and reasons: [ADR 0010](adr/0010-themes-modes-lexicons.md). This page is the reference;
the step-by-step guide (a family, a mode, pictures and geometry, a terminal palette, a lexicon set,
every check, the native-only limits) is [theming-guide.md](theming-guide.md), and what was accepted
and how is [theming-acceptance.md](theming-acceptance.md).

Three settings, independent of each other, stored on this client only
(`localStorage` `deck.appearance`, `src/appearance.ts`):

| Setting | Values | Where it is resolved |
| --- | --- | --- |
| Theme family | id of a registered family | `src/theme/registry.ts` |
| Colour mode | `dark`, `light`, `system` | `src/theme/engine.ts` |
| Lexicon | `netrunner`, `standard`, `zen`; none chosen = the family's own (`ThemeFamily.lexicon`) | `src/lexicon/`, `lexiconOf` in `src/appearance.ts` |

## Appearance settings

DECK CONFIG › OPTICS (Standard: PREFERENCES › APPEARANCE; `src/components/Appearance.tsx`)
offers the three settings side by side, each a `ChoiceGroup` ([ui.md](ui.md#choicegroup)):

| Row (Netrunner / Standard) | Choices come from | Cannot be picked |
| --- | --- | --- |
| CHROME / THEME | `registry.offered(FIXTURES_ENABLED)`: complete families; the test fixture only in development builds, marked TEST FIXTURE | — (an incomplete family is never listed) |
| VISION MODE / COLOR MODE | `MODES` (`dark`, `light`, `system`), checked against `registry.modes(id)` of the family shown | a mode the family has no complete variant for; `system` unless the family has both (switching with the OS needs both). Disabled with the reason as its title, and the row's line says it |
| SLANG / TERMINOLOGY | `LEXICON_IDS`, each named by its own set (`appearance.name`) | — |

The screen holds no list of families, modes or sets: `appearanceView` (`src/appearanceView.ts`)
is a pure function of the registries, the stored preference, the engine's `theme()` and the active
set's words, and returns the items, which are disabled and why, and a line per row. A new family or
set shows up there with no change to the screen (`appearanceView.test.ts` checks that).

**Stored and shown.** The row shows the stored value checked, even when it cannot be shown: a
stored mode the family lacks stays checked (dimmed), and the line says what is shown instead,
"LIGHT is not available for NETRUNNER — showing DARK; your choice is kept". The same for an
unknown or incomplete family id ("ORBITAL is not available in this Deck — showing NETRUNNER").
For `system` the line says what the OS asks for now ("follows the OS · LIGHT now"). Nothing is
rewritten by a fallback: picking another family and coming back shows the stored mode again.

**Stored how.** One record, `localStorage` `deck.appearance`:
`{"v":1,"theme":"netrunner","mode":"dark","lexicon":"netrunner"}` (`src/appearance.ts`).

- No record: Netrunner, dark, Netrunner words (today's Deck). Nothing is written until a change.
- `lexicon` is written only once the user picks a set (#40). While it is absent the shown family's
  own set is used (`ThemeFamily.lexicon`: Classic gives Standard; Netrunner and Zen name none, so
  Netrunner's words), and DECK CONFIG checks that set. A stored `lexicon` is an explicit choice and
  is never changed by a theme or mode switch, so existing records keep their words. RESET drops it.
- Read field by field (`parseAppearance`): a field that is missing, of the wrong type or not a
  known value takes its default, the others are kept. A theme id is only checked for shape, so an
  id this build does not have is kept for a build that has it (the registry resolves it to the
  default). A record without `v` is v1; `migrate` is where a v2 would be read.
- Each setter writes its own field over the current record and nothing else (`setThemePreference`,
  `setModePreference`, `setLexiconPreference`); invalid values are refused. `resetAppearance`
  (RESET OPTICS) writes the defaults of these three fields only (no `lexicon` key); no other key is touched.
- Client only: no deck-server, account or permission is involved.
- Another window: a `storage` event for `deck.appearance` (or `localStorage.clear()`) is read with
  the same parser and taken over (`takeStorageEvent`); an unchanged record changes nothing.

**Applied how.** A change sets the `appearance` signal. The engine rewrites `<style id="deck-theme">`
and `<html data-theme data-mode data-fx-*>`; the lexicon provider's readers re-run. Nothing is
remounted: Deck Config stays open on its section, the choice used keeps the focus (the group's
buttons are keyed by id), a Key Vault field keeps its unsaved text, tabs, terminals and chats stay
the same nodes (`scripts/visual/behaviour.mjs`, `appearance-*`). `system` follows
`prefers-color-scheme` while Deck runs. At start, `/theme-boot.js` applies the stored variant before
the first paint ([Native window and first paint](#native-window-and-first-paint)).

## How a look gets to the screen

```
family/variant (src/theme/themes/*.ts)
  palette   --p-*        raw values, private to the variant
  tokens    --<role>     every role in TOKEN_GROUPS (contract.ts), typed by kind
  motion    effects      which optional effects the family has
      │  engine: one <style id="deck-theme">, <html data-theme data-mode data-fx-*>
      ▼
component tokens / shared UI (src/ui/*.css, src/ui/*.tsx)
      ▼
screens (src/components, App.tsx): layout and logic only
```

- CSS reads `var(--token)`. TS reads `tokenValue(name)` or `theme()` and
  follows `onThemeApplied` for surfaces outside the document. Never a literal.
- The default family's tokens are also written into `index.html` at build time
  (`vite.config.ts`), so the first paint has them before any script runs;
  `/theme-boot.js` swaps in a stored other variant before the body is parsed
  ([Native window and first paint](#native-window-and-first-paint)).
- Effects run only when `effectOn(effect)` is true (the family has it and, for
  an effect that moves, the OS does not ask for reduced motion). CSS animations
  are switched by `:root[data-fx-<effect>="off"]`; JS effects stop their timers
  through `src/theme/fx.ts` ([Effects and motion](#effects-and-motion)).
- The terminal (xterm) and the native window are outside the document: their
  adapters read the same tokens ([Terminal](#terminal)).
- No screen asks which theme is shown. If a family needs a different shape,
  that is a token (a cut of `0px` is a rectangle, `none` is no picture) or a
  variant of a shared component, never a branch in a screen.

## Adding a theme family

1. Create `src/theme/themes/<id>.ts` (or `<id>/index.ts` with its own files) exporting a `ThemeFamily`: a stable `id`
   (lower case, digits, dashes; it is stored, never rename it), a `name`, and
   one or both variants.
2. Each variant: a `palette` of raw values, every token of the contract
   (TypeScript refuses a missing one), and a `motion` policy.
3. Add the family to the list in `src/theme/registry.ts` and to `bootScript([...])` in
   `vite.config.ts` (first paint in the stored choice).
4. Run `npm run typecheck && npm test`. `validateVariant` rejects missing or
   unknown tokens, `var()` with a fallback, references to missing palette
   entries or tokens, cycles, values of the wrong kind and values that could
   break out of their declaration. An incomplete variant is registered but
   never offered.
5. Look at it: `npm run dev`, DECK CONFIG › OPTICS (Standard: PREFERENCES ›
   APPEARANCE). The family is offered there without any change to the screen.

Optional: `quickhacks`, the family's drawing of the twenty QUICKHACKS icons
(#60), made with `quickhackArt(frame, file)`. A slot stores only a key
(`quickhack.<name>`, the list is in `src/theme/quickhackIcons.ts`), so a theme
switch keeps the choice. The files (`src/assets/quickhacks/<family>/<name>.svg`)
are one-colour masks filled with the text colour, one set for both modes;
`frame: "chip"` puts each into a chip with contacts that `styles.css` draws. A
family without its own set shows the default family's.

A family may have only one mode. It is then not offered for the other; a user
who asked for that mode sees the family's own mode, and their choice is kept.

## Adding a colour mode to a family

Add the second variant to the family file. Do not derive it with filters or by
inverting the other one: give it its own palette and tokens.

## Token catalogue

`TOKEN_GROUPS` in `src/theme/contract.ts` is the source; 550 tokens in 26
groups. The kind is `color` unless shown.

| Group | Tokens | Names |
| --- | --- | --- |
| surface | 25 | `surface-app`, `surface-panel`, `surface-field`, `surface-field-translucent`, `surface-control`, `surface-chrome`, `surface-tabstrip`, `surface-side-panel`, `surface-terminal`, `surface-plate`, `surface-plate-soft`, `surface-plate-firm`, `surface-plate-quiet`, `surface-card`, `surface-inset`, `surface-code`, `surface-code-detail`, `surface-well`, `surface-well-strong`, `surface-media`, `surface-name-tab`, `surface-banner-danger`, `surface-badge`, `surface-tint`, `surface-on-selected` |
| overlay | 8 | `overlay-scrim`, `overlay-scrim-soft`, `overlay-scrim-strong`, `overlay-drop`, `overlay-wash-side`, `overlay-wash-main`, `overlay-wash-header`, `backdrop-dot` |
| text | 26 | `text-default`, `text-muted`, `text-dim`, `text-accent`, `text-label`, `text-heading`, `text-figure`, `text-highlight`, `text-on-highlight`, `text-on-brand`, `text-on-brand-accent`, `text-on-danger`, `text-on-selected`, `text-on-selected-muted`, `text-on-solid`, `text-on-attention`, `text-on-hover-solid`, `text-danger`, `text-danger-control`, `text-warning`, `text-success`, `text-link`, `text-link-hover`, `text-code-output`, `text-inactive-card`, `text-placeholder` |
| line | 13 | `line-default`, `line-subtle`, `line-field`, `line-accent`, `line-quiet`, `line-brand`, `line-highlight`, `line-muted`, `line-frame`, `line-frame-hover`, `line-frame-muted`, `line-selected`, `line-connector` |
| accent | 10 | `accent-primary`, `accent-brand`, `accent-highlight`, `danger`, `danger-bg`, `warning`, `warning-bg`, `success`, `info`, `attention` |
| interactive | 21 | `interactive-hover-bg`, `interactive-hover-bg-soft`, `interactive-hover-bg-faint`, `interactive-hover-chrome`, `interactive-hover-solid`, `interactive-hover-mix`, `interactive-press-mix`, `interactive-selected`, `interactive-checked`, `focus-ring`, `focus-field`, `focus-field-attention`, `selected-marker`, `checked-on`, `checked-off`, `check-accent`, `invalid`, `selection-text-bg`, `scrollbar-thumb`, `scrollbar-thumb-hover`, `opacity-disabled` (number) |
| status | 48 | `status-run-working`, `status-run-working-soft`, `status-run-blocked`, `status-run-blocked-emphasis`, `status-run-idle`, `status-run-idle-faint`, `status-run-idle-soft`, `status-run-recent`, `status-run-shell`, `status-daemon-running`, `status-daemon-done`, `status-daemon-failed`, `status-daemon-stopped`, `status-daemon-default`, `status-link-online`, `status-link-connecting`, `status-link-degraded`, `status-link-offline`, `status-link-off`, `status-link-new`, `status-quota-q0`, `status-quota-q1`, `status-quota-q2`, `status-quota-q3`, `quota-segment-off`, `status-sync-conflict`, `status-sync-here`, `status-sync-there`, `status-sync-new`, `status-sync-deleted`, `status-sync-same`, `status-sync-summary`, `status-step-default`, `status-step-ok`, `status-step-running`, `status-step-error`, `status-update-default`, `status-update-pending`, `status-update-restored`, `status-update-failed`, `status-git-behind`, `status-git-ahead`, `status-archive-active`, `status-archive-restored`, `status-archive-failed`, `status-archive-pending`, `status-file-uploading`, `status-file-error` |
| entity | 11 | `entity-repo`, `entity-worktree`, `entity-session`, `entity-pane`, `entity-shell`, `entity-personal`, `entity-agent`, `entity-user`, `entity-branch`, `entity-skill`, `entity-command` |
| typography | 19 | `font-display` (font), `font-text` (font), `font-mono` (font), `font-fault` (font, the fault screen), `weight-display` (number), `case-display` (keyword), `weight-medium` (number), `weight-strong` (number), `weight-control` (number), `weight-heavy` (number), `weight-extra` (number), `weight-black` (number), `tracking-fine` (length), `tracking-meta` (length), `tracking-control` (length), `tracking-label` (length), `tracking-heading` (length), `tracking-display` (length), `tracking-wide` (length) |
| geometry | 7 | `border-hairline` (length), `border-marker` (length), `border-bar` (length), `radius-inline` (length), `radius-block` (length), `radius-tile` (length), `radius-media` (length) |
| elevation | 13 | `shadow-menu` (shadow), `shadow-menu-wide` (shadow), `shadow-palette` (shadow), `shadow-window` (shadow), `shadow-dialog` (shadow), `shadow-popover` (shadow), `shadow-dropdown` (shadow), `shadow-badge` (shadow), `glow-accent`, `glow-accent-soft`, `glow-media`, `glow-attention`, `glow-brand` |
| tree | 14 | `tree-row-line`, `tree-repo-line`, `tree-repo-bracket`, `tree-server-fill`, `tree-server-line`, `tree-session-fill-hover-flat`, `card-active-fill`, `card-number-line-inactive`, `tree-row-fill-hover` (paint), `tree-fill-selected` (paint), `tree-session-fill-hover` (paint), `tree-session-fill-selected` (paint), `tree-worktree-fill` (paint), `tree-worktree-fill-hover` (paint) |
| create | 16 | `create-session-line`, `create-session-glow`, `create-worktree-line`, `create-worktree-line-hover`, `create-worktree-fill`, `create-worktree-fill-hover`, `create-worktree-glow`, `create-repo-line`, `create-repo-fill`, `create-repo-fill-hover`, `create-repo-glow-soft`, `create-account-line`, `create-account-fill`, `create-account-fill-hover`, `create-account-glow`, `create-account-glow-soft` |
| panels | 9 | `command-card-line`, `command-card-line-personal`, `command-card-fill-hover` (paint), `section-fill-hover`, `drop-target-fill`, `progress-track`, `tag-fill`, `tag-line`, `tag-count` |
| chat | 25 | `chat-agent-rim`, `chat-agent-fill`, `chat-user-rim`, `chat-user-fill`, `chat-tool-rim`, `chat-tool-fill`, `chat-compact-fill`, `chat-question`, `chat-question-bg`, `chat-question-bg-hover`, `chat-blocked-bg`, `chat-prompt`, `chat-thumb-line`, `chat-chip-line`, `chat-badge-line`, `code-inline-bg`, `code-inline-line`, `composer-code-mark`, `composer-code-ring`, `diff-add-text`, `diff-add-bg`, `diff-del-text`, `diff-del-bg`, `xterm-bubble-agent-fill`, `xterm-bubble-user-fill` |
| terminal | 27 | `term-background`, `term-foreground`, `term-cursor`, `term-cursor-accent`, `term-selection`, `term-black`, `term-red`, `term-green`, `term-yellow`, `term-blue`, `term-magenta`, `term-cyan`, `term-white`, `term-bright-black`, `term-bright-red`, `term-bright-green`, `term-bright-yellow`, `term-bright-blue`, `term-bright-magenta`, `term-bright-cyan`, `term-bright-white`, `term-dialogue-user`, `term-dialogue-agent`, `term-composition-bg`, `term-composition-fg`, `term-font` (font), `term-min-contrast` (number) |
| effects | 18 | `fx-channel-a`, `fx-channel-b`, `fx-slice-title`, `fx-slice-a`, `fx-slice-b`, `fx-slice-c`, `fx-flash`, `fx-void`, `fx-scan-light`, `fx-scan-accent`, `fx-scan-accent-soft`, `fx-reveal-sweep` (paint), `fx-title-fringe` (shadow), `fx-title-fringe-hot` (shadow), `fx-slice-fringe` (shadow), `fx-scanlines` (image), `fx-scanlines-hot` (image), `fx-badge-glow` |
| shape | 19 | `cut-control`, `cut-control-small`, `cut-mark`, `cut-chip`, `cut-state`, `cut-state-mark`, `cut-step`, `cut-row`, `cut-plate`, `cut-card`, `cut-menu-wide`, `cut-panel`, `cut-window`, `slant-tab`, `slant-plate`, `slant-name`, `slant-branch`, `slant-segment`, `slant-row-tab` (all length) |
| type | 50 | `size-*` (length, 41 roles: text, message, document, heading, title, name, label, control, badge, field, meta, caption, micro, code, figure, glyph, markdown heading and code), `leading-*` (number, 9: body, field, message, message-dense, code, code-dense, diff, dense, loose) |
| control | 12 | `control-height`, `control-height-compact`, `control-pad`, `control-pad-compact`, `control-gap`, `control-gap-compact`, `mark-height`, `mark-height-compact`, `mark-pad`, `mark-pad-compact`, `mark-gap`, `mark-gap-compact` (all length) |
| brush | 38 | `mask-plate`, `mask-plate-selected`, `mask-control`, `mask-mark`, `mask-mark-frame`, `mask-segment`, `mask-segment-2`, `mask-segment-3`, `rule-side`, `rule-bar`, `stroke-heading`, `stroke-active`, `brand-mark`, `backdrop-aside-mist` (image); `rule-side-width`, `rule-bar-width`, `stroke-heading-height`, `stroke-active-height`, `brand-mark-size`, `brand-mark-gap`, `backdrop-aside-mist-height` (length); `plate-line`, `plate-fill`, `logo-ink`, `tab-current-ink`, `view-current-ink`, `chat-question-line`; `logo-fill`, `tab-current-fill`, `view-current-fill` (paint); `mask-message`, `mask-message-rim`, `mask-step`, `mask-step-rim` (any: whole `mask` values), `backdrop-side-place`, `backdrop-main-place`, `backdrop-aside-place`, `motion-blink` (any) |
| mark | 61 | ZEN-FIX (#31–#36) and `tree-mark-*` (#40), see [Marks and outlines](#marks-and-outlines): `view-glyph`, `seal-*`, `arrow-clip*`, `mask-arrow*`, `mask-connector`, `connector-height`, `rule-connector*`, `create-edge`, `mask-outline`, `outline-weight`, `plate-weight`, `create-*-ink`, `create-session-fill*`, `status-active-*`, `text-on-status-active`, `text-*-on-tint`, `mask-state-*`, `state-mark-border`, `state-ink`, `cell-frame-weight*`, `status-run-idle-label`, `tab-overlap`, `tab-fill*`, `rule-tab*`, `dialog-*`, `mask-dialog`, `scroll-edge` |
| decoration | 8 | `backdrop-pattern` (image), `backdrop-side` (image), `backdrop-main` (image), `backdrop-aside` (image), `glyph-working` (image), `frame-corner` (length), `frame-bracket` (length), `frame-dash` (length) |
| chart | 3 | `chart-fill`, `chart-empty`, `chart-mark`: the usage chart, see [UsageChart](ui.md#sharebar-usagechart) |
| quota | 6 | `quota-segment`, `quota-gap`, `quota-segment-min`, `quota-height`, `quota-height-compact` (length), `quota-glow` (number) |

What the groups are for:

- **surface**, **overlay**: fills, from the app background to fields, plates
  and menus; scrims and washes laid over pictures. Plates are four opacity
  levels of one fill: `surface-plate` (.82: session rows, state boxes, cards,
  the map), `-firm` (.78: repository header), `-soft` (.75: tree rows, command
  cards), `-quiet` (.6: dashed creation buttons, range chips, metadata blocks).
  Scrims are three levels: `overlay-scrim-soft` (palette), `overlay-scrim`
  (dialogs), `overlay-scrim-strong` (image zoom); `overlay-drop` is the drop
  target. `surface-tint` is a faint accent-tinted row, `surface-on-selected`
  a chip that sits on a selected fill.
- **text**, **line**: ink and rules by role. `text-on-<fill>` is ink on that
  fill only (see [Fills and their ink](#fills-and-their-ink)). `line-field` is
  the contour of fields and selects; `line-frame*` the chamfered frames.
- **accent**: the family's few signal hues by meaning (primary, brand,
  highlight, danger, warning, success, info, attention).
- **interactive**: hover, pressed, selected, checked, focus, invalid, disabled
  (`opacity-disabled` is a number). `interactive-hover-solid` is the solid
  hover of a dropdown list (with `text-on-hover-solid`).
  `interactive-hover-mix` / `interactive-press-mix` are what a control's hue is
  mixed toward with `color-mix()` on hover / press (and for the quiet button's
  text and a solid badge's edge): white and near-black on Netrunner's dark
  ground; a light variant gives dark colours for both, so hover and press
  darken. `focus-field` is a focused field's contour, `focus-field-attention`
  that of a field inside a question card.
- **status**: domain states. One name per state; where one state is painted
  two ways, a suffix says how, not where: `-soft` (calmer paint for running
  text: the chat header and activity lines), `-emphasis` (the stronger paint
  of dense indicators: the activity matrix), `-faint` (the dimmest step). So
  `status-run-working` (tree and matrix) and `-working-soft` (chat),
  `status-run-blocked` and `-blocked-emphasis`, `status-run-idle`, `-idle-faint`
  (matrix) and `-idle-soft` (chat), `status-run-recent` (active a moment ago).
  Plus daemons, links, quota zones `q0–q3`, sync (with `status-sync-summary` for
  a count over many files), steps, updates, git, archives, files.
- **entity**: the kinds of thing Deck shows (repository, worktree, session,
  pane, shell, agent, …). Chat bubbles in the terminal use `entity-agent` /
  `entity-user` for their line, like the chat's own bars.
- **typography**: three families, the display weight and case, a weight scale
  and a tracking scale ([Type and geometry](#type-and-geometry)).
- **geometry**: border widths and radii that shape the style.
- **elevation**: drop shadows (`shadow` kind, whole values) and glow colours.
- **tree**, **create**, **panels**, **chat**: component roles that no generic
  role covers, named by the component (the run tree and account cards, the
  creation buttons, command cards / section headers / tags / progress, chat
  bubbles, code and diff). See [Why some tokens have one reader](#why-some-tokens-have-one-reader).
- **terminal** (`term-*`): what xterm paints ([Terminal](#terminal)): its
  ground and default ink, caret and the ink under a block caret, selection,
  the 16 ANSI colours, the tint Deck gives the dialogue text it frames, the IME
  composition box, the font, and the contrast floor (`1` = off).
- **effects** (`fx-*`): hues and layers used only by effects (glitch channels
  and slices, flashes, scan lights, the reveal sweep, scanlines). A family
  without the effect can give them anything valid; the fixture uses neutral
  colours and `none`. When they run is the motion policy
  ([Effects and motion](#effects-and-motion)).
- **shape**: how far each chamfer cuts a corner and how far each slanted edge
  leans ([Shapes](#shapes-cuts-and-slants)).
- **decoration**: pictures, the backdrop pattern, frame ornaments and the
  working glyph ([Decoration and pictures](#decoration-and-pictures)).
- **quota**: QuotaBar's segment geometry and glow strength
  ([ui.md › QuotaBar](ui.md#quotabar)).

### Fills and their ink

Every fill that carries text has its own ink token, and no ink token is used as
a fill. `theme.test.ts` checks each pair for 4.5:1 in both fixture modes.

| Fill | Ink | Where |
| --- | --- | --- |
| `interactive-selected` | `text-on-selected` | Deck Config nav, Key Vault machine tabs, CATALOGUE / SYNC |
| `tree-fill-selected`, `tree-session-fill-selected` | `text-on-selected` | selected tree rows and sessions |
| `tree-fill-selected` | `text-on-selected-muted` | the path before a selected pinned row's name (INPUT REQUIRED list) |
| `interactive-hover-solid` | `text-on-hover-solid` | Key Vault copy menu |
| `accent-brand` | `text-on-brand` | the active view tab and the logo |
| `accent-brand` | `text-on-brand-accent` | the scope menu's caret on the active DECK tab |
| `accent-highlight` | `text-on-highlight` | the active terminal tab |
| `danger` | `text-on-danger` | close-window hover, remove-chip hover |
| `attention` | `text-on-attention` | the NEW badge (uplink), the warning triangle |
| `accent-primary`, `interactive-checked`, `success`, `danger` (control hues) | `text-on-solid` (`--ui-ink`) | primary and armed buttons, a pressed tag, a solid state badge |

A chip on a filled item uses a surface role (`surface-panel` for the scope chip
on the active view tab and the turned-over warning triangle on a selected nav
item).

### Contrast

`theme.test.ts › contrast` checks, in each variant: the pairs above (4.5:1);
`text-default`, `-muted`, `-dim`, `-label`, `-accent`, `-heading`, `-figure`,
`-highlight`, `-danger`, `-warning`, `-success`, `-link` on `surface-app` and
`surface-panel` (4.5:1); `line-field` on `surface-field` and `line-quiet` (a
button's contour at rest) on `surface-control` (3:1); the quiet button's text
(`text-muted` mixed 80/20 toward `interactive-hover-mix`) on `surface-control`
(4.5:1). Translucent colours are laid over `surface-app`; a gradient counts by
its weakest stop. The fixture passes all of them in both modes.

Netrunner Dark is the reference and is not changed here. Its pairs under the
threshold are listed in the test (`NETRUNNER_LOW`), so a new one fails:

| Pair | Ratio |
| --- | --- |
| `tree-fill-selected` → `text-on-selected` (dark ink on the crimson selection) | 2.01 |
| `tree-fill-selected` → `text-on-selected-muted` (the path of a selected pinned row: v0.21.1 kept `text-muted` there) | 1.06 |
| `accent-brand` → `text-on-brand-accent` (the cyan caret on the red DECK tab) | 2.34 |
| `tree-session-fill-selected` → `text-on-selected` | 2.30 |
| `surface-app` → `text-muted` | 3.43 |
| `surface-panel` → `text-muted` | 3.33 |
| `surface-field` → `line-field` (field contour) | 1.33 |

### Type and geometry

Weights, tracking, border widths and radii that shape the look are roles, a
small scale named by purpose, not one per number:

| Token | Netrunner | Fixture | For |
| --- | --- | --- | --- |
| `weight-medium` | 500 | 400 | key names in the chat hints |
| `weight-strong` | 600 | 500 | labels, names, counts |
| `weight-control` | 650 | 500 | button labels |
| `weight-heavy` | 700 | 600 | headings, plates, figures |
| `weight-extra` | 800 | 600 | message author lines |
| `weight-black` | 900 | 700 | logo, view tabs, dialog titles |
| `tracking-fine` | .3px | 0 | paths and metadata in mono |
| `tracking-meta` | .5px | 0 | small mono labels, small buttons |
| `tracking-control` | .7px | 0 | button labels |
| `tracking-label` | 1px | 0 | labels and names |
| `tracking-heading` | 1.5px | 0 | section titles, column heads |
| `tracking-display` | 2px | 0 | display headings, view tabs |
| `tracking-wide` | 3px | 0 | the drop target; ×2 for the device code |
| `border-hairline` | 1px | 1px | rules, frames and field contours of plain boxes |
| `border-marker` | 1.5px | 1px | state markers (link dot, running step) |
| `border-bar` | 2px | 3px | accent bars (a side bar of a row, the active tab underline, the drop target) |
| `radius-inline` / `-block` / `-tile` / `-media` | 4 / 6 / 8 / 10px | 0 | inline code and marks / code blocks and the attach button / file chips and pending images / image thumbnails |

Three one-off nudges are derived from the scale so a theme without tracking
has none: `calc(var(--tracking-label) * .2 / .4 / .6)`.

Type sizes, line heights and the metrics of the shared controls are tokens too
(TH-08 #25, groups `type` and `control`). A size is named by the role of the
text (`size-name` a session or repository name, `size-meta` metadata,
`size-caption` small captions, `size-code` code), not by its number: roles
that share a size today are two names, so a family can move one without the
other. `DECK_TYPE` (`src/theme/shared.ts`) holds Deck's scale as v0.21.1 drew
it; a family spreads it and overrides roles. `hardcoded.test.ts` refuses a
literal `font-size`, `line-height` or size in a `font` shorthand outside its
listed exceptions, in a stylesheet or a style object, and px heights, paddings and
gaps on the shared controls. The map of the roles is in
[theming-inventory.md](theming-inventory.md#15-type-and-control-roles-th-08-25).

Stay literal, on purpose: line heights that fit text into a fixed box (`20px`,
`1`, `normal`, the 22px caret, the 18px tag) and the few exceptions listed in
`hardcoded.test.ts` (`TYPE_ALLOWED`); layout sizes; `letter-spacing:0` and
`font-weight:400` (resets that undo an inherited value); the 1px contours, the
1px offsets that run a clip outside the box, and the 1.5px inner markers of
the chamfered constructions (the cuts themselves are shape tokens:
[Shapes](#shapes-cuts-and-slants)); outline widths of focus rings;
`border-radius:50%` (a circle is a shape, not a style); icon shapes drawn with
`clip-path` (chevrons, arrows, the warning triangle, the error cross). Radii
elsewhere are 0.

### Shapes: cuts and slants

A chamfer is a corner cut at 45°; a slant is a straight edge that leans. Both
are `shape` tokens named by what they shape, a small scale:

| Token | Netrunner | Fixture | Shapes |
| --- | --- | --- | --- |
| `cut-control` / `-small` | 6 / 4px | 0 | Button (`--ui-cut`), small button and Tag |
| `cut-mark` | 3px | 0 | small Badge, the matrix legend squares |
| `cut-chip` | 6px | 0 | the fold summary chips |
| `cut-state` / `cut-state-mark` | 7 / 5px | 0 | a session's state box and its inner mark (tree and activity matrix), the box corner of + NEW RUN |
| `cut-step` | 8px | 0 | chat step rows (tool, fold), the folded account card |
| `cut-row` | 9px | 0 | session rows, + NEW RUN, terminal chat bubbles, the compaction note |
| `cut-plate` | 10px | 0 | section plates, context menus, chat messages, the account card's name and active tabs |
| `cut-card` | 11px | 0 | tree rows, repository headers (and their brackets), account cards, the activity map, command cards |
| `cut-menu-wide` | 12px | 0 | the server menu |
| `cut-panel` | 14px | 0 | the palette, dialogs |
| `cut-window` | 16px | 0 | DECK CONFIG |
| `slant-tab` | 10px | 0 | title-bar logo, terminal tabs, view tabs, the stripe before OPEN REPOSITORY |
| `slant-plate` | 14px | 0 | worktree tabs, + NEW WORKTREE / OPEN REPOSITORY plates, the account card's name tab |
| `slant-name` | 12px | 0 | the folded account card's name tab |
| `slant-branch` | 9px | 0 | the branch tab of an update offer |
| `slant-segment` | 2px | 0 | task progress segments, QuotaBar card segments |
| `slant-row-tab` | 25% | 0% | the slanted side tab of a tree row (how far its right edge is shorter, top and bottom, as a share of its height) |

Every `clip-path` of these shapes reads its token, so `0px` gives a plain
rectangle. A chamfered frame draws its diagonal edge with a gradient (a CSS
border would be cut off by the clip); that edge, and any inner layer's offset,
is written as Netrunner's own value at Netrunner's cut, scaled by the token:
`calc(var(--cut-card) * 7.4 / 11)`. Netrunner computes exactly the old value;
another cut scales it; a cut of 0 draws no diagonal at all. Where one rule
serves two cuts (chat messages and step rows) the scaled edge is a local
variable (`--edge`). The repository header's corner brackets follow
`cut-card` too.

### Decoration and pictures

Decorative layers belong to the family. Each is a `decoration` token; `none`
(pictures, pattern) or `0px` (ornaments) leaves the layer out, and nothing in
them carries text or state:

| Token | Netrunner | Fixture | Layer |
| --- | --- | --- | --- |
| `backdrop-pattern` | dot grid (`radial-gradient` of `backdrop-dot`) | `none` | `body:before` |
| `backdrop-side`, `backdrop-main`, `backdrop-aside` | `bg-left.jpg`, `bg-center.jpg`, `bg-right.jpg` | `none` | sidebar, main area, quickhacks panel (under `overlay-wash-*`) |
| `glyph-working` | `think-sprite.png` | `none` | the working glyph (chat, quickhacks); the words next to it carry the state |
| `frame-corner` | 14px | 0 | the terminal's corner brackets |
| `frame-bracket` | 64px | 0 | the repository header's corner brackets |
| `frame-dash` | 2px | 0 | the repository header's dashes |

Where each backdrop sits is a brush token (`backdrop-side-place`,
`backdrop-main-place`, `backdrop-aside-place`: position/size, repeat and
attachment; Netrunner's are the v0.21.1 values). A backdrop may be several
layers: the place applies to the last one, earlier layers carry their own
(Zen's aside is a picture of its own per mode, placed like the others).

### Brush and ink

The `brush` group lets a family paint lines and fills instead of drawing them
(ZEN-02 #28). Every slot is generic; `NO_BRUSH` (`src/theme/shared.ts`) gives
values under which the CSS draws exactly what it drew before, so Netrunner and
the fixture spread it.

| Slot | Laid on | Without brushwork |
| --- | --- | --- |
| `mask-plate`, `mask-plate-selected` | the fill layers of tree rows, session rows, repository headers, quickhack cards, account cards, the folded account card (`mask` on their `:before` / `:after`) | `none` |
| `mask-message`, `mask-step` | the fill (`:after`) of chat bubbles; of tool and fold steps, compact notes. Whole `mask` values: Zen lays an even centre and a dry band along each edge, so the wash under the text is even | `none` |
| `mask-message-rim`, `mask-step-rim` | the rim and side bar (`:before`) of the same: Zen keeps it to a broken line along the edges | `none` |
| `mask-control` | `.ui-shape::before`, the face of every shared button | `none` |
| `mask-mark`, `mask-mark-frame` | state marks (dots, diamonds, matrix cells) and their frames | `none` |
| `mask-segment`, `-2`, `-3` | each QuotaBar segment, the three shapes in turn by position: a print per segment, still fully on or off | `none` |
| `rule-side` / `-width`, `rule-bar` / `-width` | `border-image` of the side panels' edges, the title bar, tab strip, view headers, key bar and composer | `none` / `0px`: the hairline border draws |
| `stroke-heading` / `-height` | under section plates | `none` |
| `stroke-active` / `-height` | under the active tab and the active view tab | `none` |
| `plate-line`, `plate-fill` | the plate's frame colour and its inner fill | the roles they always were |
| `logo-fill` / `logo-ink`, `tab-current-*`, `view-current-*` | the logo block, the active tab, the active view tab | brand / highlight fills as before |
| `brand-mark` / `-size` / `-gap` | `.logo:before` (Zen: the hanko seal) | `none` / `0px` |
| `chat-question-line` | the border of a question menu | `chat-question` |
| `backdrop-aside-mist` / `-height` | `.hacks:before`, mist over the bottom of the right panel; `drift` clears it | `none` / `0px` |
| `motion-blink` | the blocked-state blink (`ss-blink`): Netrunner's hard steps, Zen's soft pulse | `1.2s steps(2,start) infinite` |

A mask never covers text, a focus ring or a hit area: it is set only on layers
that carry none. Masks and strokes are fixed pictures made once
(`scripts/zen-art`), never geometry computed per render.

Pictures are files of the family: the theme file names them with
`new URL("../../assets/<file>", import.meta.url)`, so Vite serves them in
development (`/src/assets/…`, the same URL as before) and fingerprints them in
a build. The first-paint copy of the default tokens in `index.html` leaves
`url()` tokens out (`none`); the engine applies the theme with its pictures
before the first render. Washes over the pictures are colours
(`overlay-wash-*`); position, size and `fixed` attachment stay in CSS.

### Marks and outlines

The `mark` group (ZEN-FIX #31–#36) lets a family draw the remaining signs and
frames its own way. `NO_BRUSH` gives the values under which the CSS draws what
it drew before; no screen knows which family is on.

| Slot | Laid on | Without brushwork |
| --- | --- | --- |
| `view-glyph`; `seal-deck`, `seal-loadout`, `seal-uplink`, `seal-archive`, `seal-telemetry`, `seal-size`, `seal-lift`, `seal-ink` | the sign before a view tab's name (`.vseal`, chosen by the view's id in `data-view`): text `content`, or a seal picture painted in `seal-ink` | `"▞"`, `none`, `0px`, `transparent` |
| `arrow-clip`, `arrow-clip-filter`; `mask-arrow`, `mask-arrow-filter` | the fold arrows (`.arr`: closed, open = turned 90°, the "active only" filter) | the clip-path triangle and diamond, `none` |
| `mask-connector`, `connector-height`; `rule-connector`, `rule-connector-width` | the worktree rule and the create buttons' lines; the worktree's vertical guide (`border-image`) | `none`, `1px`; `none`, `0px` |
| `create-edge`, `mask-outline`, `outline-weight`, `plate-weight` | the create buttons (+ NEW RUN, + NEW WORKTREE, + OPEN REPOSITORY, + ADD ACCOUNT): their dashed border style, the frame layer (`.cp`: a solid plate, or an open brush outline) and how much of the outline and of the drawn hover frame shows | `dashed`, `none`, `0`, `1` |
| `create-*-ink`, `create-session-fill*` | the label of each create button; + NEW RUN's fill | the roles they always were |
| `status-active-line`, `status-active-fill`, `text-on-status-active` | an account card's ACTIVE mark: its rim, fill and label | `accent-primary`, `card-active-fill`, `text-accent` |
| `text-accent-on-tint`, `text-danger-on-tint`, `text-success-on-tint`, `text-warning-on-tint` | the label of a shared button or tag while its fill is tinted with its own hue (hover, pressed, checked, active) | the rest label |
| `mask-state-working`, `-blocked`, `-recent`, `-idle`, `-shell`; `state-mark-border`, `state-ink` | the session map's state mark (`.smk`, one renderer for the cells and the legend): a shape per state, the square's contour, how much of the state colour fills the shape | `none`, `1.5px`, `0` |
| `tree-mark-working`, `-blocked`, `-idle`, `-shell`; `tree-mark-border`, `tree-mark-ink` | the state mark beside a session row in the tree (`.ss-st:after`): its mask per state, its contour, how much of the state colour fills the mask (#40). A family with shapes per state gives the `mask-state-*` here, so the tree, the map and its legend agree | `mask-mark`, `1.5px`, `0` |
| `cell-frame-weight`, `cell-frame-weight-hover`, `status-run-idle-label` | a map cell's frame at rest and on hover; the idle label's ink. The current session also gets `stroke-active` under its cell | `1`, `1`, `status-run-idle-faint` |
| `tab-overlap`, `tab-fill`, `tab-fill-hover`, `rule-tab`, `rule-tab-width` | the tab strip: how far tabs lie over each other, their ground, the stroke between two tabs | `-8px`, `transparent`, `none`, `0px` |
| `dialog-frame`, `dialog-paper`, `mask-dialog`, `dialog-seal`, `dialog-seal-size` | a Dialog's box: frame colour, paper, the paper's mask (whole value), a small seal in its top right corner under the text | `line-brand`, `surface-panel`, `none`, `none`, `0px` |
| `scroll-edge` | the shadow along the moving edges of the `scroll` effect | `none` |

Zen: the four views carry seals (田 deck, 工 loadout, 上 pull log, 回 archive,
carved out of vermilion stamps); arrows are two brush strokes; connectors and
the worktree guide are dry strokes; the create buttons an open outline over a
dry print; the map's states a moss print (working), a double vermilion ring
(input required), an ochre half circle (active), an open grey ensō (idle) and
an indigo smear (shell); tabs sit apart with a short stroke between them;
dialogs are paper with ragged sides and a seal.

### Sidebar panels

The `section` group (#37) makes RUNS, IDENTITIES and ACTIVITY MATRIX panels
(`.spanel` in Sidebar.tsx): the header, the body and its actions on one backing.
Folded, the backing and the frame go; the header and its compact indication stay.
The decor is two pseudo-elements under the content and takes no clicks.

| Slot | Laid on | Netrunner (`NO_BRUSH`) | Zen |
| --- | --- | --- | --- |
| `panel-gap`, `panel-pad-x`, `panel-pad-bottom` | space between panels, inside a panel | 14px, 8px, 12px | 16px, 10px, 14px |
| `panel-fill`, `panel-mask`, `panel-cut` | the backing, its mask (whole value), its cut bottom-right corner | near-black wine (Netrunner's own `wine-950`), `none`, `cut-panel` | `paper-field` sheet with ragged sides, 0 |
| `panel-frame`, `panel-corner`, `panel-line` | the frame over the backing (whole `background` value) and the two colours it reads | short `accent-brand` corner strokes, the cut, sides in `line-frame-muted` broken in places | one brush line closing the sheet |
| `panel-head-line`, `panel-head-fill`, `panel-head-pad` | the header plate's outline, fill and left padding | transparent, transparent, 0 | the `plate-*` it always had |
| `panel-title-fill`, `panel-title-ink`, `panel-title-slant`, `panel-title-pad` | the title's own plate | `accent-brand` plate with a slanted right edge, `text-on-brand` | a stroke of ink: `ink-strong` with `paper-0` letters (milky on black by day, dark on a pale stroke by night) |
| `panel-title-mask`, `panel-title-grow`, `panel-title-tail` | the plate's mask (whole value), its share of the header's free room against the rule (1), the part of it at the right kept clear of the label | `none`, 0, 0px | the three-part brush (below), 2 (about two thirds; it gives way to the badge and arrow), 52px of dry tail |
| `panel-title-font`, `panel-title-size`, `panel-title-weight` | the title's type | `font-display`, `size-heading`, `weight-display` (as before) | Kurale (Latin and Cyrillic) before Shippori Mincho, 16px, 400 |
| `panel-seal-runs`, `panel-seal-identities`, `panel-seal-map`, `panel-seal-size` | the panel's seal after the title, in `seal-ink` | `none`, 0px | 川 runs, 主 identities, 目 the matrix (ronin.py), 15px |
| `panel-rule` | the line from the title to the indicators and the arrow | `line-frame` | transparent |
| `card-active-frame` | the frame of the active identity's card | `accent-primary` | `vermilion-soft` |
| `create-side-weight` | how much of the side lines of OPEN REPOSITORY and ADD IDENTITY shows | .35 | 1 |

### Key button

The `key` group (#38) draws `KeyButton` (src/ui): `key-height`, `key-cut` (the
control's cut corners), `key-line`, `key-fill` and `key-label` for the frame and the
action, `key-fill-hover` and `key-fill-pressed` for the fill under the pointer and while pressed
(`NO_BRUSH`: the contour mixed into the fill, 16 and 32 %; Zen: a wetter and a darker stroke); `key-cap-fill`, `key-cap-ink`, `key-cap-cut`, `key-cap-mask` and
`key-cap-tilt` for the key cap. `NO_BRUSH`: 28px, 6px cuts, an `accent-primary`
contour on `surface-field`, a solid `accent-primary` cap with `text-on-solid`, 3px
cuts, no mask, no tilt. Zen: a `rule-quiet` rim under the control's brush mask on
`paper-2`, ink label, the cap a vermilion hanko (`mask-key-cap.svg`, marks.py)
tilted by −2°. `key-mask` is the whole key's mask (whole value): `NO_BRUSH` the
control's (`mask-control`); Zen (#55) a short vermilion brush stroke with a light SEND
on it and ENTER as a paper hanko (`paper-field`, `ink-strong`).

### Path of the Ronin (#54–#56)

Zen's brush comes in three files from `scripts/zen-art/ronin.py`:
`mask-brush-head.svg` (where the brush lands), `mask-brush-body.svg` (an even stretch
laid at any width) and `mask-brush-tail.svg` (where it lifts, dry bristles). The
theme lays them as one `mask` value with fixed ends (`brush(head, tail)` in
zen/index.ts), so the stroke takes any width without stretching its ends. It is used
by `panel-title-mask` (section titles), `mask-plate-selected` (the selected run, now a
whole `mask` value) and `key-mask` (SEND). `stroke-active-width` is how much of the
current tab, view or filter the active underline covers (`NO_BRUSH` 100%, Zen 58%).
`composer-field` is the chat field's paper and frame (whole `background` value;
`NO_BRUSH` none). `quota-enso`, `quota-enso-size` and `quota-enso-track` draw the
quota ring of an identity (`QuotaEnso` in src/ui): an open ensō, its arc a conic fill
from the top, clockwise, in the `status-quota-q*` colour of the same figure as the 5H
bar; size 0 (`NO_BRUSH`) shows nothing, and a panel under 230px hides it.

## Effects and motion

A family's `motion` policy says which optional effects it has (`EFFECTS` in
`contract.ts`):

| Effect | Moves | CSS (stopped by `:root[data-fx-<effect>="off"]`) | JS |
| --- | --- | --- | --- |
| `glitch` | yes | the title's noise (`g-noise`), the working glyph's frames and tears (`think`, `tear-*`), the dormant vector glyph's jitter and ghosts | the title bursts (`Glitch.tsx`, `glitchRun.ts`), QuotaBar's bursts in q2 / q3 |
| `breathe` | yes | QuotaBar glow and lift (`q-breath*`, `q-lift*`), the NEW badge of an update (`q-lift1`), a wanted slash argument (`pulse`) | — |
| `pulse` | yes | blinking states: blocked session (`ss-blink`, tree and matrix), a live agent dot (`agblink`), "Initializing…" (`agBlinkTxt`), add-host busy (`hpulse`), the warning triangle and a rebooting rig (`warn-tri`) | the section badge flash (`Sidebar.tsx`, WAAPI) |
| `scan` | yes | hover light passes: + NEW RUN / NEW WORKTREE / OPEN REPOSITORY (`tr-scan`, `tr-pulse`), section plates and QuotaBar (`q-scan`) | — |
| `reveal` | yes | entrances of new chat messages (`msgOpen`, `agFadeIn`) and agent rows (`agLine`, `agEdge`, `agSweep`, `agOpen`), the dialog boot beam (`.rv-beam`) | the agents' staged entrance (`entrance.ts`), Reveal's `window` boot |
| `cycle` | yes | the working glyph's frames (`think`), now apart from `glitch` so a calm family keeps its turning glyph | — |
| `ink` | yes | ink seeping into hovered rows, controls and menu items (transitions), a selected row's mask drawn in one stroke (`ink-draw`), the active tab's stroke appearing (`ink-underline`), menus, palettes and dialogs filling in (`ink-in`), a new message's fill | — |
| `drift` | yes | mist over the landscape clearing once (`mist-clear`) | — |
| `scroll` | yes | the scroll's edge shadows (`.rv-scroll`) | Reveal's `window`: a modal surface unrolls like a hand scroll (400 ms: shade, a strip of paper parting to the box's final size by `clip-path`, the writing coming up) and rolls up on closing (230 ms). The box is laid out at its size from the start; the clip is gone once it is open |
| `glow` | no | neon light: QuotaBar glow layer, the active worktree diamond, a live agent dot, hovered creation buttons and section plates, the NEW badge, a link, the zoomed image, the working glyph | — |

The engine writes `data-fx-<effect>="on|off"` on `<html>` and answers
`effectOn(effect)` in JS, reactively. An effect is off when the family does not
have it, and an effect that moves is also off while the OS asks for reduced
motion (a change at run time counts). `glow` is light that stands still, so
reduced motion keeps it. Off means stopped, not hidden:

- CSS: `animation:none` on the decorative animation (styles.css › Motion
  policy). What the animation said stays visible: a blinking state keeps its
  colour, the working glyph shows its first frame, an entering row is simply
  there, "Initializing…" is steady. Nothing in that block matches while an
  effect is on, so the family draws as before.
- JS: an effect owns its timers and frames through one `FxTimers` scope and
  runs inside `whileOn(on, start)` (`src/theme/fx.ts`). When `on()` turns false
  every pending timer and frame is cancelled and `start`'s stop function wipes
  what the effect wrote (the title's inline transforms, clips and colours; the
  quota bar's glitch layers). When it turns true again `start` runs once with a
  new scope, so nothing is doubled. A running WAAPI effect is cancelled (badge
  flash) or finished (a window's boot: beam removed, animations at their end).
  Reveal's `window` motion is the `reveal` boot, else the `scroll` unroll, else
  opens like `veil`; with reduced motion nothing animates. Closing is logical
  first (the content and its callbacks go at once); the inert copy plays out
  under a shield that takes the pointer, and goes on finish, on cancel, or at
  the latest a little after its duration.
- Functional timers are not effects and never go through `whileOn`: polling,
  data refresh, the chat's clock, focus, the armed confirm, QuotaBar's fill
  settle and resize quiet. xterm's own cursor blink belongs to the terminal
  adapter (#20).

To turn effects off in a family, give them `false` in its `motion`; to keep the
look calm without them, give the effect-only tokens neutral values (`fx-*`,
`none` for the fringes and scanlines) and transparent `glow-*` colours. The
fixture does both. `src/theme/fx.test.ts` checks the controllers (timers
scheduled against cleared, Netrunner → fixture → Netrunner, reduced motion at
run time, a glitch cut mid-burst, the entrance cut mid-way);
`scripts/visual/behaviour.mjs` checks the running app (no decorative timer for
2 s under the fixture, no CSS animation declared, tree, figures, scroll and
focus kept, the same chains back on Netrunner).

### Zen (ZEN-02 #28, ZEN-03 #29)

`src/theme/themes/zen/` — the first family with both modes and brushwork.
Zen Dark (charcoal ink, warm dark paper, ivory text) and Zen Light (rice
paper, dark ink) have palettes of their own with the same names, read by one
token map; neither is the other inverted. Vermilion is the seal's and the
theme's accent (`accent-brand`, `accent-primary`, the active tab's stroke);
states have their own colours (carmine `danger`, moss `success`, ochre
`warning`, indigo `info`), so a decoration never reads as a state. Both pass
the contrast check with no exception (`theme.test.ts`).

- Shape: every cut and slant `0px`; edges come from the masks. Frames and
  corner ornaments `0px`, glows transparent, `fx-*` neutral.
- Type: Shippori Mincho (latin subsets, `@fontsource/shippori-mincho`) for
  display text, Golos for reading, JetBrains Mono for code; heading and name
  roles a size up.
- Pictures (`src/assets/zen/`): "The ronin's way" (#44), one JPEG per panel and
  mode (`bg-left-*`: bamboo, `bg-center-*`: the ronin before the mountains, sun
  by day and moon by night, `bg-right-*`: a pagoda among pines, its windows lit
  at night), placed exactly as Netrunner's pictures (`backdrop-*-place` from
  `NO_BRUSH`: fixed to the window, sides `33.334vw` wide, the centre `cover`);
  no mist layer (the landscape and mist of #26 are gone). Washi stays on dialogs only. The ensō sprite is the working
  glyph, the seal the brand mark (provenance of these in `scripts/zen-art/README.md`).
- Motion: `pulse`, `cycle`, `ink`, `drift`, `scroll` on; `glitch`, `breathe`, `glow`,
  `scan`, `reveal` off. `ink` also lets a working session's map mark breathe and
  QuotaBar's lit prints seep by tier (q1 softly, q2 a light pulse, q3 a clear one;
  whole prints, the same count in every frame); a waiting one pulses (`pulse`). Reduced motion stops the moving ones as for every family.
- Terminal: its own opaque ANSI set per mode; Zen Light asks xterm for a 4.5
  contrast floor so raw CLI colours stay readable on paper.
- QuotaBar stays discrete: `mask-segment` (three shapes in turn) shapes each
  segment as a flat brush print, a segment is on or off, and the count,
  thresholds and compact form are the shared component's. Unlit prints are pale
  but visible; the tiers are sage, moss, ochre and vermilion.

### Classic (#40)

`src/theme/themes/classic/` — a compact working IDE without Netrunner's or Zen's styling.
Classic Light: a white work area, light grey panels, a saturated blue accent. Classic Dark: a dark
work area, graphite panels, a muted blue. Own palettes with the same names, one token map; neither
is the other inverted. Blue is the theme's (`accent-*`, the selected session row, the active tab's
2px underline, the ACTIVE mark); states keep their colours (red `danger`, green `success` and
working, amber `warning` and input required, violet recent, teal shell).

- Shape: every cut and slant `0px`, radii 3–6px, 1px borders; sidebar panels are bordered boxes
  with a grey header, tabs sit side by side on their own fill with a 1px rule between them.
- Type: the system UI face (`Segoe UI`, `system-ui`), `case-display: none`, no letter spacing;
  JetBrains Mono for code and the terminal.
- Pictures (`classic/icons.ts`, `data:` SVG masks drawn in the element's own colour): outline
  icons for the four views (terminal, sliders, download tray, archive box), a chevron for folding
  and a funnel for "active only", a still ring as the working glyph. No backdrop, texture or brand
  mark.
- States: a shape each (working ●, input required ▲, recent ◆, idle ○, shell □) in the Session
  Map, its legend and the session tree (`tree-mark-*`), so a state reads without its colour. The
  current session is the blue selected row; its working state stays the green ● beside it.
- Motion: every effect off (`glitch` … `scroll`), blocked marks do not blink (`motion-blink: 0s`);
  only the shared short transitions remain, and reduced motion stops those.
- Terminal: its own opaque ANSI set per mode; Classic Light asks xterm for a 4.5 contrast floor.
  The dialogue bubbles' fills are opaque (their frame colour lies under the fill).
- QuotaBar: flat rectangular segments, whole segments only, blue → green → amber → red.
- Lexicon: Standard while the user has chosen none (`lexicon: "standard"` on the family).
- Checked in `theme.test.ts`: complete variants, the contrast pairs of every family plus
  Classic's selected rows, tabs, key, panel header, messages and status marks (text 4.5:1, marks
  and contours 3:1), and no effect, glow, backdrop, cut or slant.

### Letter case

Case belongs to the lexicon: the approved Netrunner lexicon writes its labels
in upper case, and screens also upper-case some data with `.toUpperCase()`
(57 calls). This step does not change the lexicon (#15 / its own work).
`case-display` is used only where the stylesheet itself transformed case
(11 rules: plates, tree rows and names, fold stats, the dashed creation
buttons, the harness viewer title, wizard field labels); a family can turn it
off there (the fixture gives `none`). The shared controls (`ui.css`) set
`text-transform:none` and do not read `case-display`: a button shows its label
as the lexicon writes it. Known limitation for future themes: a family cannot
make Netrunner's upper-case labels mixed case, because the words themselves
are upper case; that needs a lexicon variant (or the lexicon to own case), not
a token.

### Why some tokens have one reader

A token is read once when it is a state of a domain table (`status-*`, each
read by its own rule), a value of a shared control read through its component
variable (`tag-*` → `--ui-mark-*`, `invalid` → `--ui-field-invalid`, …), or a
unique decision of the family for one component. The last kind is kept only
when Netrunner's value is its own (no other role has it) and the name says the
component, not the screen: the repository header's line and bracket, the
worktree tabs' fills, the creation buttons' tints per entity, the command
cards' lines, the chat bubbles' rims and fills, the code and diff tints. Where
a one-reader token had the same value and meaning as a semantic role, the
consumer now reads that role. Tokens read by exactly one
`var()` (outside the theme files): 141, plus 2 read by none, of 270 before this
review; 133 of the 255 that are not new type or geometry roles after, and 5 of
those 25 new roles. In the component groups (chrome, tree, create, panels,
chat): 70 + 2 unread before, 54 after.

### Naming

- `<group-or-component>-<role>[-<variant>][-<state>]`: `surface-field`,
  `line-frame-hover`, `status-run-idle-faint`, `create-worktree-fill-hover`.
- Name the purpose, never the hue, never the screen: no `red`, `cyan`, `map`,
  `chat`, `quickhack` in a token name. Effects too: `fx-channel-a` / `-b`,
  `fx-slice-a` / `-b` / `-c`.
- Two roles with the same value today are still two tokens when they mean
  different things. Write the shared value once in the family's palette. When
  they mean the same thing, it is one token.
- `text-on-<x>` is ink on fill `<x>`; `-bg` a tinted background behind a
  signal; `-soft` / `-faint` weaker steps of the same role, `-emphasis` a
  stronger one, `-strong` the stronger of a level set.
- Palette entries (`--p-*`) are private to a variant and never read outside
  the theme files.

### Alpha and the comma form

Netrunner Dark writes a colour at an alpha as `rgba(var(--p-<hue>-rgb),.45)`,
with an `<hue>-rgb: "255,43,74"` palette entry for exactly the hues used that
way. Keep the comma form: Chrome blends gradient stops of the modern
`rgb(r g b / a)` in another colour space, which moved anti-aliased edges by one
level in the visual check.

## Terminal

The pane view (`src/components/TerminalView.tsx`) is two xterms (the chat and
the CLI's input box) on xterm's DOM renderer. xterm paints its cells itself
(inline styles and classes it generates), so it cannot read custom
properties: `src/theme/terminal.ts` is the adapter.

- `terminalLook(variant)` resolves the `term-*` tokens through the palette to
  xterm's options: `ITheme` (`background`, `foreground`, `cursor`,
  `cursorAccent`, `selectionBackground`, the 16 ANSI colours; the map is
  `TERMINAL_COLOURS`), `fontFamily` (`term-font`), `minimumContrastRatio`
  (`term-min-contrast`) and the dialogue tints as 24-bit SGR sequences. Every
  colour must resolve to an opaque `#rgb` / `#rrggbb` (xterm would otherwise
  have to guess); the adapter throws on anything else. `selectionForeground`
  and `selectionInactiveBackground` are not set: xterm derives them, as it did
  before.
- Netrunner Dark gives exactly v0.21.1's literals (the test pins the whole
  look, string for string). The fixture has its own dark and light terminal
  palettes; in light every ANSI colour, `white` and `brightWhite` included,
  is an ink of at least 3:1 on the light ground (`white` is a mid grey,
  `brightWhite` a lighter one: on a light ground "white" text must still be
  read), the default ink and the dialogue tints at least 4.5:1. Known
  exception: `black` on a dark ground (1.04:1 in Netrunner, by design a
  background colour); `terminal.test.ts` lists it.
- Raw output is never rewritten. The ANSI colours are the palette a program
  asks for by number; 256-colour and truecolor output stays what the program
  wrote. The only colour Deck itself writes into the buffer is the dialogue
  tint before the user's and the agent's framed text (`term-dialogue-*`); the
  frames are xterm decorations styled by CSS (`xterm-bubble-*-fill`,
  `entity-agent` / `entity-user`).
- `term-min-contrast` is xterm's `minimumContrastRatio`: a floor applied when
  a glyph is painted, the buffer is untouched. Netrunner and the fixture's
  dark mode keep `1` (off). The fixture's light mode uses `3`: a CLI picks its
  colours for the appearance the *server's* terminal reports (see
  [Server-side terminal colours](#server-side-terminal-colours)), so on a
  light Deck a program may still write light-on-dark truecolor; the floor
  keeps it legible without touching it.
- `.xterm .xterm-viewport` and `.xterm .composition-view` read
  `term-background` and `term-composition-bg` / `-fg` in `styles.css`, over
  xterm.css's `#000` / `#FFF` (the viewport's is also set inline by xterm from
  `ITheme`; the composition box shows only while an IME composes). Chat
  selection (`selection-text-bg`), scrollbars (`scrollbar-thumb`), the code,
  diff and composer roles are CSS tokens of #18.

**Switching while Deck runs.** Every pane view follows `onThemeApplied`; there
is one view per open pane (hidden tabs have none, a newly opened one is
created with the current look). On a change:

1. `applyTerminalLook([chat, input], look)` sets only the options that differ
   on the existing instances. Nothing is disposed or created, the pane is not
   read again, nothing is sent to it, the stream subscription is untouched;
   buffer, scrollback, cursor, input box and focus stay.
2. xterm repaints every row for a new palette or font, which would drop the
   browser selection in the chat (its text nodes are replaced). The view keeps
   it by buffer line and text offset and puts it back after the repaint,
   unless the user presses in the chat or clears it meanwhile.
3. A new font: the rows follow the new cell height; the column count stays as
   long as it still fits beside the scrollbar (monospace fonts differ by
   hundredths of a cell), so the chat keeps its layout and history. Only a
   font too wide for the columns refits them like a window resize (a re-layout
   of the current snapshot, held while the user reads or selects).
4. A new dialogue tint is swapped in the view's record of what it wrote,
   exactly where Deck put it (`recolourDialogueLine`; the program's own
   colours in the line are left alone), and the buffer is rewritten with the
   same lines: the scrollback keeps its length. While the user reads history
   or has a selection, that rewrite waits (like a held snapshot) and the old
   tint stays on the older lines until they are back.

`scripts/visual/behaviour.mjs` (`terminal-theme-switch`) drives this with a
streaming pane: Netrunner → fixture light → Netrunner with a selection, then
more output: same instances and elements, same buffer length, selection kept,
no subscription and no command but output reads, ground, ink and tints change
and come back.

### Server-side terminal colours

Herdr / deck-server have their own terminal theming, a separate contour:
`server/src/config/theme.rs` (the Herdr TUI's themes) and
`server/src/terminal_theme.rs` (the host terminal's colours and light/dark
appearance, learnt from the TUI client attached to the server: OSC 10/11
replies, `CSI ? 997` colour-scheme reports). Programs in a pane ask *the
server's* emulator (OSC 10/11/4, `CSI ? 996 n`), and it answers from that host
theme. That state is per server, shared by every client.

Deck is not a terminal client of the server: it reads rendered snapshots
(`pane.read`) and sends text and key names. So:

- Deck never reports its appearance to the server and never writes it into
  server config. Doing so would change what programs see for every other
  client of the same server.
- A program in a pane therefore picks its palette from the server's host
  appearance, not Deck's. In a light Deck a program may write colours meant for
  a dark terminal; the theme's `term-min-contrast` is the client-side answer.
- xterm in Deck would answer OSC colour queries from its own theme, but its
  replies go through `onData` → `mapInput` (`src/keys.ts`), which drops any
  sequence that is not a key: they never reach the pane (a test pins this).
  If a raw stream to xterm ever exists, a remote program would see this
  client's palette in such replies; that is per client and acceptable, but
  must not be forwarded to the server's shared host theme.

Matching a server's host appearance to Deck's would need a protocol change
(a per-connection appearance); not part of this step.

## Native window and first paint

Until the page paints, the window shows the native background:

1. `src-tauri/tauri.conf.json` `backgroundColor` (`#0B0609`): the only value
   before any script runs. It stays Netrunner Dark's `surface-app`, the
   default and today the only variant a release offers; `terminal.test.ts`
   fails if the two differ, so there is one source of truth with a check, not
   two independent values.
2. `index.html` carries the default variant's tokens inline, then loads
   `/theme-boot.js` (built from `src/theme/boot.ts` by `vite.config.ts`; a file
   of its own because the CSP has `script-src 'self'` and no inline scripts).
   It reads `deck.appearance`, resolves it as the registry does (unknown or
   incomplete family → default, `system` → the OS, a missing mode → the other)
   and writes that variant's CSS into `#deck-theme` and the
   `data-theme` / `data-mode` / `data-fx-*` attributes before the body is
   parsed. It carries only variants other than the inline default: a release
   build's script holds no CSS and changes nothing. The stylesheet (`<link>` in
   `<head>`) paints `html` / `body` with `surface-app` at first paint.
   `boot.test.ts` runs the script against every stored shape and compares with
   the registry and engine.
3. `src/theme/native.ts` follows `onThemeApplied` and sets the window's and
   the webview's background (`WebviewWindow.setBackgroundColor`) to the shown
   variant's `surface-app`, only when it differs from what the window shows: a
   Netrunner Dark start makes no native call. Permissions
   `core:window:allow-set-background-color` and
   `core:webview:allow-set-webview-background-color` are in
   `src-tauri/capabilities/default.json`.

Limitations (native-only, not exercised here):

- Before the first script the window is always Netrunner Dark's colour; a user
  of another variant sees that colour for the moment the window opens. Rust
  cannot read the stored preference (it lives in the webview's
  `localStorage`). Moving it would mean a preference file on the Rust side.
- `setBackgroundColor` runs only in the Tauri window; on Windows the window
  layer ignores alpha and the webview layer takes only opaque or fully
  transparent colours (`surface-app` must be an opaque hex, or the window
  keeps its colour). It was not run in a real WebView2 here; the capability
  ids were checked against tauri 2.12.5's permission reference, but
  `cargo check` could not build in the Linux container (no GTK / WebKitGTK
  development files).
- Windows Deck does not draw (file pickers, notifications, the installer, the
  updater's dialogs) keep the OS look.

## No hardcoded look

`src/theme/hardcoded.test.ts` reads every `.css` file under `src/` and every
`.ts` / `.tsx` file except: `src/theme/themes/` and `src/theme/fixtures/` (they
hold the values), tests, `.d.ts` files, `src/lexicon/` (words) and
`src/tauri.ts` (the browser stand-in's fake server data). The rest of
`src/theme/` (engine, contract, validation, registry) is read too.

In a stylesheet, in every declaration value (comments, `url()` and quoted
strings left out), it fails on:

- a hex colour, or any colour function (`rgb()`, `rgba()`, `hsl()`, `hsla()`,
  `hwb()`, `lab()`, `lch()`, `oklab()`, `oklch()`, `color()`);
- a named CSS colour word in a colour-bearing property (`color`, `background*`,
  `border*`, `outline*`, `fill`, `stroke`, `*-shadow`, `filter`,
  `scrollbar-color`, `caret-color`, `accent-color`, `stop-color`, … and any
  custom property) or inside `color-mix()`;
- a font family in `font` / `font-family` (anything left once `var()`, sizes,
  weights and keywords such as `inherit` and the generic families are gone);
- a literal size or leading: `font-size`, `line-height`, a size in a `font` shorthand
  (exceptions with their reasons: `TYPE_ALLOWED`); a px height, padding or gap on a shared
  control (`.ui-btn`, `.ui-tag`, `.ui-mark`, `.ui-key`), wherever the rule stands;
- a `var()` with a fallback, a custom property that no token and no local
  component variable defines, the old short names (`--red`, `--cy`, `--fh`, …).

In TS/TSX, a small lexer takes every string and template literal (comments,
regex literals and `${}` code skipped; strings inside `${}` are checked on
their own) and fails on:

- a hex colour anywhere it stands as a value (`"1px solid #f03"`,
  `` `${a} #f03` ``; an all-digit one like `#000` when the string is that colour
  or reads as CSS, so "issue #1234" passes) and any colour function, also in a
  template (`` `hsl(${h} …)` ``);
- `color-mix()` with a literal input;
- in CSS text inside a string (`style="color:red;padding:2px"`): a named colour
  in a colour-bearing property, a font family in `font` / `font-family`;
- a named colour in a JSX colour attribute (`fill`, `stroke`, `color` — Tag /
  Badge's prop —, `stop-color`, …), as the value of a colour key of a style
  object (`color`, `backgroundColor`, `textShadow`, …), or as the value given to
  `setProperty("--x", …)`;
- a font family in a `fontFamily:` value;
- a literal size or leading in CSS text or as the value of `fontSize`, `lineHeight` or `font`
  in a style object, quoted or a number;
- a `var()` with a fallback, an unknown custom property, an old short name;
- a 24-bit SGR colour with literal numbers (`"\x1b[38;2;255;246;168m"`): the
  tints Deck writes into the terminal come from `term-*` tokens.

Each case is a planted negative sample in the test, and the allowed forms
(tokens, `transparent`, `currentColor`, class names like `car red`, issue
numbers) are planted positives.

Exceptions (`ALLOWED`; each entry must still match, or the test fails):

| File | What | Why |
| --- | --- | --- |
| `src/styles.css` | `font:0/0 a` on the account card / map frame layer | the zero-size font hack on an empty decoration layer; it draws no text |
| `src/components/TerminalView.tsx` | `lineHeight: 1.25` | the row height of xterm's character grid: terminal geometry |

Outside `src/`: `src-tauri/tauri.conf.json` `backgroundColor`, pinned to
Netrunner Dark's `surface-app` by `terminal.test.ts` and `acceptance.test.ts`,
and xterm's own stylesheet (`node_modules/@xterm/xterm/css/xterm.css`: `#000` /
`#FFF` of the composition view and the viewport background), overridden in
`styles.css` by `term-*` tokens. Not checked by this test: layout; chamfer geometry and decorative layers are tokens
([Shapes](#shapes-cuts-and-slants), [Decoration](#decoration-and-pictures)),
motion is the effects policy ([Effects and motion](#effects-and-motion)). The
other structural checks (no theme branch in a screen, no screen-level override
of a shared control, the inventory closed, removed rules gone) are in
`src/theme/acceptance.test.ts` ([Checks](#checks)). The row-by-row map of the
v0.21 audit is in [theming-inventory.md](theming-inventory.md).

## Known look bugs

Kept as they are, because Netrunner Dark must not change in this step:

- `.ss-st.d` (run status "done") has no rule; it renders like idle.
- `.err` has no style of its own.
- `.wt{color}` is overridden by `.tr-btn.wt` and never shows.
- The vector thinking glyph (`.thinkv`) is dormant; unreferenced classes
  (`.zone*`, `.logo`, …) remain and read tokens (`.qrow` and the other dead
  quota rules were removed in #24; `acceptance.test.ts` keeps them out).

Removed because they never applied: the `.seg` dash background, the old
`.cells b` border and state backgrounds/shadows that a later block overrode,
the `.hs-act` `var()` fallback.

## Adding a token

Only when a role is missing, not for a new number or a new screen. Add it to
the right group in `TOKEN_GROUPS` with its kind, give it a value in every
variant (TypeScript will list where), and use it in CSS. Name it by purpose:
two roles with the same colour today are still two tokens when they mean
different things; if a new fill carries text, add its `text-on-*` and the pair
to `FILL_INK` in `theme.test.ts`. A value only one component needs, which
derives from a role, is a private component variable in CSS (`--ui-field-*`,
`--pc`, …), not a token. Layout mechanics (grid widths, placement) and business
thresholds (quota zones at 40/70/90 %) are not tokens.

## Test fixture

`src/theme/fixtures/plain.ts` is a test-only family (dark and light): neutral
palette, square corners, system type, no letter spacing, lighter weights, no
effects, no pictures. It is registered in development builds and tests, never
in a release. Tests check that it is complete; that none of its colours or font
families is Netrunner's (colours compared as RGBA within ±2 per channel in any
notation); that roles Netrunner happens to paint alike are told apart in the
fixture (`SAME_IN_NETRUNNER`: accent / selected / checked / hover-solid /
focus-field / daemon-running; danger / brand / working; invalid / danger /
text-danger; heading / figure / highlight / repository; warning / blocked /
question focus; idle / recent; sync there / summary; line-default /
line-field …) while key roles stay apart in both (`DIFFERENT`: selected vs
tree selection vs line-selected, success vs working, …); and the contrast
pairs above, in both modes. The fixture shares one role table between its
modes; each mode only gives its roles (about 75) their values, every fill its
own ink. Its terminal has a palette per mode (`t-*` palette entries; light is
its own, not dark inverted) and a contrast floor of 3 in light
([Terminal](#terminal)); `terminal.test.ts` checks that no ITheme colour or
the font is Netrunner's and the ANSI contrast in both modes.

To look at it: `npm run dev`, or capture every scenario with
`node scripts/visual/capture.mjs … --dpr 1 --appearance
'{"theme":"plain-fixture","mode":"light","lexicon":"netrunner"}'` and run
`node scripts/visual/scan.mjs DIR` over the captures: it lists every computed
colour that is one of Netrunner's palette colours, every `url()` picture and
every declared animation (none today, in all four fixture × lexicon
combinations). The fixture also shows what a family without decoration looks
like: square corners, no pictures, pattern or ornaments, no glow and no effects
(its own QuotaBar geometry: 10px segments, an 8px bar). Upper-case labels stay
upper case (see [Letter case](#letter-case)). The terminal scenarios
(`deck-terminal-claude`, `deck-terminal-shell`, `deck-chat-done`) show the
terminal palette.

The fixture is a test tool, not a theme: it is registered only when
`FIXTURES_ENABLED` (development builds and tests), offered in OPTICS marked
TEST FIXTURE, and never part of a release. Its serif text face is on purpose
(it makes `font-text` readers visible next to `font-display` ones).

## Checks

All of them, with what each covers: [theming-guide.md › Checks](theming-guide.md#checks).

```sh
npm run typecheck && npm test && npm run build
# visual: compare the working tree with captures of the reference commit
node scripts/visual/capture.mjs --url http://localhost:5302 --out /tmp/vis/current --dpr 1,1.25
node scripts/visual/compare.mjs /tmp/vis/baseline /tmp/vis/current --report /tmp/vis/report.md
# behaviour: dialogs, run-time lexicon/theme switches, a theme switch with a streaming terminal,
# DECK CONFIG › OPTICS by keyboard and mouse, role split at the consumers, A→B→A switch cycles
node scripts/visual/behaviour.mjs --url http://localhost:5302
# another family's captures: no Netrunner colour, picture or animation left
node scripts/visual/scan.mjs /tmp/vis/qa/plain-fixture-light-netrunner
```

See `scripts/visual/README.md` for the reference captures.
