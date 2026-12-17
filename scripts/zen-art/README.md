# Zen artwork (ZEN-01 #26)

Every picture of the Zen theme is generated here from fixed seeds: nothing is downloaded, traced or
taken from a screenshot, so the files are the project's own and re-running gives the same result.
Python 3 with numpy and Pillow (WebP support); no other dependency.

| Script | Writes |
| --- | --- |
| `masks.py` | `src/assets/zen/mask-*.svg` (alpha masks: plate, selected plate, message, step, control, mark, QuotaBar segment) and `src/theme/themes/zen/strokes.ts` (broken vertical and horizontal rules, heading and active-tab strokes, coloured per variant by the theme) |
| `paint.py` | `washi-{dark,light}.jpg` (512 px, tileable), `landscape-{dark,light}.webp` (mountains in mist, pine on a rock, open ensō, seal; transparent), `mist-{dark,light}.webp`, `enso-{dark,light}.webp` (working glyph: 60 frames of 56 px, the same frame layout as Netrunner's sprite), `seal-{dark,light}.webp` (brand mark) |
| `brush.py` | the shared brush model: outlines with pressure, wobble and dry-brush gaps |

Run from this folder: `python3 masks.py && python3 paint.py`. Change a seed or a parameter only on
purpose: the files in `src/assets/zen/` are what the app ships.
