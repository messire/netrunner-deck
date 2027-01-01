# Theming acceptance (TH-07 #23)

Acceptance of the theming architecture of #17–#22 and #24: what is contracted, which check holds
each contract, what was looked at, and what was not verifiable. Reference look: Netrunner Dark at
the original commit `31c2e56` (v0.21.1). Checked on `main` after `43051b7` plus the commits of this
step (see [Changes in this step](#changes-in-this-step)). Guide: [theming-guide.md](theming-guide.md);
reference: [theming.md](theming.md).

**Since #233 this page is history for the look.** The redesign (#232) changes every theme on purpose,
Netrunner Dark too: "identical to v0.21.1" below is what held at #23, not a rule to keep. What still
holds are the contracts and their checks; the sizes and levels now in force are in
[ui.md › Three levels](ui.md#three-levels), what became of each token in
[theming-inventory.md §12](theming-inventory.md#12-after-the-review-of-18).

Nothing below is marked passed unless it was run in this step; what was not run says why.

## The redesign of the whole interface (#232, accepted by #244)

One tree was checked, `a300431`, against stage `2493e3a`, with the stand-in's invented data, the same
window and the same words in both. All five looks: Netrunner Dark, Classic Light and Dark, Zen Light
and Dark.

| Check | Window | Result |
| --- | --- | --- |
| Scenarios A (RUN, two agents, HOLD, reply, dock, notice), B (USAGE, HEALTH, lost link), C (Quickhacks, LOADOUT, settings) clicked through | 1440×900; critical places at 1100×700, 100 % and 125 % | no sideways scroll, no cut button, no page error; done on `5964bd6`, one finding (#240, squeezed rows of the quickhack dialog), cured and seen again |
| Title bar, tabs, sidebar and dock at their limits | 1280×800, 1920×1080 | pass |
| Words of another theme | 1440, 1100 | pass |
| `behaviour.mjs` | as each test says | 437 of 437 |
| `contrast.mjs` | its set, five looks | text, graphic and focus: none under the limit |
| Reduced motion | 1440 | nothing moves |
| Idle, 20 s | 1440 | no new requests, intervals or long tasks |

Sizes, stage → now, the same in every look unless said: title bar 44 → 38, tab strip 36 → 30, key bar
34 → 26, section head 31 → 28, section title 14 (Zen 16 → 15), button 29 → 26, compact button 21 → 22,
icon 13 → 16, run row 30 → 28 (from one to the next 35 → 30), menu row 31 → 26, USAGE row 51 → 28. Text
size and line height of chat and terminal are unchanged.

| In sight at 1440×900 / 1100×700 | stage | now |
| --- | --- | --- |
| Runs, by repository | 7 / 6 | 10 / 8 |
| USAGE rows, one open | 5 / 2 | 17 / 11 |
| Bot cards | 5 / 3 | 8 / 7 |
| LOADOUT files | 14 / 5 | 23 / 12 |
| Archive rows | 5 / 2 | 12 / 7 |
| Map of an orchestrator with 124 runs | 105 | 124 |

Known deviations:

- The real window (#248) was tried on a Windows Server 2025 with WebView2 at 100 % and 125 %: buttons, drag, double click, edges and corners, minimize, close. Not
  tried: the installed release, a desktop Windows, several monitors, another scale while it runs. The narrowest window gives the page about 1085 px, not 1100.
- Idle (#246): the blinking sign of INPUT REQUIRED and the title's glitch still draw; in Zen the soft blink and the working mark do so at 60 frames/s. The limit bars stand still.
- Memory (#247): the app holds 0.9 MiB more JS heap than before the redesign when no chat is open; a chat of 400 entries adds 9.6 MiB, as it did (9.4). The process is not larger.
- FAILED stands first among the bots' groups, before ACTIVE and PAUSED.
- In Zen the two selects of SYNC show only the distinct part of long node names; the whole names stand below and in the list.
- Masking in LOADOUT knows places and shapes of secrets, not meanings: `docs/ui.md` lists what it does not cover.

## Contracts and the checks that hold them

| # | Contract | Check | Planted negative (the check breaks on) | Status |
| --- | --- | --- | --- | --- |
| 1 | Every registered theme variant is complete and valid | `theme.test.ts › theme contract`, `validateVariant` | missing token, stray token, missing palette entry, cycle, `var()` fallback, wrong kind, unsafe value, missing effect switch, non-raw palette value, translucent / named terminal colour | passed |
| 2 | An incomplete or unknown family, a missing mode, junk in storage fall back safely; the choice is kept | `theme.test.ts › registry`, `appearance preferences`; `boot.test.ts`; `behaviour.mjs › appearance-invalid`, `appearance-settings` | unknown id, incomplete family, missing mode, broken record | passed |
| 3 | Every lexicon set is complete (same keys, same builders, no empty label) | `lexicon.test.ts › two sets, one contract` | a set with a missing word; a word where a builder belongs (new in this step) | passed |
| 4 | No colour, font family, `var()` fallback, old short name or unknown custom property in CSS or TS outside the theme files | `hardcoded.test.ts` | planted samples (hex, `rgb()`, named colour, `color-mix()` input, font, fallback, unknown var, old name, SGR truecolor; in CSS, strings, templates, JSX attributes, style objects, `setProperty`) | passed |
| 5 | Every `var(--x)` resolves to a token, a palette entry (inside the theme files only) or a locally defined component variable | `hardcoded.test.ts` (`unknown --x`) | `var(--text-defualt)`, `var(--nope)` | passed |
| 6 | No screen asks which theme, mode or lexicon is shown | `acceptance.test.ts › no screen asks…` (new) | `theme === "netrunner"`, `case "netrunner"`, `["…"].includes(id)`, `mode() === "dark"`, `lexiconId === "standard"`, `dataset.theme`, `getAttribute("data-mode")`, `[data-theme=…]`, `theme().family.id`, `theme().mode`, `prefers-color-scheme` in TS or CSS | passed |
| 7 | No screen restyles a shared control | `acceptance.test.ts › no screen restyles…` (new: every stylesheet but `ui.css`, every `.ui-*` class, colour / border / font / shape / opacity / `--ui-*`; a `style` on a shared component in a screen); `ui.test.ts › screens only place the shared controls` | `.archive .ui-btn{color}`, `.prefs td>.ui-badge{border-color}`, `--ui-field-line` in a screen rule, `<Button style={{…}}>`, `<Badge style="…">` | passed |
| 8 | One implementation per role; removed duplicates and dead rules stay removed | `ui.test.ts › one implementation` (dialog, notice, switch, server section, card, option, menu row, node section, task progress, armed / focus timers, key listeners, prompt box); `acceptance.test.ts › removed duplicates stay removed` (new: 11 rule patterns and 10 removed tokens) | planted class expressions, listeners, timers; each removed rule planted | passed |
| 9 | Native boundary: the window colour before any script is the default variant's `surface-app`; at run time the native background follows the shown variant | `terminal.test.ts › boundaries`, `acceptance.test.ts › native boundary` (new), `native.test.ts` | changed colour, missing colour, no window, another variant | passed (unit); native run: not verifiable, see below |
| 10 | The #18 inventory is closed: every token name in it is a token of the contract, or a rename whose replacement is a token | `acceptance.test.ts › the theming inventory has no open row` (new) | a name nobody defines, a rename to a non-token, a renamed name still in the contract | passed (it found 3 open rows, closed in this step) |
| 11 | Roles Netrunner paints alike are told apart in the fixture (accent / selected / danger / brand …), key roles stay apart in every theme | `theme.test.ts` (`SAME_IN_NETRUNNER`, `DIFFERENT`); `behaviour.mjs › role-split` (new, at the consumers) | accent painted like danger | passed |
| 12 | The fixture does not lean on Netrunner (hidden dependency) | `theme.test.ts › leak check` (colours ±2 per channel in any notation, fonts); `terminal.test.ts`; `scan.mjs` over the fixture captures (new) | copied colour in hex / space `rgb()` / near-miss `rgba()` / shadow, copied font | passed |
| 13 | Every fill that carries text has its own ink; contrast 4.5:1 (text) and 3:1 (contours) in the fixture's modes; no variant below since #233 | `theme.test.ts › contrast` | a shared ink on a dark and a light fill | passed (2 missing inks found in the QA matrix, fixed in this step) |
| 14 | Effects follow the theme and reduced motion; under a family without them no decorative timer, frame or animation runs | `fx.test.ts`, `theme.test.ts › engine`, `behaviour.mjs › effects-switch` | — | passed |
| 15 | QuotaBar shows whole segments only, re-counted at the same width on a theme switch | `quota.test.ts`, `behaviour.mjs › effects-switch` | — | passed |
| 16 | The terminal takes a switch in place: same xterm, buffer, scrollback, selection, no PTY call; ANSI palette readable in both fixture modes | `terminal.test.ts`, `behaviour.mjs › terminal-theme-switch` | translucent / mixed terminal colour | passed |
| 17 | A→B→A switching does not pile up subscriptions | `theme.test.ts › engine (runtime)`, `terminal.test.ts › live switching`, `fx.test.ts`; `behaviour.mjs › switch-cycles` (new; terminal and chat: 3 rounds of theme, lexicon and mode switches; listeners on any target, Mutation / Resize / IntersectionObserver, timeouts, frames, intervals, `onThemeApplied` subscribers back at the start) | a planted subscriber, listener, two observers and an interval each show | passed |
| 18 | Theme, mode and lexicon are independent; a switch remounts nothing and keeps focus, drafts, scroll | `lexicon.test.ts › the provider follows the choice`, `appearanceView.test.ts`, `behaviour.mjs › lexicon-switch`, `theme-switch`, `mode-switch`, `appearance-settings*` | — | passed |
| 19 | Settings: runtime switch, restart (reload), invalid record, OS mode (System), unavailable variant, another window | `behaviour.mjs › appearance-settings`, `appearance-invalid` | — | passed |
| 20 | Preferences are client-side only | `theme.test.ts › appearance preferences`; no deck-server call in `behaviour.mjs › terminal-theme-switch` | — | passed |
| 21 | The test fixture is not a user theme | `theme.test.ts › registry` (fixtures only when asked); release build: `dist/` holds no `plain-fixture` id (checked with `grep` after `npm run build`) | — | passed |
| 22 | Netrunner Dark + Netrunner lexicon = the v0.21.1 baseline | `compare.mjs` against `31c2e56` | — | passed with the explained differences below |

### Technical exceptions (allowlist)

| Where | What | Why |
| --- | --- | --- |
| `src/styles.css` | `font:0/0 a` (account card / map frame layer) | the zero-size font hack on an empty decoration layer; draws no text (`hardcoded.test.ts › ALLOWED`, must still match) |
| `src/theme/themes/`, `src/theme/fixtures/` | every literal | they hold the values |
| `src/theme/`, `src/appearance.ts`, `src/appearanceView.ts`, `src/lexicon/` | theme / mode / lexicon ids | the theme layer, the stored preference and its pure view, the lexicon provider: asking is their job |
| `styles.css › Motion policy` | `:root[data-fx-glow="off"] .ui-q-glow{display:none}` | the theme's effect switch hides a shared control's decorative layer; not a screen's look |
| `src/tauri.ts` | colours in fake server data | the browser stand-in's user data, not UI |
| `src/lexicon/` | words | not visual |
| `src-tauri/tauri.conf.json` | `backgroundColor #0B0609` | the only colour before any script; pinned to Netrunner Dark's `surface-app` by two tests |
| `@xterm/xterm/css/xterm.css` | `#000` / `#FFF` | overridden in `styles.css` by `term-*` tokens |
| terminal buffer | program output (ANSI, 256-colour, truecolor) | raw output is never rewritten; `term-min-contrast` lifts it when painted |
| business values | quota thresholds 40/70/90 %, layout sizes | not tokens (business rules and layout) |
| fixed boxes | line heights that fit text into a box, xterm's row height | geometry, not type; each listed with its reason in `hardcoded.test.ts` (`TYPE_ALLOWED`, `ALLOWED`). Other sizes and line heights are roles (`size-*`, `leading-*`, `control-*`, `mark-*`) |

## Cross-check: #24 registry, #17 token map, #18 inventory

- **Inventory → tokens.** `docs/theming-inventory.md` maps every row of the #17 audit
  (`31c2e56`: palette, 145 CSS colour values in 291 places, TS literals, gradients, chamfers, type,
  motion, pictures, dead rules) to a token or an issue. The new inventory check reads every
  token-shaped name in it: each is a token of the contract, a rename listed in §12 whose
  replacement is a token, a Netrunner palette entry, or a CSS word (`clip-path`, `text-shadow`,
  `letter-spacing`, `ease-out`). It found three open rows: `text-inactive-identity` (renamed to
  `text-inactive-card` without a §12 row) and two abbreviated §12 cells (`-user-line`, and the
  `-green` / `-map` / `-darken` style shorthands); all written out. Open rows now: **0**.
  §13 and §14 record #19, #20 and this step.
- **Registry → primitives.** Every family of [ui.md › Registry](ui.md#registry-of-duplicate-families-24)
  is either migrated (dialogs 14/14, transfer shells 2/2, notices 12/12, switches 9/9, server
  sections, cards 7/7, options, menu rows, two-step confirms 5/5, late focus, outside press 3/3,
  node sections 3/3, job progress 2/2, inline rename 2/2) or kept apart with its reason (tabs,
  status pips, creation buttons, pane headers, Glitch / Think; the `.herr`, `.chat-note err`,
  `.chat-note`, `.err` lines). Unclosed rows: **0**.
- **Registry ↔ token map.** The kept-apart families read the same roles as the migrated ones
  (status pips: `status-*` by kind; creation buttons: `create-*` per entity; tabs:
  `interactive-selected` / `text-on-selected`, `accent-brand` / `text-on-brand`,
  `accent-highlight` / `text-on-highlight`). The shared controls read only `--ui-*` component
  variables derived from tokens (`ui.css :root`).
- **Regression checks for removed duplicates.** `ui.test.ts › one implementation` (the live
  families: no screen builds its own veil, box, notice, switch, server fold, card, option, menu
  row, node fold, progress bar, armed timer, late focus, key listener, prompt box) and, new,
  `acceptance.test.ts › removed duplicates stay removed`: the dead quota rules (`.seg.hot`,
  `.seg.small`, `.tree .seg` / `.pc`, `.pc`, `.qrow`, `.cool`), old run states (`.st.w/.d`),
  `.repo-error .ui-btn`, `.clone-progress` / `.xfer-progress`, `.prefs .add input`, the
  `abtn` / `hs-pill` / `btn` / `chip` families, the `.hs-act` fallback, and 10 removed or
  renamed tokens.

## QA matrix

Captures of all 119 scenarios (`scripts/visual/scenarios.mjs`; Standard: `scenarios-standard.mjs`)
in each column, DPR 1 (Netrunner Dark also DPR 1.25), at 1440×900. Folders (local, not in the
repository):

| Column | Folder | Captured | `scan.mjs` |
| --- | --- | --- | --- |
| Netrunner Dark vs `31c2e56` | `/home/user/vis/current` vs `/home/user/vis/baseline` (DPR 1 and 1.25) | 238 / 238 | — (it is Netrunner) |
| Fixture dark, Netrunner words | `/home/user/vis/qa/plain-fixture-dark-netrunner` | 119 / 119 | 0 Netrunner colours, 0 pictures, 0 animations, 0 text glows |
| Fixture light, Netrunner words | `/home/user/vis/qa/plain-fixture-light-netrunner` | 119 / 119 | same |
| Fixture dark, Standard | `/home/user/vis/qa/plain-fixture-dark-standard` | 119 / 119 | same |
| Fixture light, Standard | `/home/user/vis/qa/plain-fixture-light-standard` | 119 / 119 | same |
| Netrunner Dark, Standard | `/home/user/vis/qa/netrunner-dark-standard` | 119 / 119 | — |

`scan.mjs` reads every element and pseudo-element of every capture (pure black and white aside, as
browser defaults). Under Netrunner it reports, as a control, 119 of 119 captures with Netrunner
colours, pictures, animations and glows.

Legend: **=** pixel- and style-identical apart from inline colour references now reading tokens;
**nav** the Deck Config nav difference (below); **new** a scenario with no v0.21.1 baseline;
**viewed** screenshots looked at (contrast, long strings, Netrunner colours, backgrounds, glow,
glitch), at full or half scale; **scan** checked by `scan.mjs` only.

| Surface / state | Scenarios | Netrunner Dark vs `31c2e56` | Fixture dark | Fixture light | Standard (fixture dark / light, Netrunner Dark) |
| --- | --- | --- | --- | --- | --- |
| Title bar, view tabs, update offer | `update-offer-titlebar`, `hover-vtab`, `hover-gear`, `tabbar-hover` | = | viewed | viewed (DECK caret ink fixed) | viewed |
| Sidebar: repository / worktree / session tree, default width | `sidebar-runs-active-mode`, `sidebar-runs-folded`, `sidebar-tab-expanded`, `sidebar-hover-row` | = | viewed | viewed (selected pinned row path ink fixed) | viewed |
| Sidebar expanded (480 px) | `sidebar-wide` | = | viewed | viewed | viewed |
| Identities with segmented quota, micro telemetry, unmanaged | `sidebar-identities`, `-micro`, `-unmanaged`, `accounts-overlay` | = | viewed | viewed | viewed |
| Activity matrix (open / folded) | `sidebar-activity-matrix`, `-folded` | = | viewed | scan | viewed |
| Several servers, offline node, legacy servers | `sidebar-servers-xfer`, `offline-node`, `legacy-servers` | = | scan | viewed | scan |
| Chat (question, permission, done, slash, draft, menus, abort, sign-in) | `deck-chat-*` (10) | = | viewed | viewed | viewed |
| Terminal (Claude fresh / grown, shell, split, deck-server shell) | `deck-terminal-*` (5) | = | viewed | viewed | viewed |
| Daemons (toggle only; the stand-in has no entries) | `deck-chat-daemons-toggled` | = | scan | scan | scan |
| Archive (list, expanded, restore hover, delete armed, run delete armed, filter empty, node error, new group) | `archives-*` (8) | = (computed `flex-wrap` on the row actions, no pixel) | viewed | viewed | viewed |
| Catalogue / sync (catalogue, item, search, tag, group, sync ×2, pick all, confirm, personal menu) | `loadout-*` (10) | = | viewed | viewed | viewed |
| Uplink (list, hover, filtered empty) | `uplink*` (3) | = | scan | viewed | scan |
| Quickhacks (collapsed, wizard, execute, hover, menu) | `quickhacks-*` (5) | = | viewed | scan | viewed |
| Settings: Deck Config sections | `prefs-*` (20 with a baseline) | nav | viewed | viewed | viewed |
| Settings: OPTICS / APPEARANCE | `prefs-appearance`, `-keyboard`, `-fallback`, `-unknown` | new | viewed | viewed | viewed |
| Menus (pane, workspace, danger hover, two-step confirm, copy-to submenu, identity, server scope) | `menu-*` (7) | = | scan | viewed | scan |
| Command palette (plain, filtered, arrows, no match) | `palette*` (4) | = | viewed | scan | scan |
| Dialogs (new tab, open repository ×4, new worktree, rename, transfer ×3, harness transfer, add identity) | `dialog-*` (12) | = | viewed | viewed | viewed |
| Add node dialog (over Deck Config) | `dialog-add-node*` (3) | nav (the nav under the scrim) | viewed | scan | scan |
| Onboarding / first run | `first-run`, `first-run-hover-establish`, `prefs-nodes-first-run` | = / = / nav | scan | viewed | scan |
| Focus-visible (deck tab, view tab, scope menu, gear, Deck Config, dialog, sidebar) | `focus-visible-*` (7) | = (Deck Config: nav) | viewed (crops) | viewed (crops) | viewed (Netrunner Dark crops) |
| Empty states | `archives-filter-empty`, `uplink-filtered-empty`, `palette-no-match`, `quickhacks-collapsed` | = | scan | scan | scan |
| Error states | `archives-xfer-error`, `dialog-add-node-error`, `offline-node`, `deck-chat-signin` | = / nav / = / = | viewed | viewed | viewed |
| Destructive / armed | `archives-delete-armed`, `archives-run-delete-armed`, `menu-workspace-confirm`, `menu-workspace-hover-danger`, `prefs-nodes-remove-armed` | = (last: nav) | viewed | viewed | scan |
| Disabled | `prefs-appearance` (unavailable modes), `prefs-nodes-scanning` (RESCAN), chat ANSWER before a choice | new / nav / = | viewed | viewed | viewed |
| Selected | `loadout-tag-selected`, selected tree rows and sessions, Deck Config nav, CATALOGUE / SYNC | = (nav: nav) | viewed | viewed | viewed |
| Loading / progress | `dialog-open-repository-cloning`, `prefs-nodes-scanning` | = / nav | scan | viewed | scan |
| Notifications, toasts | — | not reachable in the stand-in | — | — | — |

Results of the review:

- No Netrunner colour, picture, pattern, glow, glitch or animation under the fixture, in any of the
  476 fixture captures (`scan.mjs`), and none seen. Corners are square, the QuotaBar shows whole
  10 px segments only.
- Long strings (Standard's longer labels, `COPY TO DECK-SERVER @ DEV@BUILD-BOX.EXAMPLE.COM`, node
  addresses, paths) fit or ellipsize as in Netrunner; no control moved.
- Two contrast bugs in the shared token layer, both a text without the ink of its fill: fixed
  (below). The fixture's serif `font-text` is on purpose (it shows `font-text` readers).
- An automated per-element contrast scan of the captures was tried and dropped: chamfered
  controls paint their fills on pseudo-elements and clipped layers, so the background under a
  text cannot be read from computed styles reliably (it reported 1:1 for correct text). Contrast is
  held by the token pairs (`theme.test.ts › contrast`) and by the review above.

## Before / after against `31c2e56`

Same stand-in data, fixed clock, fonts and DPR (scripts/visual/README.md › Determinism); the
baseline was captured from a worktree of `31c2e56`; no baseline was updated, no area masked, no
threshold set (`compare.mjs` compares exactly).

| | Count |
| --- | --- |
| Baseline captures (115 scenarios × DPR 1, 1.25) | 230 |
| Current captures (119 × 2) | 238 |
| Only in the current tree (the 4 OPTICS scenarios × 2, no v0.21.1 counterpart) | 8 |
| Pixel-identical | 182 of 230 |
| With pixel differences | 48 (24 scenarios × 2): every Deck Config capture and the add-node dialog over it; 2 265 – 11 801 px each, all inside the nav column (x 231–399 CSS px) |
| Non-`[style]` computed-style / DOM difference lines | 774 |
| `[style]` attribute lines | 1 714, all of which change only colour references; 0 change anything else |

The explained differences (none blocks: each is a decided change of a step, checked there):

| Difference | Lines / captures | Cause |
| --- | --- | --- |
| Inline `style` colours read tokens | 1 714 `[style]` lines in all 238 captures (the title's glitch slices are in every one) | `var(--yel)` / `rgb(57, 255, 90)` → `var(--fx-slice-*)` etc.; the computed colours are the same (#18, #19) |
| `ui-field` class on plain text inputs | 408 lines (an element key changes: REMOVED / ADDED pairs with the same computed styles) | #18 `948af1f`: one field layer for the plain text inputs (Key Vault, palette, add node) |
| `.task-progress` | 16 lines | #24 `753db78`: `.clone-progress` / `.xfer-progress` merged, same computed styles |
| `.ac-acts` `flex-wrap: nowrap → wrap` | 12 lines (archive rows), no pixel | #21 `19b4b49`: a run row's buttons wrap instead of running into STATUS with Standard's longer words |
| Deck Config nav: OPTICS entry enabled, entries below 1.5 px lower | 338 lines; the 48 pixel captures | #22 `f1c2564`: OPTICS was a dimmed "soon" entry (`a.soon`: 11.5 px type, opacity .6); as a real section it is a normal entry (12.5 px), 1.5 px taller, so the entries below it move down by 1.5 px |

Netrunner Dark with the Netrunner lexicon is otherwise the v0.21.1 look, pixel for pixel at DPR 1
and 1.25. The two token fixes of this step changed no Netrunner pixel or computed style (their
Netrunner values are the colours the elements had).

## Changes in this step

| Commit | What |
| --- | --- |
| `3224873` | `acceptance.test.ts`: theme-branch, shared-control override, native boundary, inventory, removed-rule scans, each with planted samples; lexicon completeness negatives; inventory rows written out |
| `25254f0` | `behaviour.mjs`: `role-split`, `switch-cycles` (terminal, chat), `--only`; `themeSubscribers()` export |
| `062033c` | fix: `text-on-selected-muted` for the path of a selected pinned row |
| `74aaa44` | fix: `text-on-brand-accent` for the DECK tab's scope caret |
| `37c753c` | `theming-guide.md`, `scan.mjs`, `theming.md` clean-up |
| this file | the acceptance record |

Tokens: 340 → 342 (`text-on-selected-muted`, `text-on-brand-accent`; [theming.md › Fills and their
ink](theming.md#fills-and-their-ink)).

### After the final review

| What | Change |
| --- | --- |
| Effect gates | `!important` dropped from every `:root[data-fx-*="off"]` rule: they win by selector (the quota bar's breathe gate reads `.ui-q-bar .ui-q-glow` to out-rank `.ui-q-bar.qN .ui-q-glow`). `hardcoded.test.ts` pins the three `!important` that predate theming (selected-row ink ×2, reduced-motion quota bar) and fails on any new one |
| Fault screen | v0.21.1's `11px Consolas,monospace` restored through a new typography token `font-fault` (Netrunner `Consolas,monospace`; the fixture its mono). The "show the first error of a cascade" change was taken back: the fault screen again shows the error it is given, as in v0.21.1 |

Tokens: 342 → 343 (`font-fault`).

## Behaviour changes (approved by the owner, 2026-12-16)

Not looks, so not covered by "Netrunner Dark unchanged"; each came from merging duplicate
controls into one (#24); the owner approved them, and the Deck Config nav shift, on 2026-12-16. Each can be taken back
on its own.

| Where | v0.21.1 | Now |
| --- | --- | --- |
| HarnessSync confirm | Esc did nothing (its footer already said "Esc") | Esc closes it |
| Add identity (ACCOUNTS) dialog | Esc did nothing; Esc / backdrop were not held while a sign-in ran | Esc closes it; while a sign-in runs (busy) Esc and the backdrop are held off, as in every other dialog |
| PromptBox (the one text prompt) | one of the two old prompts let Enter / Esc go on to the page | Enter / Esc are consumed (`preventDefault`) |
| Text prompts and inline renames | Enter during IME composition could commit | Enter during IME composition is ignored |
| Inline renames (sidebar, chat title) | blur after Enter / Esc could save a second time; the sidebar's Esc reached the page | each edit ends once; the sidebar's Esc is consumed |
| Option lists | selected state only by class | also `aria-current` for screen readers (no visual change) |
| Deck Config nav | `VIEW · soon` dimmed placeholder | the OPTICS section (#22); entries below it 1.5 px lower (see above) |

## Test counts

| Suite | Before this step | After |
| --- | --- | --- |
| `npm test` (vitest) | 673 tests in 45 files | 687 tests in 46 files, all passing |
| `scripts/visual/behaviour.mjs` | 92 checks | 108 checks, all passing |
| `npm run typecheck`, `npm run build` | pass | pass |
| `compare.mjs` vs `31c2e56` | — | 182 identical, 48 with the explained nav difference, 8 new |
| `scan.mjs` over the 4 fixture columns | — | 476 captures, 0 findings |

## Not verified, and why

| What | Why | What holds it instead |
| --- | --- | --- |
| `WebviewWindow.setBackgroundColor` in a real Tauri window / WebView2 | no Windows / WebView2 here; the stand-in fakes Tauri | `native.test.ts` (calls only on a change, opaque hex only, survives a refusal); capability ids checked against the Tauri permission reference |
| `cargo check` / a Tauri build | the Linux container has no GTK / WebKitGTK development files | none; must be run on a machine with the toolchain before release |
| The first native frame before any script for a non-default variant | needs the real window; Rust cannot read `localStorage` | documented limitation; `tauri.conf.json` pinned to Netrunner Dark's `surface-app` |
| OS windows (file pickers, notifications, installer, updater, native menus) | not drawn by Deck | out of scope by design |
| Fixture captures at DPR 1.25 | the matrix was captured at DPR 1 (Netrunner Dark was compared at both) | none for the fixture at 125 %; Netrunner Dark is compared at both DPRs, and the fixture's shapes are the same rules with other token values |
| DAEMONS panel with entries, transcript images, zoom veil, drop veil, MEMORY DEFRAG, REBOOT, running long jobs, toasts and notifications | not reachable in the browser stand-in (scripts/visual/README.md › Known gaps) | token and literal checks; these surfaces read the same roles |
| Mid-animation frames, `@keyframes` bodies | captures cancel infinite animations | `effects-switch` (no animation under the fixture; Netrunner's chains back) |
| A server's host terminal appearance vs Deck's | needs a protocol change; not in scope (#20) | documented; `term-min-contrast` on the client |
| Pixel-level contrast of every text in the captures | not reliable from computed styles (see QA results) | `theme.test.ts › contrast` on every fill / ink pair; visual review |
