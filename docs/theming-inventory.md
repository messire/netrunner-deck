# Theming inventory: where each hardcoded value went

The audit of `main` @ `31c2e56` listed every hardcoded visual value (inventory
sections 1–11). This page maps each row to what reads it now: a token of the
contract (`src/theme/contract.ts`, values in `src/theme/themes/netrunner.ts`), or
the issue that owns it when TH-02 #18 does not:

- **#19** (TH-03, done; §13): geometry of the decoration (chamfers, `clip-path`,
  gradient stops tied to a cut) → `shape` tokens; pictures (`url()` backdrops,
  the thinking sprite), the dot pattern and frame ornaments → `decoration`
  tokens; motion (keyframes, JS effects) → the motion policy. Weights,
  tracking, plain border widths and radii are #18 roles since the review (§12).
- **#20** (TH-04): surfaces outside the document: the xterm `ITheme`, the
  terminal's font options, `src-tauri/tauri.conf.json` `backgroundColor`, and
  xterm's own stylesheet (`@xterm/xterm/css/xterm.css`: `#000` composition view
  background, `#FFF` composition text, `#000` viewport background; imported by
  `index.tsx`, outside `src/`, so the literal check does not read it). Done:
  the `terminal` token group and its adapter, §13.

Token names below are those of the first migration; §12 maps the ones the
review renamed, merged or removed.

Catalogue and naming: [theming.md](theming.md#token-catalogue).

## 1–2. Palette and shared variables

The 12 palette variables of `styles.css:6` (`--red`, `--cy`, `--yel`, …) and the
font aliases `--fh` / `--ft` / `--fm` are gone. Each `var()` reference was
replaced by the token of its role; the counts below are the references
rewritten in `styles.css` and `ui.css` (one variable fans out to many roles,
which is the point of the semantic layer).

| Old variable | Refs | Now |
| --- | --- | --- |
| `--cy` | 140 | `text-accent` ×65, `line-accent` ×19, `accent-primary` ×14, `status-daemon-running` ×9, `focus-field` ×6, `interactive-selected` ×6, `entity-session` ×5, `text-link` ×5, `status-link-new` ×2, `check-accent` ×2, `info`, `code-inline-text`, `status-step-default`, `status-archive-active`, `status-sync-here`, `status-git-ahead`, `status-update-default` |
| `--fm` | 130 | `font-mono` ×130 |
| `--mut` | 124 | `text-muted` ×107, `entity-shell` ×2, `status-run-shell` ×2, `text-placeholder` ×2, `status-link-off` ×2, `checked-off` ×2, `status-daemon-default` ×2, `status-archive-pending`, `status-run-idle-chat`, `status-sync-same`, `diff-same-text`, `line-muted` |
| `--line` | 78 | `line-default` ×66, `scrollbar-thumb` ×12 |
| `--yel` | 68 | `entity-repo` ×11, `text-highlight` ×8, `selected-marker` ×7, `text-figure` ×7, `attention` ×7, `text-heading` ×6, `status-step-running` ×5, `status-run-blocked-map` ×3, `focus-ring` ×3, `line-highlight` ×2, `accent-highlight` ×2, `status-sync-there` ×2, `status-update-pending` ×2, `tab-active-fill`, `entity-user`, `status-file-uploading` |
| `--red` | 63 | `text-danger` ×10, `danger` ×9, `line-frame-hover` ×8, `status-link-offline` ×6, `status-run-working` ×5, `status-daemon-failed` ×4, `line-brand` ×3, `status-step-error` ×3, `view-tab-active-fill` ×2, `accent-brand` ×2, `tree-worktree-marker` ×2, `status-file-error` ×2, `invalid` ×2, `status-run-working-map` ×2, `chat-prompt`, `entity-branch`, `status-update-failed` |
| `--txt` | 53 | `text-default` ×53 |
| `--org` | 42 | `status-run-blocked` ×11, `text-warning` ×7, `entity-command` ×6, `warning` ×5, `chat-question` ×4, `status-link-degraded` ×3, `status-daemon-stopped` ×2, `status-archive-failed`, `entity-personal`, `status-git-behind`, `status-link-connecting` |
| `--tcy` | 36 | `text-label` ×19, `line-quiet` ×8, `status-run-recent-map` ×4, `status-run-idle` ×2, `entity-pane` ×2, `diff-file-text` |
| `--grn` | 36 | `entity-worktree` ×13, `status-run-working-chat` ×4, `status-daemon-done` ×4, `status-link-online` ×3, `success` ×2, `entity-skill` ×2, `checked-on` ×2, `entity-agent`, `status-step-ok`, `status-archive-restored`, `text-success`, `diff-add-text`, `status-update-restored` |
| `--fh` | 31 | `font-display` ×31 |
| `--ft` | 25 | `font-text` ×25 |
| `--pan` | 4 | `surface-panel` ×4 |
| `--bg` | 2 | `surface-app` ×2 |
| `--dred` | 1 | `scrollbar-thumb-hover` |

Shared-UI variables (`ui.css:5-7`, inventory §2.2) keep their names and read
tokens: `--ui-surface` → `surface-control`, `--ui-ink` → `text-on-solid`,
`--ui-focus` → `focus-ring`, `--ui-danger-text` → `text-danger-control`,
`--ui-mark-surface/-line/-count` → `tag-fill` / `tag-line` / `tag-count`.
Hover, pressed and armed fills still use `color-mix()`, now towards
`interactive-lighten` / `interactive-darken` instead of `#FFF` / `#000`.

Local component variables (inventory §2.3: `--pc --pf --bc --ac --c --f --pb
--pl --bub --bubb --b --f --b0 --f0 --hb --hf --ht --hi --ha --bf --dim --tk*`)
stay as a component layer; their values now read tokens. The layout widths
(`--ac-*`, `--up-*`, `--hs`) are not tokens. The quota geometry is the theme's
since #19 (`quota-*`, `slant-segment`); the glow sizes `--gb --gs --hb --hs`
on `.ui-q-bar` are scaled by `quota-glow`. `.chat-log` no longer redefines
`--fm`.

## 3. Colour literals in CSS (145 values, 291 places)

"Inside" means the value is part of a whole-value token (gradient `paint`,
`shadow` or `image`) rather than a colour token of its own. "Palette source"
rows were the definitions of the old variables; the value lives on as a private
`--p-*` palette entry of Netrunner Dark. A value with several tokens served
several roles.

| # | Value | Uses | Now |
| --- | --- | --- | --- |
| 1 | `#120A10` | 35 | `text-on-selected` ×10, `surface-panel` ×8, `text-on-accent` ×5, `text-on-brand` ×4, `text-on-danger` ×3, `text-on-highlight` ×3; palette source, now a `netrunner.ts` palette entry; dead declaration removed (`.cells b.b`) |
| 2 | `#0B0609` | 12 | `surface-field` ×7; inside `shadow-menu`, `shadow-palette`, `shadow-server-menu`, `shadow-window`; palette source, now a `netrunner.ts` palette entry |
| 3 | `#FF6B7A` | 6 | `line-selected` ×5, `diff-del-text` |
| 4 | `rgba(0,0,0,.6)` | 6 | inside `shadow-badge`, `shadow-dialog`, `shadow-dropdown`, `shadow-menu`, `shadow-popover` |
| 5 | `rgba(103,224,227,.1)` | 6 | `interactive-hover-bg` ×5, `code-inline-bg` |
| 6 | `rgba(255,43,74,.45)` | 6 | `line-frame` ×5, `grip-hover` |
| 7 | `rgba(255,43,74,.6)` | 6 | `line-connector` ×4, `glow-brand`; dead declaration removed (`.cells b.w`) |
| 8 | `#FFF` | 5 | palette source, now a `netrunner.ts` palette entry |
| 9 | `rgba(14,5,9,.6)` | 5 | `surface-plate-quiet` ×5 |
| 10 | `rgba(14,5,9,.82)` | 5 | `surface-plate` ×5 |
| 11 | `#7A3A4A` | 4 | `status-run-idle-map` ×4 |
| 12 | `#C0132A` | 4 | `tree-repo-bracket`; inside `tree-fill-selected`; palette source, now a `netrunner.ts` palette entry |
| 13 | `#FCEE0A` | 4 | `accent-highlight` ×2, `xterm-bubble-user-line`; palette source, now a `netrunner.ts` palette entry |
| 14 | `rgba(18,10,16,.72)` | 4 | `overlay-wash-side` ×4 |
| 15 | `#3A1422` | 3 | `backdrop-dot`; dead declaration removed (`.cells b`) |
| 16 | `#67E0E3` | 3 | `accent-primary` ×2; palette source, now a `netrunner.ts` palette entry |
| 17 | `#FFA62B` | 3 | `status-run-blocked` ×2; palette source, now a `netrunner.ts` palette entry |
| 18 | `rgba(0,0,0,.35)` | 3 | `surface-media` ×2; inside `fx-scanlines` |
| 19 | `rgba(0,0,0,.45)` | 3 | `surface-code` ×3 |
| 20 | `rgba(10,5,8,.6)` | 3 | `surface-card` ×3 |
| 21 | `rgba(103,224,227,.06)` | 3 | `server-row-fill` ×2, `interactive-hover-bg-faint` |
| 22 | `rgba(103,224,227,.08)` | 3 | `interactive-hover-bg-soft` ×3 |
| 23 | `rgba(103,224,227,.35)` | 3 | `selection-text-bg`, `daemon-enter-line`, `glow-accent-soft` |
| 24 | `rgba(103,224,227,.5)` | 3 | `create-account-line` ×2, `section-scan` |
| 25 | `rgba(252,238,10,.5)` | 3 | `create-repo-line` ×2; inside `fx-title-fringe-hot` |
| 26 | `rgba(43,255,136,.6)` | 3 | `create-worktree-line` ×3 |
| 27 | `#00F0FF` | 2 | `fx-channel-cyan` |
| 28 | `#130C12` | 2 | `chat-tool-fill`; palette source, now a `netrunner.ts` palette entry |
| 29 | `#1B1219` | 2 | `surface-badge` ×2 |
| 30 | `#2BFF88` | 2 | `xterm-bubble-agent-line`; palette source, now a `netrunner.ts` palette entry |
| 31 | `#4A1020` | 2 | palette source, now a `netrunner.ts` palette entry; dead declaration removed (`.cells b.i`) |
| 32 | `#8A0E22` | 2 | inside `tree-fill-selected` |
| 33 | `#FF0033` | 2 | `fx-channel-red` |
| 34 | `#FF2B4A` | 2 | `accent-brand`; palette source, now a `netrunner.ts` palette entry |
| 35 | `rgba(0,0,0,.25)` | 2 | `surface-well` ×2 |
| 36 | `rgba(0,0,0,.3)` | 2 | `surface-well-strong` ×2 |
| 37 | `rgba(10,5,8,.5)` | 2 | `surface-inset` ×2 |
| 38 | `rgba(103,224,227,.12)` | 2 | `progress-track`; inside `fx-scanlines-hot` |
| 39 | `rgba(103,224,227,.22)` | 2 | `create-session-glow`, `code-inline-line` |
| 40 | `rgba(103,224,227,.55)` | 2 | `quickhack-line`; inside `fx-title-fringe` |
| 41 | `rgba(103,224,227,.6)` | 2 | `create-account-glow`; inside `fx-title-fringe-hot` |
| 42 | `rgba(103,224,227,.8)` | 2 | `glow-accent` ×2 |
| 43 | `rgba(11,6,9,.45)` | 2 | `overlay-wash-main` ×2 |
| 44 | `rgba(14,5,9,.75)` | 2 | `surface-plate-soft` ×2 |
| 45 | `rgba(155,232,234,.3)` | 2 | `chat-chip-line` ×2 |
| 46 | `rgba(155,232,234,.35)` | 2 | `chat-badge-line` ×2 |
| 47 | `rgba(18,10,16,.92)` | 2 | `surface-chrome` ×2 |
| 48 | `rgba(252,238,10,.55)` | 2 | `create-repo-glow`, `glow-attention` |
| 49 | `rgba(255,166,43,.06)` | 2 | `warning-bg`, `chat-question-bg` |
| 50 | `rgba(255,43,74,.3)` | 2 | `line-frame-muted` ×2 |
| 51 | `rgba(255,43,74,.5)` | 2 | `tree-row-line`, `tree-row-tab` |
| 52 | `rgba(255,43,74,.55)` | 2 | `tree-repo-line`; inside `fx-title-fringe` |
| 53 | `rgba(40,36,42,.75)` | 2 | `surface-name-tab` ×2 |
| 54 | `rgba(63,167,170,.6)` | 2 | `create-session-line` ×2 |
| 55 | `#0B1716` | 1 | `chat-agent-fill` |
| 56 | `#0C1A13` | 1 | `xterm-bubble-agent-fill` |
| 57 | `#0C1B20` | 1 | palette source, now a `netrunner.ts` palette entry |
| 58 | `#0C2022` | 1 | `create-account-fill` |
| 59 | `#0F2219` | 1 | `create-worktree-fill` |
| 60 | `#10262A` | 1 | `section-fill-hover` |
| 61 | `#103236` | 1 | `create-account-fill-hover` |
| 62 | `#123A3C` | 1 | `card-active-fill` |
| 63 | `#143323` | 1 | `create-worktree-fill-hover` |
| 64 | `#143A3C` | 1 | dead declaration removed (`.cells b.a`) |
| 65 | `#160910` | 1 | `surface-banner-danger` |
| 66 | `#1A0B12` | 1 | dead declaration removed (`.cells b.i`) |
| 67 | `#1A1808` | 1 | `xterm-bubble-user-fill` |
| 68 | `#1C180E` | 1 | `chat-user-fill` |
| 69 | `#211D0C` | 1 | `create-repo-fill` |
| 70 | `#2A0F1C` | 1 | `interactive-hover-chrome` |
| 71 | `#2A1019` | 1 | dead declaration removed (`.seg`) |
| 72 | `#2A2608` | 1 | `group-drop-fill` |
| 73 | `#2E290E` | 1 | `create-repo-fill-hover` |
| 74 | `#2E9A6A` | 1 | `chat-agent-rim` |
| 75 | `#39767B` | 1 | palette source, now a `netrunner.ts` palette entry |
| 76 | `#3FA7AA` | 1 | palette source, now a `netrunner.ts` palette entry |
| 77 | `#5A2030` | 1 | `var()` fallback removed; `.hs-act` reads `line-default` (the fallback never applied) |
| 78 | `#641D30` | 1 | `chat-tool-rim` |
| 79 | `#7A5A6A` | 1 | `text-inactive-identity` |
| 80 | `#7A5C6E` | 1 | palette source, now a `netrunner.ts` palette entry |
| 81 | `#9A0F28` | 1 | inside `tree-session-fill-selected` |
| 82 | `#9B7A8C` | 1 | `text-dim` |
| 83 | `#9BE8EA` | 1 | palette source, now a `netrunner.ts` palette entry |
| 84 | `#ABC1C7` | 1 | palette source, now a `netrunner.ts` palette entry |
| 85 | `#B3A80F` | 1 | `chat-user-rim` |
| 86 | `#B8C9CC` | 1 | `text-code-output` |
| 87 | `#BFFCFD` | 1 | `text-link-hover` |
| 88 | `#E0183A` | 1 | inside `tree-session-fill-selected` |
| 89 | `#FF7387` | 1 | palette source, now a `netrunner.ts` palette entry |
| 90 | `rgba(0,0,0,.12)` | 1 | `overlay-selected-chip` |
| 91 | `rgba(0,0,0,.4)` | 1 | `surface-code-detail` |
| 92 | `rgba(0,0,0,.5)` | 1 | inside `fx-scanlines-hot` |
| 93 | `rgba(0,0,0,.65)` | 1 | inside `shadow-server-menu` |
| 94 | `rgba(0,0,0,.7)` | 1 | inside `shadow-palette` |
| 95 | `rgba(0,0,0,.75)` | 1 | inside `shadow-window` |
| 96 | `rgba(0,0,0,.85)` | 1 | `overlay-scrim-media` |
| 97 | `rgba(0,229,255,.04)` | 1 | `sync-client-fill` |
| 98 | `rgba(10,30,32,.55)` | 1 | `chat-compact-fill` |
| 99 | `rgba(103,224,227,.14)` | 1 | `composer-code-mark` |
| 100 | `rgba(103,224,227,.2)` | 1 | `create-account-glow-soft` |
| 101 | `rgba(103,224,227,.25)` | 1 | `glow-media` |
| 102 | `rgba(103,224,227,.28)` | 1 | `daemon-enter-from` |
| 103 | `rgba(103,224,227,.3)` | 1 | `composer-code-ring` |
| 104 | `rgba(103,224,227,.32)` | 1 | `create-session-scan` |
| 105 | `rgba(103,224,227,.45)` | 1 | `server-row-line` |
| 106 | `rgba(103,224,227,.7)` | 1 | inside `fx-slice-fringe` |
| 107 | `rgba(11,6,9,.55)` | 1 | `overlay-scrim-light` |
| 108 | `rgba(11,6,9,.72)` | 1 | `overlay-scrim` |
| 109 | `rgba(110,12,38,.62)` | 1 | inside `tree-worktree-fill` |
| 110 | `rgba(130,14,44,.7)` | 1 | inside `tree-worktree-fill-hover` |
| 111 | `rgba(14,5,9,.78)` | 1 | `surface-plate-firm` |
| 112 | `rgba(150,14,44,.78)` | 1 | inside `tree-worktree-fill` |
| 113 | `rgba(155,232,234,.18)` | 1 | `chat-thumb-line` |
| 114 | `rgba(160,140,150,.5)` | 1 | `card-number-line-inactive` |
| 115 | `rgba(18,10,16,.35)` | 1 | `surface-tabstrip` |
| 116 | `rgba(18,10,16,.55)` | 1 | `surface-side-panel` |
| 117 | `rgba(18,10,16,.8)` | 1 | `surface-field-translucent` |
| 118 | `rgba(192,19,42,.14)` | 1 | `tree-session-fill-hover-archive` |
| 119 | `rgba(192,19,42,.4)` | 1 | inside `tree-session-fill-hover` |
| 120 | `rgba(192,19,42,.55)` | 1 | inside `tree-row-fill-hover` |
| 121 | `rgba(192,19,42,.85)` | 1 | inside `tree-worktree-fill-hover` |
| 122 | `rgba(252,238,10,.04)` | 1 | inside `quickhack-fill-hover` |
| 123 | `rgba(252,238,10,.14)` | 1 | inside `quickhack-fill-hover` |
| 124 | `rgba(252,238,10,.18)` | 1 | `create-repo-glow-soft` |
| 125 | `rgba(255,166,43,.08)` | 1 | `chat-blocked-bg` |
| 126 | `rgba(255,166,43,.12)` | 1 | `chat-question-bg-hover` |
| 127 | `rgba(255,166,43,.6)` | 1 | `quickhack-line-personal` |
| 128 | `rgba(255,255,255,.75)` | 1 | `fx-scan-light` |
| 129 | `rgba(255,43,74,.08)` | 1 | `diff-del-bg` |
| 130 | `rgba(255,43,74,.12)` | 1 | inside `fx-scanlines-hot` |
| 131 | `rgba(255,43,74,.18)` | 1 | `danger-bg` |
| 132 | `rgba(255,43,74,.25)` | 1 | `pane-header-wash` |
| 133 | `rgba(255,43,74,.35)` | 1 | `card-rule` |
| 134 | `rgba(255,43,74,.4)` | 1 | `card-separator` |
| 135 | `rgba(255,43,74,.7)` | 1 | inside `fx-slice-fringe` |
| 136 | `rgba(255,43,74,.85)` | 1 | inside `fx-title-fringe-hot` |
| 137 | `rgba(43,255,136,.07)` | 1 | `diff-add-bg` |
| 138 | `rgba(43,255,136,.22)` | 1 | `create-worktree-glow` |
| 139 | `rgba(43,255,136,.85)` | 1 | `create-worktree-line-hover` |
| 140 | `rgba(57,255,90,.8)` | 1 | inside `fx-title-fringe-hot` |
| 141 | `rgba(74,16,32,.5)` | 1 | `line-subtle` |
| 142 | `rgba(8,4,6,.55)` | 1 | `surface-terminal` |
| 143 | `rgba(8,4,6,.8)` | 1 | `overlay-drop` |
| 144 | `rgba(90,12,28,.25)` | 1 | inside `tree-session-fill-hover` |
| 145 | `rgba(90,12,28,.35)` | 1 | inside `tree-row-fill-hover` |

## 4. Colour literals outside CSS

| Place | Now |
| --- | --- |
| `TerminalView.tsx:602-607` xterm `ITheme` (21 colours) | `term-*` through `src/theme/terminal.ts` (§13) |
| `TerminalView.tsx:593,179,595-597` terminal font family, size, line height, cursor | family: `term-font` (§13); size, line height, cursor shape: unchanged (type scale and behaviour, not theme roles) |
| `TerminalView.tsx:16-19` dialogue tints `\x1b[38;2;255;246;168m`, `\x1b[38;2;143;245;184m` | `term-dialogue-user`, `term-dialogue-agent` (§13) |
| `TerminalView.tsx:705` header status `#FF2B4A` / `#FCEE0A` | `text-danger` / `text-highlight` |
| `QuotaBar.tsx:147,156` glitch tear and block colours `#FF0033`, `#00F0FF`, `#fff`, `#0b0609` | `fx-channel-red`, `fx-channel-cyan`, `fx-flash`, `fx-void`; `var(--q)` unchanged |
| `Glitch.tsx:9` slice colours | `fx-slice-title` ×2, `fx-slice-hot`, `fx-slice-green` ×2, `fx-slice-cool` |
| `Sidebar.tsx:445-446` badge pulse `rgba(103,224,227,0 / .95)` | glow `0 0 8px` + `tokenValue("fx-badge-glow")`; the calm frame is `0 0 0 transparent` (same computed value). `brightness(1.7)`, 420 ms, `ease-out` stay in the effect's code; the flash is the `pulse` effect (#19, §13) |
| `Sidebar.tsx:368,392` `var(--red)` | `text-danger` |
| `harness-sync.ts:38-45` STATUS table | `status-sync-conflict`, `-here`, `-there`, `-new` (×2), `-deleted` (×2), `-same` |
| `HarnessSync.tsx:408-411` plan groups | `status-sync-here`, `status-sync-there`, `status-sync-deleted` ×2 |
| `HarnessSync.tsx:265`, `HarnessView.tsx:223` notices | `text-danger` / `text-success` (the `✕` prefix test is unchanged: logic) |
| `HarnessSync.tsx:298` DIFFER badge | `status-sync-there` |
| `HarnessSync.tsx:365` RESOLVE heading | `status-sync-conflict` |
| `HarnessSync.tsx:234,357,413` `--c` | carries the status tokens above |
| `Tag.tsx` `stateVar()` → `--ui-state` | unchanged mechanism; callers pass tokens |
| `index.tsx:11` boot error | `surface-app`, `text-danger`; since the review `font-mono` and `tracking-label` (the crash screen is in no capture; its font changes from Consolas to the mono token) |
| `src-tauri/tauri.conf.json:25` `backgroundColor #0B0609` | kept: the colour before any script; pinned to Netrunner Dark's `surface-app` by `terminal.test.ts`; at run time `src/theme/native.ts` (§13) |
| `index.html` | nothing to map; the build inlines the default family's tokens (`vite.config.ts`) and loads `/theme-boot.js` for a stored other variant (§13) |
| `ChatView.tsx:24-26` `MODE_VARIANT` | Button variants, not colours: unchanged |
| `Think.tsx` `THINK_MODE`, tones | unchanged (dormant vector glyph reads `--tk*` from CSS, which read tokens) |

Non-colour TS literals (`Reveal.tsx`, `AgentsPanel.tsx`, `Glitch.tsx` timing,
`QuotaBar.tsx` timing, layout numbers in `App.tsx` and others): the timings are
the character of each effect and stay in its code; whether the effect runs is
the motion policy (#19, §13). Layout and business thresholds (quota
40/70/90 %) are not tokens at all.

## 5. Gradients, colour-mix, shadows, filters, blend

- **Colour inside gradients and shadows**: every colour stop now reads a
  colour token; the geometry around it (angle, stop positions tied to a chamfer
  cut) reads the `shape` tokens since #19; blur and offset stay in CSS.
- **Whole-value tokens**, where the gradient or shadow is one decision of the
  family rather than geometry:
  - `paint`: `tree-row-fill-hover`, `tree-fill-selected` and the other tree
    fills (`.row`, `.wt-tab`, `.ss` hover and selected), `quickhack-fill-hover`
    (`.hk:hover`).
  - `shadow`: `shadow-menu`, `-palette`, `-server-menu`, `-window`, `-dialog`,
    `-popover`, `-dropdown`, `-badge`; `fx-title-fringe`, `fx-title-fringe-hot`,
    `fx-slice-fringe` (the glitch `text-shadow`s).
  - `image`: `fx-scanlines`, `fx-scanlines-hot` (`.glitch .g-scan`).
- **color-mix()**: `.hs-act:hover` and the 13 `ui.css` mixes keep their
  percentages; the mixed colours are tokens (`interactive-lighten`,
  `interactive-darken`, the control's own tokens).
- **Transitions, animation declarations**: animations that decorate are
  switched by the motion policy (#19, §13); transitions of hover and state
  stay (they are feedback, not effects).
- **Mix-blend / backdrop-filter**: unchanged (`screen`, `blur(2px)`).
- **border-radius, non-1px borders, outlines**: widths and radii are #18 roles
  (§12); their colours are tokens (`focus-ring`, `line-*`).
- **Filters with colour** (`drop-shadow(… var(--grn))`, `.think` red glow):
  the colour is a token (`entity-worktree` for `.tr-btn.wt .ln:after`,
  `glow-brand` for `.think`); the glow itself is the `glow` effect (#19).

## 6. Chamfer geometry (60 polygons)

Closed in #19 (§13): every chamfer and slant reads a `shape` token (a tree
row's side tab too: `slant-row-tab`); icon shapes (chevron, arrows, warning
triangle, error cross) stay literal.

## 7. Typography

- Families: `--fh` / `--ft` / `--fm` → `font-display` / `font-text` /
  `font-mono` (the `@fontsource` imports stay).
- The display weight of the type-roles block (`600`) → `weight-display`.
- `text-transform:uppercase` (11 places) → `case-display`; the 7 `none` stay
  (they undo an inherited value, not a look).
- Other weights and letter-spacing: weight and tracking roles since the review
  (§12). Sizes and line heights: roles since TH-08 #25 (§15).

## 8. Motion

Closed in #19 (§13): each decorative animation is mapped to an effect and
stopped by `:root[data-fx-<effect>="off"]`; JS effects run through
`whileOn` (`src/theme/fx.ts`). Keyframes, durations and easings are the
effect's character and stay in CSS / its code. The colours used inside
animated properties read tokens (e.g. `fx-reveal-sweep`, `fx-*`).

## 9. Backgrounds, assets, icons

- `url()` backdrops (`bg-left/center/right.jpg`) and the thinking sprite:
  `backdrop-side`, `backdrop-main`, `backdrop-aside`, `glyph-working` (#19).
  Their washes are tokens: `overlay-wash-side`, `overlay-wash-main`.
- Body dot grid: colour → `backdrop-dot`; the pattern → `backdrop-pattern`
  (#19); its size and opacity stay in CSS (no pattern, nothing to size).
- Sounds, fonts, glyph icons: not visual tokens.

## 10. Dead, overridden or dormant styles

Removed because they never applied (no pixel or computed style changes):
the `.seg` repeating background with `#2a1019`, the old `.cells b` border
`#3a1422`, and the old `.cells b.w/.a/.i/.b` backgrounds, border colours and
box-shadows that the later `.cells b` block overrides. The `.hs-act`
`var(--line,#5a2030)` fallback is gone.

Kept as they are (fixing them would change the look; listed in
[theming.md](theming.md#known-look-bugs)): the missing `.ss-st.d` rule, the
unstyled `.err`, the overridden `.wt{color}`, the dormant `.thinkv`, the
unreferenced classes (`.zone*`, `.logo`, `.qrow`, …), which read tokens like
everything else until they were removed (#24, #233).

## 11. Cross-cutting observations

1. One hex, many roles: split into tokens by role; the test fixture gives
   them distinct values and `theme.test.ts` keeps the pairs Netrunner shares.
2. Same state, different colours per surface: kept as per-surface status tokens
   (`status-run-working`, `-working-map`, `-working-chat`, …).
3. Effect-only hues: the `effects` group (`fx-*`).
4. Tinted darks: each is a named token of the role it fills.
5. Alpha variants: `rgba(var(--p-<hue>-rgb),a)` in `netrunner.ts`, see
   [theming.md](theming.md#alpha-and-the-comma-form).
6. Focus: `focus-ring` and the `--ui-focus` alias; no new focus styles.

## 12. After the review of #18

Renamed, merged or removed. Up to #25 Netrunner Dark computed the same; the rows
marked #233 belong to the redesign, which changes every theme on purpose:

| Was | Now | Why |
| --- | --- | --- |
| `card-rule`, `card-separator` | removed | read by no rule |
| `text-on-accent` | `text-on-selected`, `row-fill-selected`, `surface-panel` | ink paired with its own fill; ink never used as a fill; merged on by #233 |
| `tab-active-fill`, `view-tab-active-fill` | `accent-highlight`, `accent-brand` | same value, same role (a highlight / brand fill with its ink) |
| `grip-hover` | `line-frame` | same value; the grip lights the frame line |
| `tree-row-tab` | `row-line` | same value, same row; merged on by #233 |
| `tree-worktree-marker` | `accent-brand` | same value; a brand marker |
| `create-repo-glow` | removed | same value, same glow; merged on by #233 |
| `create-session-scan`, `section-scan` | removed | effect lights, not component colours; merged on by #233 |
| `daemon-enter-from` (+ `server-row-fill` as its end) | `fx-reveal-sweep` (paint) | one effect fill |
| `daemon-enter-line` | `glow-accent-soft` | same value; the entering row's glow line |
| `xterm-bubble-agent-line`, `xterm-bubble-user-line` | `term-dialogue-agent`, `term-dialogue-user` | the tint of the same lines (since #237) |
| `diff-same-text`, `diff-file-text`, `code-inline-text` | `text-muted`, `text-label`, `text-accent` | same value, same meaning |
| `status-run-working-map` | `status-run-working` | same state, same paint |
| `status-run-working-chat`, `status-run-blocked-map`, `status-run-idle-chat`, `status-run-recent-map` | `status-run-working-soft`, `status-run-blocked-emphasis`, `status-run-idle-soft`, `status-run-recent` | named by paint, not screen |
| `interactive-lighten`, `interactive-darken` | `interactive-hover-mix`, `interactive-press-mix` | a light theme mixes toward dark |
| `status-run-idle`, `status-run-idle-faint`, `status-run-idle-map` | `status-run-idle-soft` | #234: one sign of a state, one colour |
| `status-step-ok`, `progress-track` | `success`, `quota-segment-off` | #234: a step's sign is StateIcon, job progress is Scale |
| `status-step-default`, `status-step-error` | `row-edge`, `danger` | #237: a step is a row, its tone the row's |
| `chat-compact-fill` | `chat-tool-fill` | #237: a compacted context is a line among the steps |
| `fx-channel-red`, `fx-channel-cyan`; `fx-slice-hot`, `fx-slice-green`, `fx-slice-cool` | `fx-channel-a`, `fx-channel-b`; `fx-slice-a`, `fx-slice-b`, `fx-slice-c` | hue-neutral |
| `overlay-scrim-light`, `overlay-scrim-media`; `overlay-selected-chip`; `pane-header-wash` | `overlay-scrim-soft`, `overlay-scrim-strong` | levels and roles by purpose; merged on by #233 |
| `quickhack-line`, `quickhack-line-personal`, `quickhack-fill-hover`; `group-drop-fill`; `server-row-fill`, `server-row-line`; `sync-client-fill`; `shadow-server-menu`; `tree-session-fill-hover-archive` | `command-card-line`, `command-card-line-personal`, `row-fill-hover`, `drop-target-fill`, `row-fill`, `row-line`, `surface-tint`, `shadow-menu` | component, not screen; merged on by #233 |
| `text-inactive-identity` | `text-inactive-card` | component, not screen (the name on an inactive account card, `.bio.off .acc`) |
| `brand-mark`, `brand-mark-gap`, `brand-mark-size`, `card-active-fill`, `card-active-frame`, `card-number-line-inactive`, `connector-height`, `create-account-fill`, `create-account-fill-hover`, `create-account-glow`, `create-account-glow-soft`, `create-account-ink`, `create-account-line`, `create-edge`, `create-repo-fill`, `create-repo-fill-hover`, `create-repo-glow-soft`, `create-repo-ink`, `create-repo-line`, `create-session-fill`, `create-session-fill-hover`, `create-session-glow`, `create-session-ink`, `create-session-line`, `create-side-weight`, `create-worktree-fill`, `create-worktree-fill-hover`, `create-worktree-glow`, `create-worktree-ink`, `create-worktree-line`, `create-worktree-line-hover`, `fx-scan-accent`, `fx-scan-accent-soft`, `glow-accent`, `glow-attention`, `interactive-hover-solid`, `line-connector`, `line-frame-muted`, `logo-fill`, `logo-ink`, `mask-connector`, `mask-control`, `mask-outline`, `mask-plate`, `mask-plate-selected`, `outline-weight`, `overlay-wash-header`, `plate-fill`, `plate-line`, `plate-weight`, `rule-connector`, `rule-connector-width`, `shadow-palette`, `shadow-window`, `size-field-prompt`, `slant-branch`, `slant-name`, `slant-plate`, `slant-row-tab`, `status-active-fill`, `status-active-line`, `surface-on-selected`, `text-on-brand-accent`, `text-on-hover-solid`, `text-on-status-active` | removed | #233: read by no rule since the three levels (docs/ui.md) |
| `command-card-fill-hover`, `section-fill-hover`, `tree-row-fill-hover`, `tree-session-fill-hover`, `tree-session-fill-hover-flat`, `tree-worktree-fill-hover` | `row-fill-hover` | #233: one row under the pointer |
| `cut-card`, `cut-menu-wide`, `cut-plate`, `cut-window`, `panel-cut` | `cut-panel` | #233: one cut per level: region, row, control |
| `cut-chip`, `cut-step` | `cut-row` | #233: one cut per level: region, row, control |
| `cut-mark` | `cut-control-small` | #233: one cut per level: region, row, control |
| `frame-bracket`, `frame-corner`, `frame-dash`, `panel-corner`, `panel-rule` | `panel-frame`, `panel-line` | #233: the region is the contour; it carries the one ornament |
| `interactive-checked` | `choice-fill`, `choice-ink`, `choice-line` | #233: the chosen segment of a joined choice |
| `interactive-selected`, `tree-fill-selected` | `row-fill-selected` | #233: one selected row for every list; only the chosen run is a plate |
| `panel-head-pad` | `panel-head-height` | #233: the head has a height, not a padding |
| `shadow-dropdown`, `shadow-menu-wide` | `shadow-menu` | #233: one shadow for every menu |
| `surface-card`, `surface-inset`, `surface-name-tab`, `surface-plate`, `surface-plate-firm` | `surface-plate-quiet` | #233: one quiet plate |
| `surface-field-translucent` | `surface-field` | #233: one field |
| `tree-repo-bracket`, `tree-repo-line`, `tree-row-line`, `tree-server-line` | `row-line` | #233: a row at rest has no frame of its own |
| `tree-server-fill`, `tree-worktree-fill` | `row-fill` | #233: a row at rest has no plate of its own |
| `tree-session-fill-selected` | `run-fill-selected` | #233: the plate of the chosen run |

New roles, each with Netrunner's existing value: `line-field` (fields and
selects: `line-default`'s value), `text-on-attention` (the NEW badge and the
warning triangle on `attention`), `interactive-hover-solid` +
`text-on-hover-solid` (Key Vault copy menu hover, was the selected role; its
`:focus-visible` now also draws the focus ring), `focus-field-attention`
(`.ask-own:focus`, was `chat-question`), `status-sync-summary` (the
"N DIFFER" summary badge, was the per-file `status-sync-there`).

Typography and geometry (§7, §5): 116 `letter-spacing`, 93 weights, 115 border
widths and 7 radii of `styles.css` / `ui.css` read `weight-*`, `tracking-*`,
`border-*` and `radius-*` ([theming.md › Type and geometry](theming.md#type-and-geometry)).
Left literal here (sizes and line heights became roles later, §15): `0` / `400` resets, the contours and markers
of chamfered constructions (#19), outline widths, `50%`.

Fields: `.palette-input`, `.addhost .hf input` and `.sec-table input` take the
shared `.ui-field` layer (`src/ui/ui.css`); `.prefs .add input` was dead (no
input there) and is gone.

Letter case stays with the lexicon; `case-display` is read where CSS already
transformed case (theming.md › Letter case).

## 13. TH-03 #19: geometry, decoration, motion

| Row | Now |
| --- | --- |
| §6 chamfers, 54 polygons of chamfers and slants | `shape` tokens (`cut-*`, `slant-*`); diagonal gradient stops and inner offsets scale with their cut (`calc(var(--cut-x) * stop / cut)`) |
| `.rp-ac` brackets, `.rp-dash`, `.term` corners | `frame-bracket`, `frame-dash`, `frame-corner` |
| §9 backdrops, sprite, dot grid | `backdrop-*`, `glyph-working`, `backdrop-pattern`; files named by the theme file |
| `--ui-quota-*` in `ui.css` | read `quota-*` and `slant-segment`; `--ui-quota-glow` ← `quota-glow` |
| `--ui-cut` 6 / 4 / 4 / 3px | `cut-control`, `cut-control-small`, `cut-mark` |
| §8 keyframes (glitch, breathe, pulse, scan, reveal) | motion policy block at the end of `styles.css` |
| E1 Glitch, E2 QuotaBar bursts and 5 s poll, E5 Reveal window, E6 badge pulse, E7 agents' entrance | `whileOn` / `effectOn` (theming.md › Effects and motion); the poll is gone |
| E8 chat message entrance, E9 working glyph, E10 hover sweeps, E11 status blinks | CSS gates (`reveal`, `glitch`, `scan`, `pulse`) |
| E12 xterm cursor blink | #20 (terminal adapter) |

Netrunner Dark computes the same styles: 0 pixel differences, and the only
computed-style change of the whole step was avoided (the OPEN REPOSITORY
stripe keeps `6px` by `calc(16px - var(--slant-tab))`).

## 13. Terminal and native shell (#20)

| Was | Now |
| --- | --- |
| xterm `ITheme` literals: background `#080406`, foreground `#cfe9ea`, cursor `#67E0E3`, cursorAccent `#120A10`, selectionBackground `#143A3C`, 16 ANSI colours | `term-background`, `term-foreground`, `term-cursor`, `term-cursor-accent`, `term-selection`, `term-black` … `term-bright-white`; Netrunner palette entries added for the three values it lacked (`frost-100` `#cfe9ea`, `teal-830` `#143A3C`, `mint-200` `#8FF5B8`) and `yellow-200` `#FFF6A8` |
| xterm `fontFamily` `"JetBrains Mono Variable", "Cascadia Mono", Consolas, monospace` | `term-font` (Netrunner: the same string; it keeps Consolas, which `font-mono` does not have, so it is its own role; the fixture points it at `font-mono`) |
| xterm `minimumContrastRatio` (default 1) | `term-min-contrast` (Netrunner 1) |
| dialogue tints (SGR truecolor) | `term-dialogue-user`, `term-dialogue-agent` |
| xterm.css `#000` / `#FFF` composition view | `term-composition-bg`, `term-composition-fg` (Netrunner: `#000000` / `#FFFFFF`, the same) |
| xterm.css `#000` viewport | `term-background` (xterm also sets it inline from `ITheme`) |
| `tauri.conf.json` `backgroundColor` | kept, = `surface-app` (test); run time: `setBackgroundColor` from `surface-app` |

Netrunner Dark is unchanged: the adapter's output equals the old literals
string for string (`terminal.test.ts`), 0 pixel differences in the terminal
and chat captures. How the terminal follows a switch, the server boundary and
the native limitations: [theming.md › Terminal](theming.md#terminal),
[Native window and first paint](theming.md#native-window-and-first-paint).

## 14. Acceptance (TH-07 #23)

| Row | Now |
| --- | --- |
| `.pin .path` on a selected row (`text-muted` on `tree-fill-selected`; found in the fixture's light QA capture: the path of the selected INPUT REQUIRED row was unreadable on its fill) | `text-on-selected-muted`, the ink of a row's secondary text on a selected fill; Netrunner Dark keeps `mauve-500`, the colour it had (0 pixel differences), and the pair is listed under the contrast threshold like the other Netrunner selection inks |
| `.car` on the active DECK view tab (`text-accent` on `accent-brand`; in the fixture's light mode a blue caret on a purple tab, 1.05:1) | `text-on-brand-accent`; Netrunner Dark keeps `cyan-400` |

## 15. Type and control roles (TH-08 #25)

Every literal size, line height and control metric of `styles.css` and `ui.css`
became the role in the middle column; its value there (left) is Netrunner's
now, from `DECK_TYPE` in `src/theme/shared.ts`. Roles with one value are apart
on purpose. Consumers are the rules that read the role (the first selector of
each, at most four). What stays literal, and why: `TYPE_ALLOWED` and `ALLOWED`
in `src/theme/hardcoded.test.ts`, [theming.md › Type and geometry](theming.md#type-and-geometry).

| Value | Role | Consumers |
| --- | --- | --- |
| 14px | `size-text` | `html`, `.palette`, `.archive`, `.arc-q` and 10 more |
| 13px | `size-text-small` | `.tool-io`, `.msg.sys`, `.slash-it .sd`, `.slash-hint .sd` and 11 more |
| 13.5px | `size-text-dense` | `.fold b`, `.tool-head b`, `.ask-own`, `.hraw` and 2 more |
| 16px | `size-message` | `.msg .bub`, `.chat-input textarea`, `.chat-hl` |
| 14.5px | `size-message-reading` | `.cm-opt`, `.ask-qt`, `.chat-field .ghost`, `.msg .bub` |
| 15px | `size-document` | `.hmd` |
| 14px | `size-heading` | `.plate`, `.tab`, `.rp-hd .nm`, `.wt-tab .nm` and 2 more |
| 15px | `size-heading-large` | `.bio .acc`, `.hk-n`, `.wiz-cmd`, `.prefs .phead h3` and 1 more |
| 16px | `size-title` | `.arc-empty`, `.hvh-t .nm`, `.bio .acc` |
| 14px | `size-name` | `.row.tab .nm`, `.row.pane .nm`, `.ss .nm`, `.slash-it .sn` and 3 more |
| 16px | `size-name-large` | `.row.repo .nm` |
| 15px | `size-name-medium` | `.row.space .nm` |
| 13px | `size-name-small` | `.rp-hd .cnt`, `.cm-opt .n`, `.hcat .wt-tab .nm`, `.ss.hf .nm` and 5 more |
| 12.5px | `size-label` | `.zone`, `.th`, `.keys`, `.menu` and 22 more |
| 12px | `size-label-small` | `.msg.sys .who`, `.compact-head`, `.dlgbox.newtab .cm-opt .hint`, `.dock-n` and 7 more |
| 11px | `size-label-tiny` | `.fold-stats span`, `.ask-tag`, `.vtab .car`, `.acc-where` and 1 more |
| 13px | `size-control` | `.ui-btn` |
| 11px | `size-control-compact` | `.ui-btn.ui-sm`, `.ui-key` |
| 12px | `size-badge` | `.bio .num`, `.ui-mark` |
| 10px | `size-badge-compact` | `.ui-mark.ui-sm` |
| 12.5px | `size-field` | `.asel`, `.sec-table input`, `.ui-field` |
| 15px | `size-field-large` | `.palette-input` |
| 17px | `size-field-prompt` | `.arc-q.wide` |
| 11.5px | `size-meta` | `.micro`, `.map .hd`, `.keys b`, `.menu-item .num` and 17 more |
| 11px | `size-meta-compact` | `.msg.user.pending .pend-fail`, `.msg .who .msg-edit`, `.chat-editing`, `.ask-held` and 36 more |
| 10.5px | `size-caption` | `.tag`, `.map .lg`, `.kind`, `.rv-tab` and 39 more |
| 10px | `size-caption-tiny` | `.tr-tg`, `.oc-peek`, `.oc-tag`, `.oc-more` and 3 more |
| 9px | `size-micro` | `.xterm .dlg-top:after`, `.ui-enso-n small`, `.ui-enso-w` |
| 12.5px | `size-code` | `.offline`, `.keys .right`, `.ss.as .ac-name.none`, `.compact-body` and 13 more |
| 12px | `size-code-small` | `.wt-cnt`, `.tr-btn.wt .tab`, `.tr-btn.repo .tab`, `.fold .sum` and 21 more |
| 14px | `size-code-large` | `.arc-q.clone-target` |
| 26px | `size-code-display` | `.gh-code` |
| 13px | `size-figure` | `.zone .pct`, `.clock`, `.pulse-strip`, `.wiz-cmd .sa` and 4 more |
| 14px | `size-figure-large` | `.cnt`, `.fold-stats span b`, `.ui-enso-n`, `.ui-q-pc` |
| 16px | `size-glyph` | `.car`, `.chat-attach`, `.chat-drop`, `.gear` and 1 more |
| 15px | `size-glyph-chrome` | `.win button`, `.hs-tri .ar` |
| 12.5px | `size-glyph-small` | `.row .add`, `.ss .add` |
| 14px | `size-glyph-remove` | `.chat-pending .x` |
| 13px | `size-glyph-remove-small` | `.fchip .x` |
| 1.05em | `size-md-heading` | `.mdtext h1` |
| .88em | `size-md-code` | `.mdtext code` |
| 1.5 | `leading-body` | `html`, `.hmd`, `.dc-a`, `.dc-a.mono` and 6 more |
| 1.4 | `leading-field` | `.ss.as .desc`, `.cm-opt`, `.ask-qt`, `.chat-field .ghost` and 5 more |
| 1.55 | `leading-message` | `.msg .bub` |
| 1.45 | `leading-message-dense` | `.msg .bub` |
| 1.5 | `leading-code` | `.compact-body`, `.chat-panel` |
| 1.45 | `leading-code-dense` | `.hraw`, `.addhost .herr`, `.ag-detail pre` |
| 1.55 | `leading-diff` | `.hs-diff` |
| 1.35 | `leading-dense` | `.ag-label`, `.ui-tip` |
| 1.6 | `leading-loose` | `.ct-text`, `.ct-wish`, `.hk-empty` |
| 29px | `control-height` | `.hs-mode button`, `.ui-btn`, `.ui-btn.ui-sq` |
| 21px | `control-height-compact` | `.ui-btn.ui-sm`, `.ui-btn.ui-sq.ui-sm` |
| 13px | `control-pad` | `.ui-btn` |
| 8px | `control-pad-compact` | `.ui-btn.ui-sm` |
| 8px | `control-gap` | `.ui-btn` |
| 6px | `control-gap-compact` | `.ui-btn.ui-sm` |
| 21px | `mark-height` | `.ui-mark` |
| 16px | `mark-height-compact` | `.ui-mark.ui-sm` |
| 8px | `mark-pad` | `.ui-mark` |
| 5px | `mark-pad-compact` | `.ui-mark.ui-sm` |
| 8px | `mark-gap` | `.ui-mark` |
| 5px | `mark-gap-compact` | `.ui-mark.ui-sm` |
