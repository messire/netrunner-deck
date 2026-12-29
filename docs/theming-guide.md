# Theming guide: adding a look or a set of words without touching a screen

The task-by-task guide. The reasons are in [ADR 0010](adr/0010-themes-modes-lexicons.md), the
reference (every token, every rule) in [theming.md](theming.md), the shared controls in
[ui.md](ui.md), the words in [lexicon.md](lexicon.md). What was accepted and how it was checked:
[theming-acceptance.md](theming-acceptance.md).

Three settings, independent of each other: **theme family** (the style: colours, type, shapes,
pictures, effects, terminal palette), **colour mode** (dark / light / system: a variant of the
family) and **lexicon** (the words). None of them is known to a screen.

## What you touch, and what you never touch

| Change | Files | Never |
| --- | --- | --- |
| a theme family | `src/theme/themes/<id>.ts`, one line in `src/theme/registry.ts`, one in `vite.config.ts` (first paint); a font it ships: one `@import` in `styles.css` | a screen (`src/components`, `App.tsx`), a shared control's CSS, the business model, storage keys, the deck-server |
| a colour mode of a family | the family file | the other mode (no filters, no inversion) |
| pictures, shapes, geometry, effects | the family file (tokens and `motion`), the picture files under `src/assets/` | CSS selectors or markup per theme |
| a terminal palette | the family file (`term-*` tokens) | `TerminalView.tsx`, the PTY, the server's terminal theme |
| a lexicon set | `src/lexicon/sets/<id>.ts`, `LEXICON_SETS`, `LexiconId` | a screen's strings, IDs, wire values, user data, raw diagnostics |
| a new role (only when one is missing) | `TOKEN_GROUPS` in `contract.ts`, a value in every variant, the rule that reads it | a token per number or per screen |

If a screen seems to need a change for a new family, the family is asking for a role that does
not exist yet. Add the role ([Adding a token](theming.md#adding-a-token)); do not branch.
`acceptance.test.ts` fails on a screen that compares a theme, mode or lexicon id, reads
`data-theme` / `data-mode`, or asks `prefers-color-scheme`.

## Adding a theme family

1. **Copy the shape, not the values.** Create `src/theme/themes/<id>.ts` exporting a
   `ThemeFamily` (`contract.ts`): `id` (lower case, digits, dashes; stored in every user's
   preference, never renamed), `name` (a product name, shown as is in OPTICS), `variants`
   (`dark`, `light` or both). The test fixture `src/theme/fixtures/plain.ts` is the best
   template: one table of roles shared by both modes, each mode a palette.
2. **Palette, then tokens.** A variant's `palette` holds raw values (`#rrggbb`, `rgb()`,
   gradients of raw values, font stacks, lengths); it is emitted as `--p-<key>` and read by
   this variant's tokens only. `tokens` gives every role of `TOKEN_GROUPS` a value, usually
   `var(--p-…)` or another token (`var(--text-muted)`). TypeScript refuses a missing token.
   Give roles that mean different things different values even if they look alike today
   (accent / selection / danger / brand: see `SAME_IN_NETRUNNER` in `theme.test.ts`).
   Every fill that carries text has its own ink (`text-on-*`).
3. **Motion.** `motion` says which optional effects the family has
   (`glitch`, `breathe`, `glow`, `scan`, `pulse`, `reveal`); `false` means its CSS animation is
   off and its timers never start. Reduced motion turns the moving ones off on top.
4. **Register.** Add the family to the list in `src/theme/registry.ts` and to the
   `bootScript([...])` list in `vite.config.ts` (so `/theme-boot.js` can paint a stored choice
   of it before the body is parsed; without it the engine still applies it before the first
   render). The default family stays `DEFAULT_THEME`.
5. **Check** (below): `validateVariant` refuses missing or unknown tokens, a missing palette
   entry, a cycle, `var()` with a fallback, a value of the wrong kind, a value that could break
   out of its declaration, a terminal colour that is not opaque hex. An incomplete variant is
   registered but never offered; the console says why.
6. **Look at it**: `npm run dev` → DECK CONFIG › OPTICS (Standard: PREFERENCES › APPEARANCE).
   The family is offered there without any change to the screen. Capture every scenario in it
   and scan the captures ([Checks](#checks)).

A family may have one mode only: it is offered, the other mode is shown disabled with the
reason, and a user who stored that mode sees the family's own one with their choice kept.

## Adding a dark or light variant to a family

Add the second key to `variants` with its own palette (and, if needed, its own tokens; the
fixture shares its token table between modes and changes only the palette). Do not derive it
with `filter: invert()` or by computing colours from the other mode: contrast, glows and
terminal colours do not invert. Light needs:

- `interactive-hover-mix` / `interactive-press-mix` that darken (they are what hover and press
  mix a control's hue toward);
- every `text-on-*` checked against its fill, every text role against `surface-app` and
  `surface-panel` (4.5:1), field and control contours (3:1): `theme.test.ts › contrast` runs
  these for the fixture; add your family to the loop when it ships;
- a terminal palette of its own (below).

`system` is offered only for a family that has both modes; it follows the OS while Deck runs.

## Resources and slots: pictures, geometry, effects, type

Everything a family may draw differently is a token; a value of `none` or `0px` leaves it out.

| Want | Tokens | How |
| --- | --- | --- |
| backdrop pictures | `backdrop-side`, `backdrop-main`, `backdrop-aside`, `backdrop-pattern` (kind `image`) | `` `url("${new URL("../../assets/<file>", import.meta.url).href}")` `` in the theme file, so Vite serves and fingerprints it; `none` for a flat surface. Washes over them: `overlay-wash-*` |
| the working glyph | `glyph-working` | a sprite `url()`, or `none` (the words next to it carry the state) |
| corner cuts, slants | `cut-*`, `slant-*` (length) | `0px` gives plain rectangles; every `clip-path` and diagonal reads them ([Shapes](theming.md#shapes-cuts-and-slants)) |
| frame ornaments | `frame-corner`, `frame-bracket`, `frame-dash` | `0px` for none |
| borders, radii | `border-hairline`, `border-marker`, `border-bar`, `radius-*` | |
| type | `font-display`, `font-text`, `font-mono`, `weight-*`, `tracking-*`, `case-display` | a font the family ships is imported once (the `@fontsource…` imports at the top of `styles.css`) and named in the stack |
| text sizes, line heights | `size-*`, `leading-*` | spread `DECK_TYPE` (`src/theme/shared.ts`) and override by role: two roles of one size move apart. The map of roles: [theming-inventory.md](theming-inventory.md#15-type-and-control-roles-th-08-25) |
| heights, paddings and gaps of the shared controls | `control-*` (Button), `mark-*` (Tag, Badge), each also `-compact` | change them together with `size-control*` / `size-badge*` |
| shadows, glows | `shadow-*` (whole values), `glow-*` | `none` / transparent where the family has no glow |
| QuotaBar | `quota-segment`, `quota-gap`, `quota-segment-min`, `quota-height`, `quota-height-compact`, `quota-glow`, `slant-segment` | the bar re-counts its whole segments on a switch, at the same width ([ui.md › QuotaBar](ui.md#quotabar)) |
| effect colours | `fx-*` | only read while the effect runs; a family without it gives anything valid |

A **slot** is a shared component's variant, not a screen's: if a family ever needs different
markup (not only different values), the shared control gets a typed variant chosen from a
token or a family property, and every screen keeps using the control. There is none today;
every difference of Netrunner and the fixture is a value.

Do not put a picture or a font in CSS (`hardcoded.test.ts` fails on a font family or colour
outside the theme files); do not add an image to a screen.

## A terminal palette

The `terminal` group (`term-*`) is what xterm paints: ground and default ink, caret and the ink
under a block caret, selection, the 16 ANSI colours, the tints of Deck's dialogue framing, the
IME composition box, the font (`term-font`) and a contrast floor (`term-min-contrast`, xterm's
`minimumContrastRatio`; `1` = off). Rules:

- every colour resolves to an opaque `#rgb` / `#rrggbb` (the registry refuses a variant that has
  another: xterm cannot read a custom property or a translucent colour);
- on a light ground, `white` and `brightWhite` are still inks (a mid and a lighter grey), and
  every ANSI colour should read at 3:1, the default ink and dialogue tints at 4.5:1
  (`terminal.test.ts` checks the fixture; add your family);
- give a light mode a floor (`term-min-contrast` 3): programs pick their colours for the
  *server's* terminal appearance, not Deck's, so a light Deck can receive light-on-dark output.

`src/theme/terminal.ts` maps the tokens to xterm options; open terminals take a switch in place
(same instance, buffer, scrollback, selection, PTY). Nothing else to write.

## A lexicon set

See [lexicon.md › Adding a set](lexicon.md#adding-a-set): an id in `LexiconId`
(`src/appearance.ts`), a complete `Vocabulary` in `src/lexicon/sets/<id>.ts` registered in
`LEXICON_SETS`, its `appearance` labels (it is how OPTICS names it), `npm test`. A set never
changes the look (case, symbols, fonts and effects are the theme's or the slot's), and a theme
never changes the words.

## Checks

Run all of them before a family, a mode or a set counts as done.

```sh
# unit: contract, registry, contrast, leaks, role split, terminal adapter, first paint, native
# boundary, fx timers, lexicon completeness and grammar, no hardcoded look, acceptance scans
npm run typecheck && npm test && npm run build

# a dev server of the working tree on a fixed port (always DECK_BUILD_COMMIT=visual)
DECK_BUILD_COMMIT=visual npx vite --port 5302 --strictPort &

# behaviour in the browser stand-in: dialogs, run-time switches, a theme switch with a streaming
# terminal, OPTICS by keyboard and mouse, role split at the consumers, A→B→A switch cycles
node scripts/visual/behaviour.mjs --url http://localhost:5302

# Netrunner Dark against the reference commit (v0.21.1, 31c2e56): capture both, compare
git worktree add /home/user/baseline 31c2e568476515ceba9a28f53facc9d2c3135304   # once
node scripts/visual/capture.mjs --url http://localhost:5302 --out /tmp/vis/current --dpr 1,1.25
node scripts/visual/compare.mjs /tmp/vis/baseline /tmp/vis/current --report /tmp/vis/report.md

# a new family (or the fixture): every scenario in each mode and lexicon, then the scan
node scripts/visual/capture.mjs --url http://localhost:5302 --out /tmp/vis/qa/<id>-light-netrunner --dpr 1 \
  --appearance '{"theme":"<id>","mode":"light","lexicon":"netrunner"}'
node scripts/visual/capture.mjs --scenarios scripts/visual/scenarios-standard.mjs --url http://localhost:5302 \
  --out /tmp/vis/qa/<id>-light-standard --dpr 1 --appearance '{"theme":"<id>","mode":"light","lexicon":"standard"}'
node scripts/visual/scan.mjs /tmp/vis/qa/<id>-*
```

What each test file covers:

| File | Covers |
| --- | --- |
| `src/theme/theme.test.ts` | completeness and validation (missing token, stray token, missing palette entry, cycle, fallback, wrong kind, unsafe value, terminal colour), leaks of Netrunner colours and fonts into the fixture, roles Netrunner paints alike kept apart, contrast in every mode, registry fallbacks, engine A→B→A in place |
| `src/theme/hardcoded.test.ts` | no colour, font, `var()` fallback, unknown or old custom property in any stylesheet or screen; each case planted; the allowlist must still match |
| `src/theme/acceptance.test.ts` | no theme / mode / lexicon branch outside the theme layer, no screen-level override of a shared control, the native window colour, the inventory closed, removed rules kept out; each planted |
| `src/theme/terminal.test.ts`, `boot.test.ts`, `native.test.ts`, `fx.test.ts` | terminal adapter and live switching, first paint, native background calls, effects' timers |
| `src/ui/ui.test.ts` | shared controls, one implementation per role (dialogs, notices, switches, rows, progress …) |
| `src/lexicon/lexicon.test.ts`, `src/appearanceView.test.ts` | every set complete and grammatical; OPTICS lists the registries |
| `scripts/visual/behaviour.mjs` | the running app (see [scripts/visual/README.md](../scripts/visual/README.md)) |
| `scripts/visual/compare.mjs` | Netrunner Dark pixel for pixel and style for style against the reference captures; no masks, no thresholds |
| `scripts/visual/scan.mjs` | captures of another family: no Netrunner colour, no picture, no animation left |

Never update the reference captures to make a comparison pass, never mask an area and never
raise a threshold: a difference is explained (and listed in
[theming-acceptance.md](theming-acceptance.md)) or fixed.

## Limitations and native-only paths

Not exercised by any check here; a change in these areas needs a run in the real Tauri app:

- **WebView2 / native background.** `src/theme/native.ts` calls
  `WebviewWindow.setBackgroundColor` with the shown variant's `surface-app` (unit-tested with a
  fake API). It has not run in a real Tauri window or WebView2. Windows ignores alpha on the
  window layer, so `surface-app` must be an opaque hex.
- **Before the first script** the window is `tauri.conf.json`'s `backgroundColor`, Netrunner
  Dark's `surface-app` (a test keeps them equal); a user of another variant sees it for the
  moment the window opens. Rust cannot read the preference (it lives in `localStorage`).
- **Rust / Tauri build.** `cargo check` was not runnable in the Linux container used for this
  work (no GTK / WebKitGTK development files); capability ids were checked against the Tauri
  permission reference only.
- **OS windows** Deck does not draw (file pickers, notifications, the installer and updater
  dialogs, native context menus) keep the OS look.
- **The deck-server's terminal theme** (`server/src/config/theme.rs`, `terminal_theme.rs`) is
  per server and not touched by a client's appearance ([theming.md › Server-side terminal
  colours](theming.md#server-side-terminal-colours)).
- **The fixture** is development-only: not in a release, not a user theme. A release offers
  Netrunner only; a stored fixture choice in a release resolves to Netrunner (unknown family).
- **Letter case** of Netrunner's words is in the words; a family cannot make them mixed case
  ([theming.md › Letter case](theming.md#letter-case)).
- The browser stand-in has no DAEMONS entries, transcript images, running long jobs or
  notifications ([scripts/visual/README.md › Known gaps](../scripts/visual/README.md)); those
  states are covered by the token checks, not by captures.
