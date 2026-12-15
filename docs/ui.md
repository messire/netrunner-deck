# Shared controls

One implementation of the two families every screen uses: `Button` / `IconButton`
and `Tag` / `Badge`. Components: `src/ui/`. Look: `src/ui/ui.css`, on top of the
palette in `src/styles.css`. Other controls (fields, menus, tabs, windows, tree)
are not part of it yet.

## The rule

- A screen decides **where** a control stands: position, width, gaps. The `class`
  prop is for that only. It never sets colour, shape, font or hover.
- Pick the variant by what the action does, not by how it should look there.
- Something is missing? Add a variant, tone or size to `src/ui/` and to this page,
  and only when a second place needs it. Do not override from a screen.
- `src/ui/ui.test.ts` fails when a screen restyles `.ui-*` or an old family returns.

## Tokens

| Token | Use |
| --- | --- |
| `--ui-surface` | button fill at rest |
| `--ui-ink` | text on a filled control |
| `--ui-focus` | keyboard focus ring |
| `--ui-danger-text` | text of a danger button or badge |
| `--ui-mark-surface`, `--ui-mark-line`, `--ui-mark-count` | tag and badge: fill, contour, count |

Everything else comes from the palette (`--cy`, `--tcy`, `--red`, `--grn`, `--org`,
`--mut`, `--bg`) and the fonts `--fh` (Oxanium) and `--fm` (JetBrains Mono).

Shape: radius 0, 45° cuts at the top left and bottom right, one unbroken 1px contour.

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

## Tag, Badge

- `Tag` classifies. With `onClick` it is a button, and `selected` marks a filter that
  is on; without it, plain text. `count` is optional.
- `Badge` is a passive sign: `neutral`, `info`, `success`, `warning`, `danger`.
  `compact` is for headings and rows.
- `color` keeps the colour a domain table gives its state (session and sync states).
- The data's letter case is not changed, and a long name is cut with an ellipsis.

## Where they are used

Archives, Loadout (catalogue and sync), Uplink, all Deck Config sections, the run
tree's marks, QuickHacks' buttons, the chat header (permission mode and model too), question, sign-in and transfer
cards, and the new run / repository / worktree / node dialogs.

Left as they are, on purpose:

- the composer and its buttons, fields, opened menus;
- tabs and switches: section tabs, CATALOGUE / SYNC, Key Vault machines;
- the title bar, window buttons and gear;
- the tree's creation buttons (`NEW RUN`, `NEW WORKTREE`, `OPEN REPOSITORY`) and its `+`;
- the QuickHacks card itself, the Daemons panel's tabs;
- plain words that only look like marks: kinds in waiting rows, question headers,
  account plan, the chat's `summary`.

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
- The card row moves its bar under the label and figure when the row is 260px or
  narrower; every row of a card wraps together.

| Token | Use |
| --- | --- |
| `--ui-quota-seg`, `--ui-quota-gap` | target segment width, space between segments |
| `--ui-quota-seg-min` | a bar narrower than one segment still shows one from this width |
| `--ui-quota-h`, `--ui-quota-h-compact` | bar height, card and compact |
| `--ui-quota-slant` | how much the card segments (parallelograms) lean: top against bottom |

QuotaBar reads the geometry tokens off the bar, so a size lives in `ui.css` only.
