# Shared controls

One implementation per role. Controls: `Button` / `IconButton`, `Tag` / `Badge`,
`Switch`, `ChoiceGroup`, `Option`, `MenuRow`, `InlineEdit`, `QuotaBar`, `TaskProgress`. Frames: `Dialog`,
`ActionCard` / `CardActions`, `Notice`, `ServerSection`, `NodeSection`. Behaviour without a
look: `createArmed` (with its `confirm` button props), the dialog key rules, `focusSoon`,
`cursorAfter` / `digitPick` / `choiceAfter`, `listenOutsidePress`. Components: `src/ui/`. Look: `src/ui/ui.css` for the buttons, fields,
marks and quota bar; the frames still read their rules from `src/styles.css` under
their old class names (the colour and token move is #18). The registry at the end
lists every family found, where it is used and what stayed apart.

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
| `--ui-field-surface`, `--ui-field-line`, `--ui-field-ink` | `surface-field`, `line-field`, `text-accent` | a text field: fill, contour, ink |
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

Shape: radius 0, 45° cuts at the top left and bottom right, one unbroken 1px contour
(the cut geometry is TH-03 #19).

## Field

`.ui-field` on an `<input>`: fill, contour, ink, mono type, focus contour, and two
invalid states: `aria-invalid="true"` marks the contour; the class `invalid` also
inks a value that cannot be saved (a bad key). A screen sets only the size: width,
padding, `font-size`, margins. Used by the palette filter, the add-node fields and the
Key Vault table. Apart, on purpose (they look different): the search fields `.arc-q`
(text type, translucent fill), the answer fields in cards `.ask-own`, and the inline
rename `.ren` (always shows the focus contour); they read `line-field` and the focus
roles too.

## Button, IconButton

| Variant | For |
| --- | --- |
| `primary` | the main action of a dialog or card |
| `secondary` (default) | any other action |
| `quiet` | closing, clearing, a toggle that is off |
| `danger` | deleting, removing, stopping for good |
| `success` | restoring |

- `normal` is 29px high; `compact` (21px) is for dense rows.
- `icon` puts a glyph before the label.
- `confirm` + `armed`: the second step of a destructive action. The width stays.
- `IconButton` is square and needs `label`, its accessible name. ✕ that closes is
  `quiet`; ✕ that removes is `danger`.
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
OPTICS). A row of `.ui-btn` (`secondary`, `normal` or `compact`) in a `role=radiogroup`; each
button is `role=radio` with `aria-checked`.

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
- Look (`ui.css`): checked is drawn like a pressed button (`aria-pressed` and `aria-checked`
  share one rule); disabled is `opacity-disabled` at rest colours; a checked one that cannot be
  shown stays marked, dimmed. Focus ring: `focus-ring`, like every `.ui-shape`. No new token.
- Not for actions (that is `Button`), not for on/off (that is `Switch`), not for a filter that
  can be on or off together with others (that is `Tag` with `selected`).

## Tag, Badge

- `Tag` classifies. With `onClick` it is a button, and `selected` marks a filter that
  is on; without it, plain text. `count` is optional.
- `Badge` is a passive sign: `neutral`, `info`, `success`, `warning`, `danger`.
  `compact` is for headings and rows.
- `color` keeps the colour a domain table gives its state (session and sync states).
- The data's letter case is not changed, and a long name is cut with an ellipsis.

## RunMark

The state of a chat as a 12px mark: `RunMark` (`state`: a `CellState`, from `stateOf` in
`src/orchestra.ts`) in the matrix's legend and in a bookmark. Its class is `RUN_MARK`, which the
matrix's cells (buttons themselves) and the tree's state boxes take too; its word is `chatState` of
the lexicon. States differ by shape as well as colour: executing filled, input required `!`, failed a
cross, standby hollow, unknown dashed. The mark is `aria-hidden`; the control it stands in names the
state. In a bookmark standby is drawn in `status-run-idle-soft`, which stands out on the panel by
itself.

## Where they are used

Archives, Loadout (catalogue and sync), Uplink, all Deck Config sections, the run
tree's marks, QuickHacks' buttons, the chat header (permission mode and model too), question, sign-in and transfer
cards, and the new run / repository / worktree / node dialogs.

Left as they are, on purpose:

- the composer and its buttons, fields, opened menus;
- tabs: section tabs, CATALOGUE / SYNC, Key Vault machines;
- the title bar, window buttons and gear;
- the tree's creation buttons (`NEW RUN`, `NEW WORKTREE`, `OPEN REPOSITORY`) and its `+`;
- the QuickHacks card itself, the construct cards (`.ct`), the Daemons panel's tabs;
- plain words that only look like marks: kinds in waiting rows, question headers,
  account plan, the chat's `summary`.

## The bots' panel (#121)

`Constructs.tsx` has three views under one `ChoiceGroup`: the list, the decisions with their number, the archive (only when a node's `features` name `life`).

| Part | File |
| --- | --- |
| cards, menus, the boxes over the window | `Constructs.tsx` |
| the list of decisions, one opened | `BotDecisions.tsx`; what is asked, in which order, whether it may be answered: `decisions.ts` |
| details: about, tasks, records, history | `BotDetails.tsx` |
| archive, one ended bot, the update report | `BotArchive.tsx` |
| what a node says, sending an answer | `constructStore.ts`; types and pure rules: `constructs.ts` |

Rules for whoever changes it:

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
above, square segments below, effects scaled down); the default is the card row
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
  and breathing and glitch keep their rhythm.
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
| `glow` | neon round the lit run (`.ui-q-glow`) | hidden; reduced motion keeps it (it does not move) |
| `breathe` | the glow and the lit segments breathe (5–7 s in q0, 3–5 s above) | still, at rest brightness |
| `scan` | one light pass over the lit run on hover | none |
| `glitch` | bursts in q2 (pause 2–5 s, 100–150 ms) and q3 (1–4 s, 150–200 ms) | no timer at all; a burst in progress is cut and its layers cleared |

Each bar used to keep a 5 s timer running forever to look again at the tier and
at reduced motion; it was decorative bookkeeping and is gone: the glitch now
starts and stops with the tier and the effect (`whileOn` in `src/theme/fx.ts`).
The bar's remaining timers are functional and stay: the fill's settle (400 ms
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

`ShareBar` (`src/ui`) is a share of a whole: 20 segments, lit by QuotaBar's rule
(`litSegments`), and the figure beside them. It has none of QuotaBar's colours
and effects: a share warns of nothing.

`UsageChart` (`src/components`) is a column for each day or week. How a column
is built follows the theme's segment: `slant-segment` above 0 gives slanted
blocks, a `mask-segment` gives brushed ones, neither gives a plain column. Its
colours are `chart-fill`, `chart-empty` and `chart-mark`. The mark stands at the
exact value, the lit blocks are whole. The active column differs by its full
strength, a wider mark and the callout, not by colour alone. Nothing moves, so
there is nothing for reduced motion to stop. The chart is one tab stop: arrows,
Home and End walk the columns, Esc closes the callout, and each column says its
figures in `aria-label`.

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
| `label` | string | makes it a named modal dialog (`role=dialog`, `aria-modal`) |
| `busy` | boolean | holds off Esc and the backdrop (work that must not be left half done) |
| `dismiss` | `click` (default), `press` | `press`: only a mouse press that starts on the veil closes (a selection dragged out of a field does not). Either way the second click of a double click is not one: it was meant for what opened the box |
| `keys` | `window` (default), `box` | `window`: a capture listener on the window, so Esc works while the terminal has focus; `box`: only while focus is inside |
| `keyStop` | `handled` (default), `all` | `all`: no key goes past the dialog; `handled`: only the keys it acted on |
| `onEnter` | `(e) => boolean \| void` | Enter; return `false` to leave it alone (Shift+Enter, a checkbox) |
| `onKey` | `(e) => boolean \| void` | other keys (arrows, digits); `true` when acted on |
| (always) | | Tab goes round inside the box on top; on closing the focus returns to what had it before, unless something else took it (`holdFocus`, `src/ui/modalFocus.ts`; the palette and Deck Config use it too) |
| `initialFocus`, `focus` | element getter; `now` (default), `select`, `next-tick` | where the keyboard starts |
| `title`, `crumb` | text or elements | the heading and, after it, where it acts |
| `hint`, `actions` | elements | footer: small text at the left, then the buttons; no `actions`, no footer |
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
| `label` | AddHostDialog, RebootDialog | the two that were named modal dialogs before; giving the others a role is an accessibility change for its own issue |

## Other frames and controls

| Primitive | Props | Notes |
| --- | --- | --- |
| `Notice` | `tone`: `danger`, `warning`, `success` | a result or a problem in a dialog or card; Netrunner Dark draws `danger` as a red line, the others as framed boxes. No `role`: the notices never had one, and the alerts that have one (`.herr`) look different (below) |
| `Switch` | `checked`, `onChange(next)`, `label`, `disabled` | `button role=switch`; one press, one `onChange` |
| `ActionCard` | `kind`: `menu`, `question`, `plan`, `signin`; `width`: `fit`, `fill`; `heading` | a card that waits for the user; the flow behind it is the caller's |
| `CardActions` | `note`, `align`: `start`, `end` | the card's action row |
| `Option` | `mark`, `label`, `hint`, `state`: `cursor`, `selected`; `disabled`, `onPick`, `onPoint` | a pick-list row. Both states draw `cur` in Netrunner Dark; `selected` also sets `aria-current="true"` (the value that holds now; `aria-selected` is not allowed on a button) |
| `MenuRow` | `list`: `menu`, `filter`; `label`, `hint`, `danger`, `disabled` (menu), `state`: `cursor`, `armed`; `onPoint(row)`, `onPick(row)` | a `.menu-item` row of the context menu (`menu`: can be off, armed, have its submenu open) or of the palette (`filter`). `list` keeps each list's class attribute exactly as it was (`menu-item danger  armed ` / `menu-item danger cur`) |
| `InlineEdit` | `value`, `blur`: `save`, `cancel`; `onSave(v)`, `onCancel()`; native attributes, `class` | a name edited in place: focus and select after the tick, Enter saves, Esc cancels and stops, blur as `blur` says, ends once. The field's class and look stay the screen's |
| `focusSoon` | element getter, `{ select?, then? }` | focus once the current task is over (after the opening key press, or once the element is rendered); dropped with the scope that asked, or by the returned function |
| `cursorAfter`, `digitPick`, `gridAfter` | key, cursor, count, `wrap` / `clamp`; `gridAfter`: columns | arrow and digit moves of a pick list; moves in a palette (arrows stop at the edges, Home, End) |
| `createTip<T>` | `handlers(value, wanted?)`, `describes(value)`, `view(side, body, beside?)`, `show`, `hide` | one tooltip (`.ui-tip`, `role=tooltip`) for a group of things: opens on pointer rest and on keyboard focus, closes on leave, blur, press, scroll and Esc; never over its anchor, always in the window (`placeTip`, tested). `beside`: a selector of the block round the anchor to stand beside. Only read, never clicked: actions go into the thing's menu |
| `ServerSection` | `variant`: `tree`, `view`; `name`, `link`: `ok`, `wait`, `bad`; `down`, `folded`, `onFold(e)`, `title`, `marks`, `count` | one server's fold; the tree locks a down server's body, a view shows the error instead |
| `NodeSection` | `kind`: `settings`, `service`; `name`, `error` | a node's fold in Deck Config |
| `TaskProgress` | `percent`, `label` | a running job (`.task-progress`, one rule set for the clone and the transfers); not the quota gauge |
| `createArmed<K>` | `{ timeoutMs? }` → `armed`, `is`, `arm`, `disarm`, `press`, `confirm({ takeFocus? })` | DELETE → CONFIRM; one armed action at a time, its timer cleared on disarm and disposal. `confirm()` is spread on the confirming button: blur disarms; `takeFocus` (a CONFIRM that replaced the first button) focuses it after the tick, dropped if it goes first |
| `listenOutsidePress` | target, `inside(t)`, `onOutside` | a popup closes on a press outside it; returns the remover |

## Registry of duplicate families (#24)

Found by comparing markup, computed styles and handlers in `src/components`,
`src/App.tsx`, `src/ui` and the styles. Every migration was checked against the #17
baseline (115 scenarios at 100 % and 125 %): no pixel, style, attribute or element
changed.

| Family | Places | Differences | Shared primitive / variants | Migrated, or why apart |
| --- | --- | --- | --- | --- |
| Modal dialog shell | NewTabBox, NewWorktreeBox, NewRepoBox, PromptBox + copies in HarnessView and ArchiveView, QuickHacks StepBox and ArgsBox, RebootDialog, AddHostDialog, HarnessSync confirmation, App add-identity, TransferDialog, HarnessTransferDialog | key scope (window / box), which keys stop, Enter rules, arrows and digits, close by click or press, busy lock, aria on 2, initial focus timing, layout class, z-layer | `Dialog` (`size`, `layer`, `class`, `keys`, `keyStop`, `dismiss`, `busy`, `label`, `focus`) + `PromptBox` | all 14. Apart: Deck Config (`.prefs`, a full-window panel with its own nav and focus restore), the Palette (a filter over a list), the chat's image zoom (a lightbox that shares `.veil` only) |
| Transfer dialogs | TransferDialog, HarnessTransferDialog | debounce 200 / 150 ms, conflicts only for harness items, "AGAIN" only for repositories, taken-folder check only for repositories | `TransferShell` (`retry`) on `Dialog` | both; choice, conflicts, checks and operations stay separate (different processes) |
| Notices | `.repo-error`, `.xfer-warn`, `.xfer-done` in both transfer dialogs, HarnessSync, NewRepoBox, GitHub sign-in | tone only | `Notice` `tone` | all 12. Apart: `.herr` (add node: `role=alert`, 12.5px mono, 7px padding, a raw error line under it; a warning `Notice` is 13px text with 6px padding, so it would move pixels), the Claude sign-in card's error `.chat-note err` (12.5px, centred, letter-spaced like the chat's status lines; a danger `Notice` is 13px, left, with a top margin: different pixels, so the two sign-in cards keep their own error lines), `.chat-note` (centred status lines of the chat and previews), `.err` (styled per Deck Config context; unstyled in ICE / Cyberware, a #18 fix since it changes the look) |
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
| Creation buttons | NEW RUN, NEW WORKTREE, OPEN REPOSITORY, `+` | glyph, shape, hover sweep per entity | — | apart on purpose (per-entity iconography); their tints are `create-*` tokens, the sweep lights `fx-scan-accent-soft` and the entity glows |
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
Cyberware, and the missing `.ss-st.d` rule (a finished run is drawn as idle).
