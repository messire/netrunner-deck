# Zen artwork (ZEN-01 #26)

Every picture of the Zen theme is generated here from fixed seeds: nothing is downloaded, traced or
taken from a screenshot, so the files are the project's own and re-running gives the same result.
Python 3 with numpy and Pillow (WebP support); no other dependency.

| Script | Writes |
| --- | --- |
| `masks.py` | `src/assets/zen/mask-*.svg` (alpha masks: plate, selected plate, control, mark) and `src/theme/themes/zen/strokes.ts` (broken vertical and horizontal rules, heading and active-tab strokes, coloured per variant by the theme) |
| `paint.py` | `washi-{dark,light}.jpg` (512 px, tileable), `landscape-{dark,light}.webp` (mountains in mist, pine on a rock, open ensō, seal; transparent), `mist-{dark,light}.webp`, `enso-{dark,light}.webp` (working glyph: 60 frames of 56 px, the same frame layout as Netrunner's sprite), `seal-{dark,light}.webp` (brand mark) |
| `marks.py` | ZEN-FIX (#31–#36): `seal-{deck,loadout,uplink,archive,telemetry}.svg` (the views' seals, glyph carved out), `mask-arrow*.svg` (fold arrows), `mask-connector.svg`, `mask-outline.svg` (open outline of the tree's create buttons), `mask-state-*.svg` (session map states), `mask-edge-*.svg` and `mask-rim-*.svg` (fill and rim of messages and steps), `mask-segment*.svg` (three QuotaBar prints), `mask-paper-*.svg` (a dialog's ragged sides), and `src/theme/themes/zen/lines.ts` (the worktree guide and the stroke between tabs) |
| `brush.py` | the shared brush model: outlines with pressure, wobble and dry-brush gaps |

Run from this folder: `python3 masks.py && python3 marks.py && python3 paint.py`. Change a seed or a parameter only on
purpose: the files in `src/assets/zen/` are what the app ships.
