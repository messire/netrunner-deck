# Zen artwork (ZEN-01 #26)

The masks, seals, strokes, paper and glyphs of the Zen theme are generated here from fixed seeds:
nothing is downloaded, traced or taken from a screenshot, so the files are the project's own and
re-running gives the same result. What is not made here is listed under [Not generated](#not-generated).
Python 3 with numpy and Pillow (WebP support); no other dependency.

| Script | Writes |
| --- | --- |
| `masks.py` | `src/assets/zen/mask-*.svg` (alpha masks: plate, selected plate, control, mark) and `src/theme/themes/zen/strokes.ts` (broken vertical and horizontal rules, heading and active-tab strokes, coloured per variant by the theme) |
| `paint.py` | `washi-{dark,light}.jpg` (512 px, tileable), `enso-{dark,light}.webp` (working glyph: 60 frames of 56 px, the same frame layout as Netrunner's sprite), `seal-{dark,light}.webp` (brand mark) |
| `marks.py` | ZEN-FIX (#31–#36): `seal-{deck,loadout,uplink,archive,telemetry}.svg` (the views' seals, glyph carved out), `mask-arrow*.svg` (fold arrows), `mask-connector.svg`, `mask-outline.svg` (open outline of the tree's create buttons), `mask-state-*.svg` (session map states), `mask-edge-*.svg` and `mask-rim-*.svg` (fill and rim of messages and steps), `mask-segment*.svg` (three QuotaBar prints), `mask-paper-*.svg` (a dialog's ragged sides), and `src/theme/themes/zen/lines.ts` (the worktree guide and the stroke between tabs) |
| `ronin.py` | Path of the Ronin (#54–#56): `mask-brush-{head,body,tail}.svg` (the three-part stroke of titles, the selected run and SEND), `seal-{runs,identities,map}.svg` (the sidebar panels' seals), `mask-enso.svg` (the quota ring) |
| `brush.py` | the shared brush model: outlines with pressure, wobble and dry-brush gaps |

Run from this folder: `python3 masks.py && python3 marks.py && python3 ronin.py && python3 paint.py`. Change a seed or a parameter only on
purpose: the files in `src/assets/zen/` are what the app ships.

## Not generated

| Files | Purpose | Origin | Licence |
| --- | --- | --- | --- |
| `src/assets/zen/bg-{left,center,right}-{dark,light}.jpg` | the backdrops of the sidebar, the main area and the right panel, one per mode | "The ronin's way", six ready pictures supplied by the project's owner (#44) | MIT, confirmed by the owner (the repository's `LICENSE`) |
| `src/assets/quickhacks/zen/*.svg` | the QUICKHACKS icons in Zen (`currentColor`) | supplied by the project's owner, traced from the approved mock-ups (#60) | none named apart from the repository's `LICENSE` |
| Shippori Mincho (`@fontsource/shippori-mincho`) | display type | The Shippori Mincho Project Authors | SIL Open Font License 1.1 |
| Kurale (`@fontsource/kurale`) | panel titles, Latin and Cyrillic | The Kurale Project Authors | SIL Open Font License 1.1 |
| Golos Text, JetBrains Mono (`@fontsource-variable/*`) | reading text; code and figures, shared with the other themes | their Project Authors | SIL Open Font License 1.1 |

## How they are connected

`src/theme/themes/zen/index.ts` names each file with `asset("<file>")` as the value of a token
(`backdrop-*`, `mask-*`, `seal-*`, `glyph-working`, …); the QUICKHACKS icons are listed in
`src/theme/quickhackIcons.ts`. Vite puts them into the bundle, so they work offline, and only the
shown variant's `url()` is written into the page: another theme loads none of them.
