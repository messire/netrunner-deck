# Visual regression harness

Captures the browser stand-in of Deck (`npx vite`, opened in a plain browser: `src/tauri.ts` fakes the
Tauri commands with deterministic data) in a fixed set of states, and compares two captures pixel by
pixel and computed style by computed style. Made for refactors that must not change the look
(theming tokens, component dedupe): capture the original commit once, re-capture after each change,
compare.

Files:

- `scenarios.mjs` — the named states: URL query, seeded localStorage, interaction steps, an `expect`ed element.
- `capture.mjs` — runs every scenario × device pixel ratio in Chrome (playwright-core, no browser download).
- `compare.mjs` — diffs two capture directories (no dependencies: PNGs decoded with `node:zlib`, `png.mjs`).
- `standin.mjs` — what capture and behaviour share: Chrome's launch flags, the page-side init (seeded
  random, observers), the fake-clock `settle` / `quiet`, the steps, and loading a scenario's start.
- `scenarios-standard.mjs` — the same scenarios for the Standard lexicon: every quoted selector text is put
  into Standard's words taken from `src/lexicon` (loaded through Vite; the one script that reads src/), and a
  text that keeps a Netrunner-only word stops it. For looking at, not for comparing with the baselines:
  `node capture.mjs --scenarios scenarios-standard.mjs --appearance '{"lexicon":"standard"}' --url … --out …`.
- `scenarios-chat.mjs` — COMMS (#237): every kind of message, step and card (`?chat=`, src/standin-chat.ts), reports of two runs, an answer with its quote.
- `scenarios-life.mjs` — the life of bots (#121): decisions, queue, archive, update report, long texts, a node without contact, an
  older server. No lexicon text in its selectors, so one file serves every `--appearance`.
- `scenarios-telemetry.mjs` — TELEMETRY (#153): the callout, each metric, the detail, gaps, no data, an error, the window of the design (1440×840) and the smallest one
  (1100×700): a scenario's `size` is its window. Same rule for selectors.
- `scenarios-forms.mjs` — ARCHIVES, UPLINK, every section of Deck Config, the palette, the menus and the boxes over the window (#243): empty results, a node without contact,
  an invalid field, a long path, the choice by keyboard. Selectors are by class and place, so it runs in every look and lexicon.
- `scenarios-health.mjs` — System Health in TELEMETRY (#169): each kind of trouble, several at once, old and missing data, an old server, long names. Same rule for selectors.
- `contrast.mjs` — the contrast of TELEMETRY and System Health as painted (#224), in every look at 1100 and 1440 px: each text with the
  opacity of its ancestors over the pixels under it, graphics that carry meaning, the focus ring, hover; what is decorative is listed as
  such. Also a copy button over its name. `node scripts/visual/contrast.mjs --url http://localhost:PORT [--md FILE]`, exit 1 under 4.5 (text) or 3.
- `chat-send.mjs` — how long Deck stands still while a message is sent in a chat of hundreds (#158).
- `scan.mjs` — reads captures taken under another family (`--appearance`) and lists every computed colour
  that is one of Netrunner Dark's palette colours (pure black and white aside), every `url()` picture and
  every declared animation: `node scripts/visual/scan.mjs DIR [DIR…]`, exit 1 if any. Reads Netrunner's
  palette from `src/theme/themes/netrunner.ts`.
- `behaviour.mjs` — opens real dialogs in the stand-in and checks their behaviour (Esc, Enter once, busy,
  backdrop click / press, initial focus, the window's keydown listeners after closing, IME keys, the armed
  confirm's blur), and switches lexicon, theme and mode at run time (same tree-row node, an open palette keeps
  its rows, cursor and focus, an open context menu takes the new words), checks that roles Netrunner paints
  alike reach different consumers under the fixture (`role-split`), and that three rounds of theme, lexicon
  and mode switches leave every listener, observer, timer and theme subscriber count where it started
  (`switch-cycles`, with a terminal and with a chat). `tab-strip` drives 30 tabs (`?tabs=30`) in real time
  with the browser's own ResizeObserver, which the other tests replace:
  `node scripts/visual/behaviour.mjs --url http://localhost:PORT [--only name,name]`, exit 1 on a failure.

Only dependency: `playwright-core` (devDependency), driving the system Chrome at `/usr/bin/google-chrome`
(`--chrome PATH` or `CHROME_PATH` to change it). The scripts only talk to the URL: they never read the
served tree's `src/`.

## Run

Serve the tree to capture on a fixed port. **Always set `DECK_BUILD_COMMIT=visual`**: the build line at
the bottom right shows the commit (with `+` when the tree is dirty), which would otherwise differ between
the baseline and the working tree.

```sh
# baseline: the original commit, in its own worktree (once)
git -C /home/user/netrunner-deck worktree add /home/user/baseline 31c2e568476515ceba9a28f53facc9d2c3135304
cp -al /home/user/netrunner-deck/node_modules /home/user/baseline/node_modules   # hard links; a symlink makes Vite refuse /@fs files (403)
(cd /home/user/baseline && DECK_BUILD_COMMIT=visual npx vite --port 5301 --strictPort) &
node scripts/visual/capture.mjs --url http://localhost:5301 --out /home/user/vis/baseline --dpr 1,1.25

# the working tree, after a change (a fresh output directory each time; don't edit src/ while it runs: Vite reloads)
(cd /home/user/netrunner-deck && DECK_BUILD_COMMIT=visual npx vite --port 5302 --strictPort) &
rm -rf /home/user/vis/current
node scripts/visual/capture.mjs --url http://localhost:5302 --out /home/user/vis/current --dpr 1,1.25
node scripts/visual/compare.mjs /home/user/vis/baseline /home/user/vis/current --report /home/user/vis/report.md
```

`capture.mjs` options: `--dpr 1,1.25` (default), `--only name,name`, `--jobs 4` (parallel browser
contexts), `--list` (print the scenario names), `--scenarios FILE` (another scenario list),
`--appearance JSON` (merged into the stored `deck.appearance` after the scenario's own storage, before its
first load: e.g. `--appearance '{"theme":"plain-fixture","mode":"light","lexicon":"standard"}'` to see the
test fixture or another lexicon; such captures are for looking at, not for comparing with the Netrunner
baselines). It exits 1 if a scenario failed (after 3 attempts).
A full capture (121 scenarios × 2 DPRs = 242 captures; the four `prefs-appearance*` of #22 have no
v0.21.1 baseline, compare lists them as "only in NEW") takes about 3½ minutes with `--jobs 4` and
writes about 290 MB (PNGs 0.35–1 MB, styles.json ~0.85 MB on average, 1.5 MB at most).

`compare.mjs BASE NEW [--report out.md] [--diff-dir DIR] [--max-lines 60]` exits 0 only when every
capture is identical (pixels and styles) and none is missing on either side. It writes, into
`DIFF_DIR` (default `NEW/diff`), `<name>.diff.png` (differing pixels in red over a dimmed base) and
`<name>.styles-diff.txt` (every style difference); the report lists per capture the element counts,
elements added/removed, style differences and differing pixels with their bounding box, the most
frequent changes over all captures, and the first lines of each diff.

## Output

Per scenario and DPR:

- `<scenario>@<dpr>.png` — the 1440×900 CSS-px viewport at that DPR (so 1800×1125 at 1.25).
- `<scenario>@<dpr>.styles.json` — every element in DOM order (`head`, `script`, `style` left out):
  `k` stable key (`tag#id.class…:siblingIndex` path from `html`), `r` bounding rect, `s` computed style,
  `ps` computed style of `::before` / `::after` (when `content` is not `none`), `::marker`, `::placeholder`,
  `a` attributes that affect the look (`class`, `style`, `role`, `title`, `disabled`, `hidden`, `inert`,
  `aria-*`, `data-*`, SVG geometry…, plus `[value]`, `[checked]`, `[focused]`), `t` own direct text, `sc`
  scroll offsets. Every property starting with `--` is left out (custom properties are expected to change).
  To keep files small (~0.85 MB on average) the styles are delta-encoded losslessly: an element stores only the
  properties whose computed value differs from its parent's (the root stores all), a pseudo-element only
  those that differ from its host; `compare.mjs` rebuilds the full maps before comparing. The `title` of
  the build line ("built <date>") is masked.
- `capture.json` — per capture: ok / error, time, element count.

## Determinism

Two captures of the same tree must compare with zero differences. What makes that so:

- Playwright's fake clock, paused at 2026-01-15 10:00:00 UTC before navigation (`clock.pauseAt` alone:
  with `clock.install` first, the real milliseconds between the two calls became the origin of
  `performance.now()` and shifted timers against the 16 ms animation-frame grid from run to run); time
  only moves through `clock.runFor` in 100 ms chunks (2500 ms after load, 600 ms after each step unless
  the step says otherwise), so `Date`, timers, intervals and `requestAnimationFrame` (xterm, the stand-in's
  growing transcript, the clock, polling) run identically every time.
- `ResizeObserver` and `IntersectionObserver` are replaced by versions that deliver only between clock
  chunks (sizes computed from the computed style), and `scroll` events are held and re-dispatched there
  too: natively they arrive on real rendering frames, at a wall-clock moment. xterm's fit is path
  dependent (its cell height depends on the current row count), so that timing showed in the terminal.
- All declared font faces are loaded right after navigation, before the app's first timer runs (xterm
  measures its cell when it opens).
- `Math.random` replaced by a PRNG seeded from the scenario name (`Glitch`, quota bar glitches);
  `crypto.randomUUID` made sequential.
- Between chunks the harness waits in real time until no request is in flight and `document.fonts.ready`.
- The CDP animation timeline runs at playback rate 0 from before navigation; after every step each finite
  animation (Web Animations from `Reveal`, CSS transitions, one-shot CSS animations) is finished and each
  infinite one cancelled. The elements that carried an infinite animation are then rebuilt (`display:none`
  and back within one task, scroll offsets restored, focused elements left alone): a cancelled
  transform/opacity animation could leave a composited layer whose anti-aliasing depended on timing.
- A fresh browser context per scenario (empty localStorage, then the scenario's `storage`), fixed
  viewport, locale `en-US`, timezone UTC, sRGB, no GPU, no LCD text, scrollbars shown, caret hidden in
  the screenshot.
- A scenario whose step, `expect` or screenshot fails, or whose page had an error (`pageerror`, or
  Vite's `[vite] optimized dependencies changed`: a page caught in a dependency re-optimisation can run
  two copies of solid-js), is re-run from scratch (up to 3 attempts), so a wrong state is never
  written silently. Before the first scenario one throwaway page load warms the dev server (capture
  and behaviour); `optimizeDeps.include` in vite.config.ts pre-bundles every dependency the app imports.

Checked on the baseline: two full captures (115 scenarios × DPR 1 and 1.25 = 230) compare with zero
differences. `--scenarios FILE` runs another scenario list (same format), handy to test a single state.

Note: infinite animations are captured cancelled, i.e. in their element's un-animated style. Their
`animation-*` properties are still in the style dump, so a changed name, duration or timing shows; a
changed `@keyframes` body does not.

## Scenarios

`node scripts/visual/capture.mjs --list`. Groups:

- DECK panes: Claude terminal (xterm) fresh and grown, a shell, a split tab, a deck-server shell;
  headless chat: AskUserQuestion card (and hover), permission request, done, slash menu, typed draft,
  permission-mode menu, model menu, DAEMONS toggled, hover ABORT, sign-in card (`?signin`).
- Sidebar: wide (480 px), RUNS modes active / folded, IDENTITIES cards with quota bars, folded micro
  telemetry, unmanaged (stock Herdr), ACTIVITY MATRIX open / folded, several servers (`?xfer=1`), row
  hover, expanded tab group.
- Menus: pane, workspace, hover on a danger item, two-step CLOSE SPACE → CONFIRM?, COPY TO submenu,
  identity, server/scope menu, tab bar hover.
- Overlays and dialogs: COMMAND INTERFACE (plain, filtered, arrow keys, no match), IDENTITIES overlay
  (F1), NEW TAB, OPEN REPOSITORY (local, URL typed, remote node, cloning progress), NEW WORKTREE,
  rename prompt, COPY TO / MOVE TO for a branch and a repository, add identity, harness transfer.
- First run (`?servers=0`), offline node (`?servers=down`), legacy servers (`?servers=legacy`).
- QUICKHACKS: collapsed rail, SLOT wizard, EXECUTE, hover, COPY TO menu.
- LOADOUT: catalogue, item open, search, tag filter, new group, SYNC with one node and with two
  (`?xfer=1`), SYNC ALL picks, the sync confirmation, personal item menu.
- UPLINK: list, row hover, filtered to nothing. ARCHIVES: list, expanded worktree, RESTORE hover,
  DELETE REPO → CONFIRM, DELETE RUN → CONFIRM, filtered to nothing, a node whose archive errors
  (`?xfer=1`), new group prompt.
- DECK CONFIG: NODES (plain, several nodes, REMOVE MACHINE? armed, RESCAN in progress / disabled,
  ESTABLISH hover, offline, first run), CONNECTIONS (+ GitHub sign-in start and device code),
  KEY VAULT, COMMS, IDENTITIES, ALERTS, ICE, CYBERWARE, RIG CONTROL (current and `?rig=old`), UPDATES
  (plain and `?update=1` offers), ADD NODE dialog (empty, CHECKed with found servers, error).
- Update offer in the title bar (`?update=1`), hover on a view tab and on the gear, focus-visible
  (Tab key) on the deck tab, a view tab, the scope menu, the gear, DECK CONFIG, a dialog, a sidebar button.

## Known gaps (not reachable, or not covered, in the stand-in)

- DAEMONS panel with entries: the stand-in's headless session runs no sub-agents or background shells,
  so the panel has nothing to list (only the toggle state is captured).
- Chat with a transcript read from disk (`window.__deckTranscript` hook), images / thumbnails, the
  image zoom veil, the drag-and-drop "DROP TO ATTACH" veil, compacted context ("MEMORY DEFRAG").
- REBOOT dialog after a loadout sync and RIG CONTROL's reboot in progress; an update being installed.
- Running states of long jobs past their first moments (transfer / harness transfer progress and
  results, clone failing for a private repo, GitHub sign-in done).
- The action error toast in the title bar, notifications, sounds.
- The window drag / resize grips while dragging; text selection; native context menus.
- `@keyframes` bodies of infinite animations (see Determinism); mid-animation frames of anything.
- Anything Tauri-only (real window chrome, native dialogs) — the stand-in replaces it.
