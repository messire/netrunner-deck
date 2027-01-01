# Shared controls

One implementation per role. Areas: `Region` / `RegionHead`, `Row`, the table and
toolbar classes. Controls: `Button` / `IconButton`, `Tag` / `Badge`,
`Switch`, `ChoiceGroup`, `Option`, `MenuRow`, `InlineEdit`. Signs and scales: `Icon`, `StateIcon`, `FoldIcon`, `Scale`, `QuotaBar`, `ShareBar`,
`TaskProgress`. Frames: `Dialog`,
`ActionCard` / `CardActions`, `Notice`, `ServerSection`, `NodeSection`. Behaviour without a
look: `createArmed` (with its `confirm` button props), the dialog key rules, `focusSoon`,
`cursorAfter` / `digitPick` / `choiceAfter`, `listenOutsidePress`. Components: `src/ui/`. Look: `src/ui/ui.css`. The registry at the end
lists every family found, where it is used and what stayed apart.

## Three levels

Since #233 a screen is built of three levels, whatever the theme:

1. **`Region`**: a large area. One contour, one ornament, a title on its ledge. Never a region in a region.
2. **Row** (`Row`, `.ui-row`, `.ui-tr`, `MenuRow`, `Option`): what is pointed at and chosen. No frame
   at rest; selected, a weak fill and an edge at its left. Only the run on screen is a whole plate.
3. **Nested data**: a divider (`line-divider`) and an indent. Never a box in a box.

What a selection's colour says: cyan / blue / cinnabar chosen inside a panel (`row-*`, `choice-*`), red
plate the run on screen (`run-fill-selected`), yellow the current tab (`tab-current-fill`), red the
active section (`view-current-fill`). The tokens per theme: [theming.md › The three levels](theming.md#the-three-levels).

Sizes as the browser draws them (1440 × 900, 100 %); px, height unless said:

| What | Netrunner | Classic | Zen | Before #233 |
| --- | --- | --- | --- | --- |
| title bar; a section's tab, text | 38; 12 | 38; 12 | 38; 12 | 44; 13 |
| tab strip; its text | 30; 13 | 30; 13 | 30; 13 | 36; 14 |
| key bar; its text | 26; 12 | 26; 12 | 26; 12 | 34; 12 |
| region head; title | 28; 14 | 28; 12 | 28; 15 | 31; 14 (Zen 16) |
| button; text; side padding | 26; 12; 10 | 26; 12; 10 | 26; 12; 10 | 29; 12.5; 13 |
| compact button; text; side padding | 22; 11; 7 | 22; 11; 7 | 22; 11; 7 | 21; 11; 8 |
| icon button, compact; its hit area | 22; 24 | 22; 24 | 22; 24 | 21; 21 |
| tree row; gap; name | 28; 2; 13 | 28; 2; 13 | 28; 2; 13.5 | 30; 5; 14 (Zen 14.5) |
| table row; text | 28; 12.5 | 28; 12.5 | 28; 12.5 | 51; 12.5 |
| menu row; text | 26; 13 | 26; 13 | 26; 13 | 30.8; 13 |
| padding of a region, sides; of a row, left | 6; 10 | 6; 10 | 10; 10 | 8; 14 |
| chat text, line height | 14.5, 22.475 | 14.5, 22.475 | 14.5, 23.2 | the same |

Rows seen at 1440 × 900 on the same data, before → now: RUNS 16 → 22, LOADOUT 10 → 16
(since #240, `?loadout=many`: whole files 14 → 23, areas 1 → 21).

## The contour

One shape for everything that has an edge (`ui.css`, its first rule): a 1px line and one 45° cut at the
lower right, on a `::before` under the content, so a focus ring and a shadow are never clipped. Three
variables draw it: `--ui-line`, `--ui-fill`, `--ui-cut` (0 in a theme without cuts). A part sets them from
its tokens; a screen never sets them, whatever the state: it gives the part a tone
(`acceptance.test.ts` fails on `--ui-*` in any other stylesheet).

States are classes or ARIA on the part: `:hover`, `:active`, `:focus-visible`, `.sel` / `aria-selected`,
`aria-pressed`, `:disabled` / `aria-disabled`, and a row's tone. None changes a size. What is on
(`aria-pressed`) stays in `choice-*` under the pointer too, a step deeper: the click shows at once. The keyboard's ring is `focus-ring`, 3:1 on
what it lies on: round a control and a `<select>`, inside a row, where the coloured edge steps in to leave it
whole; a field that is typed in has its contour in `focus-field`.

## Region, RegionHead

`Region` is a `<section>`: the contour, the head, the body. `RegionHead` is the head alone, where the
frame is the screen's own element (the sidebar's panels: class `ui-region` on it).

| Prop | Values | Use |
| --- | --- | --- |
| `title` | text or elements | on the ledge, cut with an ellipsis |
| `meta` | elements | small mono at the right; gives way before the title does |
| `actions` | elements | compact buttons at the right; a press on them does not fold |
| `open`, `onFold` | boolean, `() => void` | with `onFold` the whole head folds, the title is the button (`aria-expanded`); the state is the caller's; folded, only the head is drawn |
| `seal` | `runs`, `identities`, `map` | the seal a theme may draw after the title (Zen) |
| `hint`, `class`; `label` (`Region`) | string | tooltip; placement only; the section's accessible name |

A screen's own title, outside a region: `RegionTitle`. Its words lie on the whole part of the ledge
(`panel-title-mask`); where a stroke lifts is a part of its own after them (`panel-title-tail`,
`panel-title-tail-mask`) and gives way before a letter is cut. A head without `seal` draws none.

## Row

One native button: `mark`, `name`, `meta`, `selected`, `tone` (`attention`, `success`, `error`: the
edge's colour, the words beside it say why), `run` (selected, it is the plate), and any button attribute. A row that holds
buttons of its own is an element with the class `ui-row`, `sel` when selected, `is-attention` /
`is-success` / `is-error` / `is-run`, `is-own` (it belongs to the chat on screen: its contour), `is-bare`
(no fill at rest: + OPEN REPOSITORY); its parts may take `ui-row-n` (the name) and `ui-row-m` (the meta). `.ui-row` is at
least `row-tree` high and grows with a text of several lines.

## The sidebar: runs, the matrix, identities

`Sidebar.tsx`, `Orchestrators.tsx`, `Bookmarks.tsx`, `Cells.tsx` (#236).

- **Levels** are told by the indent and by one hue for a heading: server, repository, worktree. A run is plain text. The chosen run is the plate; its state stands beside the plate, never on it.
- **Beside a name** stands one state, the first that is true of: input required, failed, working, waiting. What else is known (agent, context, folder, owner, primary checkout, git) is in the tip.
  Counts stand at the right, in the order count, `+`, fold.
- **The name is a button** (`.rn`): Tab reaches it, Enter opens, the menu key opens the row's menu, the focus opens the tip. The ring is the row's. One tip serves the sidebar (`createRunTip`); `spoken()`
  gives the same facts as the control's name.
- **`AddButton`** is the `+` of a head: a run in a worktree, a worktree in a repository, a repository on a server, a MAIN. Always shown. A create button with words stays where there is no such head.
- **`CellGrid`** is the matrix of one MAIN and the map of all tabs: one stop for Tab, arrows, Home and End between cells. From 49 cells on they stand close, without frames and still; seven lines at most (nine of the close ones), then it
  scrolls. `Legend` counts each state that occurs, what asks for the user first, and filters the matrix.
- **IDENTITIES** stands in the order of AUTO-SWITCH → ORDER of the node shown (#254), the switched-off ones too; the number is the place, actions use the identity's own. `accountStore.ts` keeps the settings of each node for
  the panel and for DECK CONFIG: read when the node is shown or back and with the round that is there anyway. What cannot be read leaves the last confirmed order.
- A limit without a figure says NO DATA over a broken line, never 0 or a full bar.

## ARCHIVES: the levels

`ArchiveView.tsx`, `archives.css` (#262). Group, repository, worktree, run.

- Each level is an `.arc-node` in the `.arc-kids` of what holds it and stands 16px (`--arc-step`) further in. Only the left end of a row moves: RUNS, LAST ACTIVE, STATUS and ACTIONS have fixed widths
  counted from the right, so they are common to all levels. ID, NAME and DESCRIPTION start at the runs' level, and so do their heads.
- Before a name is one place (`--arc-slot`): the arrow of what unfolds, a small mark for a run. The guide starts under it and ends at the last child, with the theme's cut (`cut-row`) in the elbow.
- A level also has its own outline where the theme has cards (`card-*`): the group's line with hatching, the repository's card, the worktree's slanted tab, the bare row of a run. Classic and Zen tell it by the indent, the guides and the type.
- Nothing among the actions folds a row. Name and path cut short are in the tip, the arrow's too. The yellow of a repository is its own: the name of a run is plain text.

## The title bar, the tab strip, the key bar

`TitleBar.tsx`, `TabBar.tsx`, `KeyBar.tsx` (#235, #216). Room in the title bar goes in this order, whatever the lexicon, a node's name or the window:

1. the window's buttons and `--title-grip` of bare bar to drag by, then the gear;
2. the sections. First their notes go (the scope, the counts), then the last sections, into the menu behind `+2 ▾` (`menuKeys.ts`, as the
   node menu). The active section never leaves. `titleFit.ts` decides from sizes one `ResizeObserver` reports; what is out keeps its size outside the flow, so an answer never changes the next question;
3. `.title-info`: the clock, the pulse, the link, the sign. They wrap onto a line that is not shown, the last first: CSS alone.

What is no control in the bar has `data-tauri-drag-region` itself: Tauri looks at the element pressed, not at its parents.

The tab strip scrolls by itself (wheel, arrows, the shown session's tab always in view). Where more tabs are hidden it fades and has an arrow.
A name is cut at 236px. Only when the whole tabs do not fit together (`tight`) is it cut sooner, and the agent's word, readable or gone, goes first; the run on screen gives way last. The title has all of it. The key bar names only keys that do something now: F2 while somebody waits, the right click on the deck.
`dock-current-fill` and `dock-current-ink` are the open tool of the right strip.

## Table, toolbar

- On a `<table class="ui-table">`, or on grid lines `<div class="ui-tr">` whose columns are the screen's
  (`grid-template-columns`). `is-head` the head, `is-num` a figure (right, tabular; on the head too), `sel`,
  `is-total` the last line. `aria-sort` on a head's cell marks the sorted column.
- `.ui-bar`: a line of controls that wraps; what follows an element `.sp` goes to the right; `.ui-bar-k` is
  a small label in it.

## UPLINK: a pull and its commits

A pull is one line with its commits under it; the line folds them. The button is the arrow and the repository's name (`aria-expanded`),
a click elsewhere on the line does the same, forgetting it does not. What is folded is kept per node and pull (`src/uplinkFold.ts`), so two pulls
of one branch fold apart. A search opens what it found and has folds of its own, gone with it. FOLD ALL and UNFOLD ALL take the pulls on screen:
what the filter leaves, without the folded nodes. Test: `uplink-fold`.

## Popups

`.ui-pop` is the frame of every menu, list and tip (the contour, `line-accent`, `shadow-menu`); the screen
places it (`position`, width). `is-scroll` where the list itself scrolls: a real border, no cut. `.ui-pop-t`
is its small title. `MenuRow` and `Option` are rows in it.

One rule for the contour of what opens over the page: a popup that is used and goes away (menus, lists,
the palette, the settings, a tip) has the contour of interaction, `line-accent`; a dialog, which asks for an
answer, has the theme's own, `dialog-frame` with its band; a popup that waits for one (`is-ask`, the calendar of TELEMETRY) has the theme's frame, `line-frame-hover`. No screen colours either.

## LOADOUT: an area and its files

`HarnessView` has the areas at the left (PERSONAL first, then the repositories in their groups, a row each) and beside them the files of the
chosen one (`Equipment.tsx`, #260): one heading (`.eq-plate`), under it a `RegionHead` that folds for each kind, under that a line for each file.
Both headings stay over the files while these scroll. A search or a tag puts every area that matches there, its heading one line.

A line gives the room to the name; what the file is stands in what is left, the date and the size at the right. By the list's own width
(`@container lo-board`) first the tags give way (under 1340px), then the description (800), then the date (560); `createFileTip` and the open file have
everything whole. Until a file is chosen the list has all the room. It opens at the right, over a divider, and goes by its ×, Esc or, under 1200px
of the screen's width, where it stands in the list's place, the way back: to the same row, scroll and filters. Arrows go along headings and
files, right into the open file.

`TagFilter` is the filter of tags: a button with their number, a popup with a field and a `Tag` with its count for each; `ChosenTags` keeps what is on over the
list. Any of the chosen is enough (`matchHarness`). `.lo-hd` is the heading of a group of areas, and of a kind in LOADOUT SYNC. Much data, long names,
empty and lost nodes: `?loadout=many|full|long|empty|none|down|secrets` (`src/standin-loadout.ts`).

A repository is put into a group by dragging it onto one or from the list on its plate; both end in `moveRepo()`. Groups hold names, not
checkouts: a repository of the same name on two nodes is moved on both. What is not stored is taken back and told in the head.

SYNC names its two sides HERE and THERE and tells their machines apart by `tellApart()` (#250): what both names begin with is cut first,
equal names get the server's id. Where there is no room for both parts (a row's action, TAKE) stands `briefName()`; the lists, the summary,
the question and the accessible names have the whole. Stand-in: `?xfer=1&names=long|equal`.

### LOADOUT: what is hidden in a file

What LOADOUT draws of a file goes through `hideInFile()` (`src/harness-mask.ts`, #251) first: the preview, the difference in SYNC
(a line that differs in a secret alone still counts as different), descriptions in the list, in tips and in the search. The page never
holds the text as it was read, so a copy from the preview has no secret either. Files, CLASSIFY, COPY TO, MOVE TO and SYNC work on
the text itself.

Hidden, in JSON (strict, with comments, or cut short), YAML and front matter, TOML, INI, `.env`, scripts, and the code blocks and the
prose of Markdown: every value of `env`, `environment`, `headers`, `http_headers` and of an `.env` file; the value of a name that says
it is a secret (`token`, `secret`, `password`, `credential`, `authorization`, `cookie`, `api_key`, `private_key`, `…_pat`, `…_key` and so on),
also as an assignment, a header, a flag with its argument, a key of a URL's query; the login in a URL and after `-u`; `Bearer …` and
`Basic …`; a private key in PEM; tokens of a known form (`sk-`, `ghp_`, `glpat-`, `xox…`, `AKIA…`, JWT). A reference (`${NAME}`,
`$NAME`, `<your token>`) and a limit (`max_tokens: 4096`) stay.

Not hidden, and nothing here says that a file is clean: a secret under a name that does not say so, outside those blocks; one told in a
sentence of prose or in a table; one that a script builds or encodes; names of files and the values that a program reads elsewhere. The other
screens (terminal, chat, role and lesson texts, QUICKHACKS' tips) do not pass through it. A name that only sounds like a secret loses its value.

## The kit's page

`npm run dev`, then `/?kit`: every part in every state, long Russian and English labels, regions, rows, a
table, notices, a menu; `?kit=icons` every icon and the scales, `?kit=dialog` the dialog's frame. The development build only (`src/index.tsx`
imports `src/kit/` behind `import.meta.env.DEV`). A state is forced by `data-force="hover"`, `"focus"` or
`"active"`, a second selector on the very rule of the state. Pictures of it:
`scripts/visual/capture.mjs --scenarios scripts/visual/scenarios-kit.mjs`. A part that is new or changed is
looked at there in all five looks first.

## The rule

- A screen decides **where** a control stands: position, width, gaps. The `class`
  prop is for that only. It never sets colour, shape, font or hover.
- Pick the variant by what the action does, not by how it should look there.
- Something is missing? Add a variant, tone or size to `src/ui/` and to this page,
  and only when a second place needs it. Do not override from a screen.
- Props say what a thing is or does (`kind`, `tone`, `variant`, `size`, `state`), never
  which screen it is on, and never a colour or a class that changes the look.
- A frame shares the shell, not the work: a dialog's choice, a card's sign-in flow, a
  service's rules stay in the screen that owns them.
- `src/ui/ui.test.ts` fails when a screen restyles `.ui-*` or an old family returns:
  its own veil / dialog box / heading / footer, a local `PromptBox`, a hand-made
  switch, notice, server header, card frame, option row, menu row, progress bar, node
  fold, a timer that focuses or disarms, a blur handler that disarms by hand, or a
  `keydown` / `keyup` / `mousedown` / `pointerdown` listener of its own. The scans read
  every class expression (`class="…"`, `class={…}`, `classList`, `el.classList.add(…)`)
  and every `addEventListener` / `on…=` form, and each scan is first shown to fire on
  planted samples. Allowed listeners, by count: App (global shortcuts), ChatView (the
  image zoom), TerminalView (a press inside xterm stays there).
- `scripts/visual/behaviour.mjs --url http://localhost:PORT` opens real dialogs in the
  browser stand-in and checks Esc, one Enter = one action, busy, backdrop click / press,
  initial focus, the window's keydown listener count after closing, IME keys and the
  armed confirm's blur (exit 1 on a failure). The unit tests have no DOM.

## Tokens

The controls read the theme's semantic tokens ([theming.md](theming.md#token-catalogue)),
never a colour. `ui.css` names the few it uses everywhere:

| Variable | Reads | Use |
| --- | --- | --- |
| `--ui-surface` | `surface-control` | button fill at rest |
| `--ui-ink` | `text-on-solid` | text on a filled control |
| `--ui-focus` | `focus-ring` | keyboard focus ring |
| `--ui-danger-text` | `text-danger-control` | text of a danger button or badge |
| `--ui-mark-surface`, `--ui-mark-line`, `--ui-mark-count` | `tag-fill`, `tag-line`, `tag-count` | tag and badge: fill, contour, count |
| `--ui-field-surface`, `--ui-field-line`, `--ui-field-ink` | `surface-field`, `line-field`, `text-default` | a text field: fill, contour, ink (a `<select>` is written in `text-accent`) |
| `--ui-field-focus`, `--ui-field-invalid`, `--ui-field-invalid-ink` | `focus-field`, `invalid`, `text-danger` | a field's focus and invalid contour, an unsavable value's ink |

Variants read their hue from a role: `primary` and `secondary` `accent-primary`
(secondary rests on `line-quiet` with `text-accent`), `danger` `danger`, `caution`
`accent-highlight` (rests as quiet as `quiet`; for an action that ends something that can be
brought back, such as CLOSE RUN on a report),
`success` `success`; tag tones `info`, `success`, `warning`, `danger`. Hover, pressed and armed fills are
`color-mix()` of the control's colour towards `interactive-hover-mix` (hover, the
quiet button's text, a solid badge's edge) or `interactive-press-mix` (pressed):
white and near-black in Netrunner, both dark in a light variant. Text on a filled
control is `text-on-solid` (`--ui-ink`). A Tag or Badge given a `color` takes a token
(`var(--status-sync-there)`), never a literal. The type is `font-display` and
`font-mono` with the weight and tracking roles (`weight-control`,
`tracking-control`, `tracking-meta`); the controls set `text-transform:none` and do
not read `case-display`: a label is shown as the lexicon writes it (upper case in
Netrunner; see [theming.md › Letter case](theming.md#letter-case)). Contours are
`border-hairline`. The quota bar's glitch hues are `fx-*` tokens.
`src/theme/hardcoded.test.ts` fails on a literal colour, a `var()` fallback or an
old short name (`--cy`, `--fh`, …) here as anywhere in `src/`.

Shape: [the contour](#the-contour), one cut at the lower right.

## Field

`.ui-field` on an `<input>`, a `<select>` or a `<textarea>`: fill, contour, ink, mono type, focus contour, and two
invalid states: `aria-invalid="true"` marks the contour; the class `invalid` also
inks a value that cannot be saved (a bad key). A screen sets only the size: width,
padding, `font-size`, margins. Used by the palette filter, the add-node fields and the
Key Vault table. `.arc-q` beside it is the variant words are typed in
(search, notes: text type), `.wide` the one field of a dialog, 30px high; `.asel` only places a `<select>`.
Apart, on purpose (they look different): the answer fields in cards `.ask-own`, and the inline
rename `.ren` (always shows the focus contour); they read `line-field` and the focus
roles too.

`field-rule` is the line a field is written on: Zen paints a stroke of ink along its lower edge, the other families none.

## Button, IconButton

| Variant | For |
| --- | --- |
| `primary` | the main action of a dialog or card |
| `secondary` (default) | any other action |
| `quiet` | closing, clearing, a toggle that is off |
| `danger` | deleting, removing, stopping for good |
| `success` | restoring |
| `caution` | ending something that can be brought back |

- `normal` is 26px high; `compact` (22px) is for dense rows; its hit area is 24px at least.
- A toggle is `aria-pressed`: it takes the look of a chosen segment.
- The label, the key and its frame stand on one middle, that of the capitals (`text-box: trim-both cap alphabetic`), whatever the fonts: never nudge one of them.
- `icon` puts a glyph before the label; in a narrow place the label ends in an ellipsis, the glyph stays.
- `confirm` + `armed`: the second step of a destructive action. The width stays.
- `IconButton` is square and needs `label`, its accessible name; its child is an `Icon`.
  `action.close` is `quiet`; `action.remove` is `danger`.
- Both are native buttons: events, `title`, `type`, `aria-*` pass through.

## KeyButton

A button that names its keyboard twin: a key cap and the action beside it,
`[ENTER] SEND` beside the chat input (#38).

- `keyName` (the cap), `label` (the action, also the accessible name), `shortcut`
  (`aria-keyshortcuts`). Cap and label are one click area and one focus ring.
- The click and the key must run the same handler with the same `disabled` rule.
- The look is the `key` token group (docs/theming.md › Key button): Netrunner draws
  a thin accent contour with the control's cuts and a solid accent cap, Zen a brushed
  rim and the cap as an oblong vermilion hanko.

## ChoiceGroup

One value out of a few, all shown at once: a setting that takes effect at once (DECK CONFIG ›
OPTICS). Joined segments in one contour (`.ui-seg`) in a `role=radiogroup`; each
button is `role=radio` with `aria-checked`. Tabs and sorts that are no radio group put their plain
buttons into an element `ui-seg` (`ui-sm` compact) and mark the chosen one `on`, `aria-selected` or
`aria-pressed`.

| Prop | Values | Use |
| --- | --- | --- |
| `label` | string | the group's accessible name (the row's visible label, from the lexicon) |
| `items` | `{ id, label, glyph?, disabled?, reason?, title? }[]` | in order; `id` is stable; `glyph` is drawn instead of the label, which stays the accessible name and the title |
| `value` | an id, or one that matches no item | the stored value: it may be disabled, or not listed |
| `onChange(id)` | | called once per pick, never for the value it already has or a disabled item |
| `size` | `normal` (default), `compact` | |

- Keys (ARIA radio group): one tab stop, the checked choice (else the first available);
  ←/↑ and →/↓ move to the previous / next available choice and pick it, wrapping; Home and End
  go to the ends; Space and Enter pick the focused one (native button). Disabled choices are
  passed by. A key with Ctrl, Alt or Meta is left alone. The rule is `choiceAfter` in `list.ts`
  (tested in `list.test.ts`).
- Disabled is `aria-disabled`, not `disabled`: the choice keeps its `title` (`reason`) and can
  hold the tab stop when it is the checked one, so a screen reader hears why it is not shown.
- The buttons are keyed by `id`: a new label (a lexicon switch) or state (a theme switch)
  updates them in place and the focused one keeps the focus.
- Look (`ui.css`): checked is a fill and a 2px line under it (`choice-*`); disabled is `opacity-disabled` at rest colours; a checked one that cannot be
  shown stays marked, dimmed. Focus ring: `focus-ring`, inside the segment, so a neighbour never covers it.
- Not for actions (that is `Button`), not for on/off (that is `Switch`), not for a filter that
  can be on or off together with others (that is `Tag` with `selected`).

## Tag, Badge

- `Tag` classifies. With `onClick` it is a button, and `selected` marks a filter that
  is on; without it, plain text. `count` is optional.
- `Badge` is a passive sign: `neutral`, `info`, `success`, `warning`, `danger`.
  `compact` is for headings and rows.
- `color` keeps the colour a domain table gives its state (session and sync states).
- The data's letter case is not changed, and a long name is cut with an ellipsis.

## Icon, StateIcon

`Icon` (`src/ui/Icon.tsx`) draws a pictogram by what it means. The keys and the common outlines are
in `src/theme/icons.ts`, on a grid of 16; `size` is 16, 20 or 24. Screens are outlines, actions are
plain silhouettes, states are closed shapes. A family gives its own hand through `ThemeFamily.icons`
([theming.md](theming.md#icons)); a screen never asks which one. An icon takes the text's colour and is
`aria-hidden`: the control has the name, a state has its word beside it or in the `title`.

`StateIcon` is the one sign of what is known of a run, a bot, a task, a link or a finding; `pulse` when
it waits for the user, `past` when it is over or no longer seen. `RUN_STATE`, `BOT_STATE` and
`TASK_STATE` (`src/ui/states.ts`) say which sign a known state has. A state the data do not know is
`unknown`, never a guess. `FoldIcon` is the one fold arrow; `Outcome` is the line that says what an
action came to.

`RunMark` is the same sign for a **run**, wherever one is shown: the matrices and their legends, both modes of RUNS, tabs, bookmarks, chats.
A family may draw these apart (`IconArt.runs`): Netrunner's are squares with the lower right corner cut at 45°, 1px lines – filled: executing,
empty: standby, a square inside: recent, `!`, `×` (#257). Where it draws none the sign is `state.*`. `--cell-ring` and `--cell-ring-cut` fit the
frame of the chosen cell to the silhouette.

From a worker to its MAIN: `BackToMain` (`↩ MAIN` in the head of the chat and of the terminal, #258) asks `controllerOf` (`src/orchestra.ts`) for the
nearest MAIN over the run and selects it. It keeps its word at every width, is absent on a MAIN and on a run of its own, and is `aria-disabled` with
the reason while that MAIN is closed. In ORCHESTRATORS the name with the chat's sign opens the chat, the arrow folds the group.

| Key | Means | Was |
| --- | --- | --- |
| `state.running` | works now: a triangle | `◆`, filled `.ss-st`, `.oc-mk.w`, `▶` |
| `state.input` | waits for a decision: a diamond with `!` | `▲`, `◈`, `.ss-st.b`, blinking box |
| `state.paused` | two bars | `❚❚` |
| `state.failed` | a cross | `✕`, `.ss-st.f` |
| `state.done` | a check | `✓` |
| `state.idle` | standby: a hollow ring | `◇`, hollow `.ss-st` |
| `state.recent` | finished, not looked at yet | the cyan box of the session map |
| `state.shell` | a terminal without an agent | the grey box |
| `state.queued` | waits for its turn or for an answer | `◌`, `.dot.wait` |
| `state.stopped` | stopped by someone | `■`, `○` |
| `state.warning` | look at it | `⚠`, `.warn-tri` |
| `state.linked`, `state.lost` | a server answers; its link is broken | `.dot`, `◇ OFFLINE` |
| `state.unknown` | not known | dashed box, `?` |
| `choice.on`, `choice.off` | a mark of a choice | `■`, `□`, `●` |
| `nav.fold`, `nav.filter` | fold, filter | `▸`, `▾`, `.arr` |
| `nav.deck`, `nav.loadout`, `nav.uplink`, `nav.archive`, `nav.telemetry` | the screens | `.vseal` |
| `nav.settings`, `nav.search`, `nav.quickhacks`, `nav.constructs`, `nav.tasks`, `nav.daemons`, `nav.bookmark` | the other places | `⚙`, `⌕`, `⚡`, dock drawings, `★` |
| `nav.nodes`, `nav.identities`, `nav.providers`, `nav.models`, `nav.consumers`, `nav.sources` | what TELEMETRY groups by | words alone |
| `nav.folder`, `nav.branch`, `nav.file` | a main worktree, a worktree of a branch, a file | diamond, `⎇`, `▤` |
| `bot.interval`, `bot.cron`, `bot.live`, `bot.event`, `bot.chat` | what sets a bot to work: a period, a calendar, a line it listens to, an event, a chat that wakes itself | words alone |
| `action.close`, `action.remove` | close, take away | `✕`, `×` |
| `action.add`, `action.less` | add, less | `+`, `−` |
| `action.refresh`, `action.play`, `action.edit`, `action.reply`, `action.copy`, `action.check` | do that | `↻`, `▶`, `✎`, `↩`, `⧉`, `✓` |
| `action.maximize` | the window over the whole screen | `▢` |
| `action.pin`, `action.hide`, `action.more`, `action.mode`, `action.bookmarked` | pin, hide a panel, more, permission mode, is a bookmark | pin drawing, `▶`, `⋯`, `⏵⏵`, `★` |
| `action.up`, `action.down`, `action.left`, `action.right`, `action.swap` | there | `↑`, `↓`, `←`, `→`, `⇄` |
| `action.show`, `action.conceal`, `action.enter` | show or hide a secret, the key Enter | `◉`, `◎`, `↵` |

Signs that say nothing (`▞` before a title) are dropped, not redrawn. A server's link is `LINK_STATE` of
its `dotOf`. On a filled plate (the tab on screen) a state is an `Icon` in the plate's ink.

## Scale

`Scale` is how much of a whole, in whole segments: QuotaBar's arithmetic (`src/ui/quota.ts`) and
geometry without its tiers and effects. As many segments as the width holds; 0 lights none and 100 all,
any other figure lights at least one and leaves at least one dark. `pct` `null` is no data: a thin
broken line, not an empty scale. It is `aria-hidden`; the exact figure stands beside it. One
ResizeObserver serves all of them. `ShareBar` is a Scale with its figure, `TaskProgress` a `compact` one
with the phase of a job (`percent` `null`: the job does not say). A chart over time is not a scale.

## Where they are used

Archives, Loadout (catalogue and sync), Uplink, all Deck Config sections, the run
tree's marks, QuickHacks' buttons, the chat header (permission mode and model too), question, sign-in and transfer
cards, and the new run / repository / worktree / node dialogs.

Left as they are, on purpose:

- the composer and its buttons, fields, opened menus;
- tabs: section tabs, terminal tabs;
- the title bar, window buttons and gear;
- the tree's `+`; the Daemons panel's tabs;
- plain words that only look like marks: kinds in waiting rows, question headers,
  account plan, the chat's `summary`.

## COMMS (#237)

- **A message** is neutral paper with its speaker's edge: the agent's at the left (`entity-agent`), the user's at the right
  (`entity-user`). The name and the task's title stand over the words, the time is quiet. Green is never an author: it is
  the check of a finished turn, step or report. A report that failed has a red edge, one that waits an amber paper and its
  actions in view; elsewhere the actions lie over the lower edge under the pointer or the focus and take no room.
- **A step** is a `.ui-row` button (`aria-expanded`): what kind of tool, its name, its argument; at the right how long it took
  (`ToolCall.end`), what came of it (`StateIcon`) and when. A folded group keeps in view the step that runs, or the failure it
  ended on. A failure says its first words while folded. All of it comes from the transcript's own fields (`result`, `isError`).
- **The head** is one line at any width: the folder gives way first, then words that an icon can stand for (`.ch-word`; the
  name stays in `aria-label`), then the title.
- **Over the input**, `.chat-state`: what the run does, for how long, whom the next message goes to, the keys. It has one
  height in every state, so the log never moves.
- To look at it: `?chat=talk`, `feed`, `hold`, `question`, `plan`, `work` (src/standin-chat.ts), `scripts/visual/scenarios-chat.mjs`; what
  it does: `chat-steps`, `chat-head-*`, `reply-*`, `late-*` in `behaviour.mjs`.

## The bots' panel (#121)

`Constructs.tsx` has three views under one `ChoiceGroup`: the list, the decisions with their number, the archive (only when a node's `features` name `life`).

| Part | File |
| --- | --- |
| cards, menus, the boxes over the window | `Constructs.tsx` |
| the list of decisions, one opened | `BotDecisions.tsx`; what is asked, in which order, whether it may be answered: `decisions.ts` |
| details: about, tasks, records, history | `BotDetails.tsx` |
| archive, one ended bot, the update report | `BotArchive.tsx` |
| what a node says, sending an answer | `constructStore.ts`; types and pure rules: `constructs.ts` |

A card is two lines: state, name and node, its main button and menu; under them one quiet line (its period and last run, or why it failed or what it asks, first).
What is known besides unfolds under it, the rest is in its details. Groups stand as `GROUPS` has them, FAILED first.

Rules for whoever changes it:

- **A card is one element for its bot's whole life.** Groups' heads and cards are one flat list (`rows`): a new state moves the card, and the focus is given back to the same
  button (to the group's head when that is folded). A busy button is `aria-disabled`, not `disabled`, which would drop the focus. Test: `bot-focus`.
- The dock's region is `is-bare`: its paper (`.dock-rest` in `src/styles/dock.css`) lies under what there is to read and ends with it, so the panel's picture shows below.
- **A command is for what the user saw.** A menu or box keeps an `Aim` (`aimAt`: node, bot, version, period) or a `snapshot` of the question, never a row of a `kept`
  list: such a row is changed in place. Before a command goes out, `strayed` or `blockOf` compares it with the list; what changed is said and nothing is sent (#106).
- `kept(list, key)` needs a key that every item has. The types check it: rows without one are matched by place and turn into their neighbours.
- **Decisions are answered one at a time.** There is no "allow all". A row opens the box; the box starts at the exact call, not on a button; words written there
  lock ALLOW ONCE. A second click of a double click does nothing.
- More rights, unknown writes and a chat's question stand in the same list under their own name and lead to where they are settled. What waits for others is folded apart.
- A node without contact: its bots are UNKNOWN, its questions stand under NO CONTACT, are not counted and cannot be answered.
- A node does what its `features` name (`does`). Nothing else is offered there; an older server looks as before.
- The strip shows how many bots failed (`!1`) and how many decisions wait (`?5`), each with words for screen readers.
- A new decision raises one alert; several that came together raise one with their number, and none while the panel is in view (`news`). What was there when a node was
  first heard is not told.

To look at it: `?constructs=life` and the other kinds in `src/standin-life.ts`; every scene: `scripts/visual/scenarios-life.mjs`; what it does: `decision-*` and `bot-menu` in
`scripts/visual/behaviour.mjs`.

## QuotaBar

One usage bar of a 5h / 7d window: label, segmented bar, figure and, optionally,
the time to reset. `compact` is the folded block's small bar (label and figure
above, square segments below, effects scaled down); `none` is the word for a figure there is not; the default is the card row
(leaning segments). Pass `muted` for an identity that is not the active one.

- The number of segments follows the bar's own width (ResizeObserver):
  `floor((width + gap) / (seg + gap))`; what is left over is shared by them.
  `src/ui/quota.ts` holds the arithmetic, `src/ui/quota.test.ts` its tests.
- A segment is lit or dark, whole, in every frame: the fill is the nearest whole
  number of segments for the figure, and it moves one segment at a time, each
  switching at once. 0 % lights none, 100 % all; any other figure lights at least
  one and leaves at least one dark. `pct: null` (no figure) is drawn dim, not as 0 %.
- Glow, scan and glitch end at a segment edge; the glitch cuts and moves whole
  segments only.
- A width change is not a new figure: segments come and go without the fill sweep,
  and a burst under way goes on.
- The geometry is the theme's. When a theme is applied the bar reads its tokens
  again (`onThemeApplied`), because they can change while the width does not (the
  ResizeObserver would not fire). That re-measure is handled like a resize: the
  count and the lit segments are recounted for the same figure at once, with no
  fill sweep and no reset of the figure (`src/ui/quotaGeometry.ts`).
- The card row moves its bar under the label and figure when the row is 260px or
  narrower; every row of a card wraps together.

| Theme token (`ui.css` variable) | Netrunner | Use |
| --- | --- | --- |
| `quota-segment` (`--ui-quota-seg`), `quota-gap` (`--ui-quota-gap`) | 8px, 2px | target segment width, space between segments |
| `quota-segment-min` (`--ui-quota-seg-min`) | 6px | a bar narrower than one segment still shows one from this width |
| `quota-height` (`--ui-quota-h`), `quota-height-compact` (`--ui-quota-h-compact`) | 10px, 6px | bar height, card and compact |
| `slant-segment` (`--ui-quota-slant`) | 2px | how much the card segments (parallelograms) lean: top against bottom; `0px` stands them upright |
| `quota-glow` (`--ui-quota-glow`) | 1 | strength of the neon round the lit segments; `0` draws none |

Colours are `status-quota-q0…q3` and `quota-segment-off`; the glitch's hues are
`fx-channel-a/-b`, `fx-flash`, `fx-void`. Business rules stay in code and are
not tokens: the tiers at 40 / 70 / 90 %, 0 % / 100 %, `null` (unknown), reset,
compact and muted.

Effects, each switched on its own by the theme's motion policy
([theming.md › Effects and motion](theming.md#effects-and-motion)):

| Effect | What it does on the bar | Off |
| --- | --- | --- |
| `glow` | neon round the lit run (`.ui-q-glow`), still; clear from 90 % | hidden; reduced motion keeps it (it does not move) |
| `scan` | one light pass over the lit run on hover | none |
| `glitch` | one burst when a new figure arrives in q2 (100–150 ms) or q3 (150–200 ms) | none; a burst in progress is cut and its layers go |

**A bar whose figure stands is a still picture**: no CSS animation and no timer, in any
family (#246). One breathing bar in view keeps the whole window drawing 60 frames a
second. What is exhausted shows by its colour, the red figure and the clear neon; what
changes answers once, by the fill and the burst (`whileOn` in `src/theme/fx.ts`).
The bar's other timers are functional and stay: the fill's settle (400 ms
after a new figure), the resize quiet (150 ms), one animation frame per new
figure. Under reduced motion the fill switches all its segments at once (no
150 ms run).

`src/ui/quota.test.ts` covers segmentation, adaptivity, a theme's other
geometry at the same width (recounted, marked as a resize, no sweep, figure
kept), whole segments in every frame of a fill and of thousands of glitch
frames, and the motion gates; `scripts/visual/behaviour.mjs` checks the same
in the running app across Netrunner → fixture → Netrunner.

## ShareBar, UsageChart

Both belong to TELEMETRY (#153); their looks are in `src/telemetry.css`.

`ShareBar` (`src/ui`) is a share of a whole: a [`Scale`](#scale)
and the figure beside it. It has none of QuotaBar's colours
and effects: a share warns of nothing.

`UsageChart` (`src/components`) is a column for each day or week, in whole blocks
of one pitch: slanted by `slant-segment`, brushed where the theme has a
`mask-segment`, else straight. Its colours are `chart-fill`, `chart-empty` and
`chart-mark`. The mark stands at the exact value, the lit blocks are whole. The
active column differs by its full strength, a wider mark, its marked date and the
callout (the date, the exact figure and the other three), not by colour alone; the
callout stays within the plot, off the axis and the dates; without room beside the
column it is one line above the plot. Nothing moves, so there is nothing for reduced
motion to stop. The chart is one tab stop: arrows, Home and End walk the columns,
Esc closes the callout, and each column says its figures in `aria-label`.

The screen (#241): the metric and the period in one line, GROUP BY as rows at the
left (`nav.nodes` … `nav.sources`), the chart beside it with the total in its head,
the table below. Under 820px the choice is a line over the chart; the table then
scrolls in its own frame. Every line of the detail is one line of the table.

The period (#263) is picked in `RangeCalendar` (its days and keys: `src/calendarRange.ts`): two months, one under 600px. The
first press is one end, the pointer or the focus shows the period it would make, the second press takes it; Esc, a press
outside or Tab out of it drop it, and no node is asked before. Days are counted on the calendar, never in local milliseconds. Arrows walk days
and weeks, Page Up and Page Down months, Home and End the week; one day is the tab stop. The ends are filled plates, the days between one
fill, today has the theme's `stroke-active` or a mark in its cut corner.

## System Health

The other half of TELEMETRY (#169, ADR 0020); looks in `src/health.css`, tokens only. The
switch in the head of the screen (`TelemetryView`) shows the usage first and remembers the
choice; `HealthView` lives only while it is shown, so nothing is asked for otherwise.

- Rules without a DOM are in `src/health.ts` (texts, states, scales, gaps, ticks), asking in
  `src/healthLoad.ts`, the contract's mirror in `src/health-rpc.ts`.
- Unknown is `null`: a dash with its reason as hover text, a hatched stretch in a chart,
  the state UNKNOWN in the chain. It is never 0 and never green. When the data are old,
  findings are told as last seen, not as now.
- A state is a shape and a word, colour only helps. The node is columns, this computer a line.
- The first block says all of now: the answer, the way (this computer, link, queues, node, window) and the findings. The
  stations share their lines (subgrid), so figures stand on one line. What a station shows comes from `readingsOf`: the two
  machines begin with CPU and RAM, each with a `Scale`; a time, a count or a queue has no whole, so it gets none. A figure
  that is old is lighter and its scale a broken line. Under each station stands how fresh its figures are.
- At the right of the charts the node and this computer have a column each, at the cursor or the latest.
- A picture behind the screen ends at a block's edge: the blocks have a ground of their own.
- `HealthCharts` draws small charts on one time axis: columns with the peak behind them in
  the theme's own segment, event marks over all, and one cursor for all of them. It is one tab
  stop: arrows, PageUp / PageDown, Home and End move it, Esc lets it go. Nothing moves by itself.
- In the browser: `?health=<kind>` (kinds in `src/standin-health.ts`).

## Dialog

`src/ui/Dialog.tsx`, rules in `src/ui/dialogRules.ts` (tested in `dialogRules.test.ts`). The
veil is the root and the box its first child, so mount it through
`<Reveal as="window">` like before.

| Prop | Values | Use |
| --- | --- | --- |
| `onClose` | `() => void` | Esc, the backdrop, and the caller's CANCEL |
| `size` | `auto` (default), `wide` | `wide` is the wizard form (`.wiz`) |
| `class` | a layout class | the box's width and how its blocks stack (`xfer`, `newtab`, `rig-dlg`, `addhost`, `signin-box`); never colour or frame |
| `layer` | `app` (default), `over-panel` | `over-panel` sits above Deck Config |
| `tone` | `neutral` (default), `warning`, `danger` | the colour of the bar at the left and of the sign, and in Netrunner of the contour (`dialog-frame-tone`); `danger` is for what destroys: `role=alertdialog`, and without `initialFocus` the keyboard starts on the first button that does not destroy |
| `icon` | an icon's key | the sign before the heading: what it is about; a tone without one has the triangle |
| `label` | string | its name for assistive tech (always `role=dialog`, `aria-modal`); left out, the heading names it |
| `busy` | boolean | holds off Esc and the backdrop (work that must not be left half done) |
| `dismiss` | `click` (default), `press` | `press`: only a mouse press that starts on the veil closes (a selection dragged out of a field does not). Either way the second click of a double click is not one: it was meant for what opened the box |
| `keys` | `window` (default), `box` | `window`: a capture listener on the window, so Esc works while the terminal has focus; `box`: only while focus is inside |
| `keyStop` | `handled` (default), `all` | `all`: no key goes past the dialog; `handled`: only the keys it acted on |
| `onEnter` | `(e) => boolean \| void` | Enter; return `false` to leave it alone (Shift+Enter, a checkbox) |
| `onKey` | `(e) => boolean \| void` | other keys (arrows, digits); `true` when acted on |
| (always) | | Tab goes round inside the box on top; on closing the focus returns to what had it before, unless something else took it (`holdFocus`, `src/ui/modalFocus.ts`; the palette and Deck Config use it too) |
| `initialFocus`, `focus` | element getter; `now` (default), `select`, `next-tick` | where the keyboard starts |
| `title`, `crumb` | text or elements | the heading and, after it, where it acts |
| `hint`, `actions` | elements | footer: small text at the left, then the buttons; no `actions`, no footer. A key that does what a button does stands on the button (`Button` `keyName="Esc"`, `"Enter"`: a cap and `aria-keyshortcuts`), only where it works; the hint names the other keys |
| (always) | | the heading over the theme's divider (`dialog-rule`), the body (`.dlgb`, a column with a gap of 8) and the footer; the box is never higher than the window, the body scrolls. Bar, frame, paper, seal, footer strip: the `dialog-*` tokens |
| `footer` | `auto` (default), `split` | `split`: a spacer before the buttons also without a hint |

- One press, one action: Esc wins, then Enter, then the dialog's own keys. An acted-on
  key has its default prevented. The window listener is removed when the dialog closes.
- An input method that is composing (`isComposing`, or `keyCode` 229) owns its keys:
  its Enter commits the text and its Esc drops it; the dialog does not act on them.
- The heading: plain text (a string) and the space before the crumb are written as one
  text; anything else (elements, a list of parts) is inserted as it is, the space after
  it. Text split differently moves the crumb by a fraction of a pixel, so each dialog
  keeps the form it was drawn with: the Loadout sync confirmation passes its computed
  heading as a list (`[text]`) for that reason. The rule is `joinedHeading` in `dialogRules.ts`.
- `PromptBox` (one text field, Enter OK, Esc cancel) is the one prompt; it replaced two
  local copies.
- `TransferShell` (`src/components/TransferShell.tsx`) is the frame of both COPY TO /
  MOVE TO dialogs: heading, keys, progress, result and footer. `retryLabel` is the start
  button's text after a failed run, from the lexicon: "COPY AGAIN" / "MOVE AGAIN"
  (`wording.transfer.again`) for repositories, the verb alone for the loadout. What
  travels, the conflicts and the operation stay in `TransferDialog` and
  `HarnessTransferDialog`.

### Who needs which knob

Every knob below encodes a behaviour a dialog has and the default does not give; none of
them is there for the look. Taking one away would change what a person meets.

| Knob | Dialogs | Why |
| --- | --- | --- |
| `layer="over-panel"` | AddHostDialog | opens from Deck Config, which covers the app: on the app layer it would open under it |
| `dismiss="press"` | AddHostDialog | a form of three fields: selecting text and releasing the mouse past the box must not close it |
| `keys="box"` | AddHostDialog, PromptBox | they always took keys on their own box: a key counts only while focus is inside. A window listener would also take an Esc pressed while focus is elsewhere (Deck Config under AddHost, the terminal) and change which frame that Esc closes |
| `keyStop="all"` | NewTabBox, NewWorktreeBox, NewRepoBox, QuickHacks StepBox and ArgsBox, PromptBox | they own the keyboard: digits and arrows pick, and no key may reach the terminal under them |
| `busy` | HarnessSync confirmation (applying), App + ADD IDENTITY (sign-in starting or finishing) | closing in the middle would leave the work half done, or let its late answer act on a dialog opened again |
| `focus="select"` | PromptBox | renaming: the old name is selected so typing replaces it |
| `focus="next-tick"` | AddHostDialog, RebootDialog | the field (AddHost, opened from a button in Deck Config) or the button (RebootDialog, rendered in the footer slot) is focused once the opening click has finished and the element is in place |
| `footer="split"` | QuickHacks StepBox | it always had a spacer before CANCEL; with `justify-content:flex-end` it draws the same, so the knob only keeps the DOM as it was |

## NoticeCard, the notices over the page

`src/notices.ts` has the rules (pure, `notices.test.ts`), `src/components/Notices.tsx` the stack and its live region, `NoticeCard`
(`src/ui/`) the look: a dialog's plane and bar, small. `App.tsx` raises them: what failed (`showError`; `readError` parts who said it
from the cause), and what the app is told of anyway, in the same place as the system's notification: a finished run, a question, a
node that does not answer any more. No sound, notification, request or subscription of their own; a notice confirms and answers
nothing, and what needs the user stays in RUNS, the chat and the dock.

- What an action on a run, a tab or a space failed with goes through `showFailed`: the source is its name, its id is in the key.
- Equal events (tone, source and whole text, or a `key`) are one card with a count; `next` is the next step of the same thing and takes the
  card's place. At most three: the least important goes first, an unfolded one last. More than three at once are one card.
- 12 s for an error or a question, 7 s for the rest. The clock stands still under the pointer or the focus, in a hidden window and while a
  dialog, or a list they would cover, is open (they are out of sight then); an unfolded card stays.
- Where they stand is measured while there are any (`placeOf`): in the chat under its head, down to a question or the composer; when a
  question leaves no room, on the lower edge of the list of runs; on the other pages at the lower right, above the key bar. The newest
  first; one that does not fit goes into a column at the left, or waits out of sight without ageing. Each is read out once, by a region of its own.
- In a dialog or a card the block is `Notice`, not this.

## A line of Deck Config

`SetRow` (`src/components/SetRow.tsx`: `label`, `for`, `hint`, `live`) is every line of a section: the label's
column, the field's, and what there is to know of it in prose under the field. The columns are the section's
(`config.css`), so the fields of a section start on one line. `live`: the hint follows the choice and is read
out. The hint of a lone switch stands beside it. A list of things is a table of `ui-tr` rows, not a `SetRow` each.

## Other frames and controls

| Primitive | Props | Notes |
| --- | --- | --- |
| `Notice` | `tone`: `danger`, `warning`, `success` | a result or a problem: a sign (cross, triangle, tick), an edge and a tint of the tone. No `role` of its own: where it must be read out the caller puts it in a `role=alert` box (the add-node form, a node's fold) |
| `Switch` | `checked`, `onChange(next)`, `label`, `disabled` | `button role=switch`; one press, one `onChange` |
| `ActionCard` | `kind`: `menu`, `question`, `plan`, `signin`; `width`: `fit`, `fill`; `heading` | a card that waits for the user; the flow behind it is the caller's |
| `CardActions` | `note`, `align`: `start`, `end` | the card's action row |
| `Option` | `mark`, `label`, `hint`, `state`: `cursor`, `selected`; `disabled`, `onPick`, `onPoint` | a pick-list row. Both states draw `cur` in Netrunner Dark; `selected` also sets `aria-current="true"` (the value that holds now; `aria-selected` is not allowed on a button) |
| `MenuRow` | `list`: `menu`, `filter`; `label`, `hint`, `danger`, `disabled` (menu), `state`: `cursor`, `armed`; `onPoint(row)`, `onPick(row)` | a `.menu-item` row of the context menu (`menu`: can be off, armed, have its submenu open) or of the palette (`filter`). The name is cut last: a long hint or key gives way first. `list` keeps each list's class attribute exactly as it was (`menu-item danger  armed ` / `menu-item danger cur`) |
| `InlineEdit` | `value`, `blur`: `save`, `cancel`; `onSave(v)`, `onCancel()`; native attributes, `class` | a name edited in place: focus and select after the tick, Enter saves, Esc cancels and stops, blur as `blur` says, ends once. The field's class and look stay the screen's |
| `focusSoon` | element getter, `{ select?, then? }` | focus once the current task is over (after the opening key press, or once the element is rendered); dropped with the scope that asked, or by the returned function |
| `cursorAfter`, `digitPick`, `gridAfter` | key, cursor, count, `wrap` / `clamp`; `gridAfter`: columns | arrow and digit moves of a pick list; moves in a palette (arrows stop at the edges, Home, End) |
| `createTip<T>` | `handlers(value, wanted?)`, `describes(value)`, `view(side, body, beside?)`, `show`, `hide` | one tooltip (`.ui-tip`, `role=tooltip`) for a group of things: opens on pointer rest and on keyboard focus, closes on leave, blur, press, scroll and Esc; never over its anchor, always in the window (`placeTip`, tested). `beside`: a selector of the block round the anchor to stand beside. Only read, never clicked: actions go into the thing's menu |
| `ServerSection` | `variant`: `tree`, `view`; `name`, `link`: `ok`, `wait`, `bad`; `down`, `folded`, `onFold(e)`, `title`, `marks`, `count` | one server's fold; the tree locks a down server's body, a view shows the error instead |
| `NodeSection` | `kind`: `settings`, `service`; `name`, `error` | a node's fold in Deck Config: a row with the fold's arrow; the error is a danger `Notice` under it, in a `role=alert` box |
| `TaskProgress` | `percent`, `label` | a running job (`.task-progress`, one rule set for the clone and the transfers); not the quota gauge |
| `createArmed<K>` | `{ timeoutMs? }` → `armed`, `is`, `arm`, `disarm`, `press`, `confirm({ takeFocus? })` | DELETE → CONFIRM; one armed action at a time, its timer cleared on disarm and disposal. `confirm()` is spread on the confirming button: blur disarms; `takeFocus` (a CONFIRM that replaced the first button) focuses it after the tick, dropped if it goes first |
| `listenOutsidePress` | target, `inside(t)`, `onOutside` | a popup closes on a press outside it; returns the remover |

## Registry of duplicate families (#24)

Found by comparing markup, computed styles and handlers in `src/components`,
`src/App.tsx`, `src/ui` and the styles. Every migration was checked against the #17
baseline (115 scenarios at 100 % and 125 %): no pixel, style, attribute or element
changed then (#233 changed the look on purpose).

| Family | Places | Differences | Shared primitive / variants | Migrated, or why apart |
| --- | --- | --- | --- | --- |
| Modal dialog shell | NewTabBox, NewWorktreeBox, NewRepoBox, PromptBox + copies in HarnessView and ArchiveView, QuickHacks StepBox and ArgsBox, RebootDialog, AddHostDialog, HarnessSync confirmation, App add-identity, TransferDialog, HarnessTransferDialog | key scope (window / box), which keys stop, Enter rules, arrows and digits, close by click or press, busy lock, aria on 2, initial focus timing, layout class, z-layer | `Dialog` (`size`, `layer`, `class`, `keys`, `keyStop`, `dismiss`, `busy`, `label`, `focus`) + `PromptBox` | all 14. Apart: Deck Config (`.prefs`, a full-window panel with its own nav and focus restore), the Palette (a filter over a list), the chat's image zoom (a lightbox that shares `.veil` only) |
| Transfer dialogs | TransferDialog, HarnessTransferDialog | debounce 200 / 150 ms, conflicts only for harness items, "AGAIN" only for repositories, taken-folder check only for repositories | `TransferShell` (`retry`) on `Dialog` | both; choice, conflicts, checks and operations stay separate (different processes) |
| Notices | `.repo-error`, `.xfer-warn`, `.xfer-done` in both transfer dialogs, HarnessSync, NewRepoBox, GitHub sign-in | tone only | `Notice` `tone` | all, and `.herr` (add node: the raw error is a second line inside the notice), the failures of ARCHIVES, UPLINK and the server sections (with the action that answers them beside), a node's own error in Deck Config. Apart: the Claude sign-in card's error `.chat-note err` (centred and letter-spaced like the chat's status lines), `.chat-note` (centred status lines of the chat and previews), `.err` (styled per Deck Config context; unstyled in ICE / Cyberware, a #18 fix since it changes the look) |
| Switch | ICE (node, rule), Cyberware, Deck Config (node link, auto-switch, identity in auto-switch, 3 alerts) | disabled on 3 | `Switch` | all 9. Apart: the gone machine's `.sw off` mark (decoration, not a control; one place) |
| Server section | Sidebar run tree, ServerSections (archives, loadout, uplink, quickhacks) | fold store, modifier fold-all, lock of a down body, marks | `ServerSection` `variant` tree / view | both |
| Cards | AskCard (question, permission, plan), ChatView CLI menu, SignInCard, GitHubSignInCard | kind class, full width, footer note and alignment | `ActionCard` + `CardActions` | all 7; the Claude paste-code and GitHub device-code flows stay separate |
| Pick-list rows and keys | NewTabBox, NewRepoBox (repos, typed path), QuickHacks steps, AskCard, ChatView CLI menu; Palette, ServerMenu and the chat's slash completion keys | `cur` is the cursor in dialogs and the selected value in cards (the latter also `aria-current`); wrap vs clamp; digits | `Option` `state` cursor / selected; `cursorAfter`, `digitPick` | all. Apart: the chat's mode / model popovers and slash list rows (`.slash-it`, hover menus with their own markup) |
| Popup list rows | ContextMenu (and its submenu), Palette | menu rows can be off and armed, filter rows not; the class attribute's spacing differs per list | `MenuRow` `list` menu / filter | both. Apart: the "nothing here" line of each list (`menu-item off`, static text, different inner markup in the two) |
| Two-step confirm | ContextMenu, ArchiveView, Deck Config (remove, terminate), RigControl, Updates | 3 s timeout vs Esc / blur, one or two buttons | `createArmed` (`timeoutMs`, `confirm({ takeFocus })`) | all 5; the timings are kept per place. The three CONFIRM buttons that replace the first one (remove machine, terminate, reboot) take the focus through `confirm({ takeFocus: true })`, its pending focus dropped with the button; Updates' one button uses `confirm()` (blur only) |
| Focus after the tick | Palette, ServerMenu, Deck Config (first button, back to ADD), the inline renames, the CONFIRM buttons, Dialog `next-tick` | what is focused; select or not | `focusSoon` (`focusInitial` in Dialog) | all; each pending focus is dropped with its scope |
| Popup outside press | ContextMenu, ServerMenu, Palette | what counts as inside | `listenOutsidePress` | all 3. The three menus stay apart: context menu with armed items and a submenu, the node menu (`role=menu`, focus moves), the filtering palette |
| Node fold in Deck Config | Identities, ICE, Cyberware | error line on services | `NodeSection` `kind` | all 3. Connections' machine cards stay apart: a list of linked services with actions, not a fold |
| Job progress | NewRepoBox clone, transfer dialogs | class name only (`.clone-progress` / `.xfer-progress`, the same rules) | `TaskProgress`, one class `.task-progress` | both. `QuotaBar` stays apart: a level with tiers and effects, not a task meter |
| Tabs | TabBar, the view rail, Deck Config nav, Key Vault machines, CATALOGUE / SYNC, Daemons tabs | semantics from none to full ARIA, counts, look per place | — | apart: the shapes differ, and giving them one markup changes roles and attributes. The terminal tab strip is a `tablist` of buttons with one Tab stop (`choiceAfter`; the arrows move the focus, Enter or Space opens), without `tabpanel`: its tabs are open documents (close, status) shown in one pane view that is not theirs, so there is no panel to name with `aria-controls` |
| Status pips and labels | tree, session map, chat header, daemons, links, sync pills | the same state has different colours per surface | — | apart; #18 names the paints by kind, not surface (`status-run-*`, `-soft`, `-emphasis`, `-faint`) |
| Creation buttons | NEW RUN, NEW WORKTREE, OPEN REPOSITORY, `+` | glyph, shape, hover sweep per entity | — | since #236 a `+` on the head of what it adds to (`AddButton`), with its words in the title and name; `tr-btn` where there is no head |
| Pane headers | TerminalView, ChatView | status colours inline, popovers | — | apart: two places with different content; the inline colours go with #18 |
| Inline rename | Sidebar identity name, Deck Config node name | blur saves vs blur cancels; the sidebar stops every key and its clicks (the tree's own keys), Deck Config only Esc | `InlineEdit` `blur` save / cancel | both; the sidebar passes its key and click stops as handlers. Both now end once and prevent Esc's default |
| Glitch and Think | Glitch (tab pulse), Think sprite | — | — | apart: two effects, gated by the theme's effects |

Dead rules removed: `.seg.hot`, `.seg.small`, `.tree .seg.small`, `.tree .pc`, `.st.w`,
`.st.d`; then `.pc` / `.pc.hot`, `.qrow`, `.qrow .lb`, both `.cool` blocks (no element in
any TSX class expression, static or computed, uses them), `.repo-error .ui-btn` (no
danger Notice holds a button), the base `.seg` / `.seg i` (only TaskProgress has a
`.seg`, and it overrode all but the clip-path, which moved into `.task-progress .seg`)
and `.clone-progress` / `.xfer-progress`, merged into `.task-progress` with the same
computed styles. The unread tokens `card-rule` and `card-separator` were removed in #18.
Known but left for #18 (they change the look): the unstyled `.err` in ICE and
Cyberware.
