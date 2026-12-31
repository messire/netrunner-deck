/**
 * System Health inside TELEMETRY (#169) in the stand-in on made-up trouble (`?health=`, src/standin-health.ts).
 * No text of a lexicon in a selector: the same file serves every theme and lexicon.
 *
 *   node scripts/visual/capture.mjs --scenarios scripts/visual/scenarios-health.mjs --url http://localhost:PORT --out DIR --dpr 1 \
 *     --appearance '{"theme":"zen","mode":"light"}'
 */
export const FIXED_TIME = Date.UTC(2026, 11, 27, 12, 0, 0);
const LONG = "deck-server/a-session-with-a-name-that-goes-on";
const storage = { "deck.view": "telemetry", "deck.telemetry.view": "health", "deck.health.range": "15m" };
/** Down to what stands under the charts. */
const down = [{ scroll: ".telemetry", top: 2000 }];
const S = (name, kind, steps = [], o = {}) => ({ name: `health-${name}`, query: `?telemetry=nodes&health=${kind}`, storage: { ...storage, ...o.storage }, steps, expect: ".health" });
export const scenarios = [
  S("ok", "ok"),
  S("cpu", "cpu"),
  S("cpu-cursor", "cpu", [{ focus: ".hl-over" }, { press: "End" }, { press: "PageDown" }, { press: "PageDown" }]),
  S("swap", "swap"),
  S("disk", "disk"),
  S("queue", "queue"),
  S("handler", "handler", down),
  S("ui", "ui"),
  S("transport", "transport"),
  S("net", "net_here"),
  S("mixed", "mixed"),
  S("mixed-day", "mixed", [], { storage: { "deck.health.range": "24h" } }),
  S("mixed-week", "mixed", [], { storage: { "deck.health.range": "7d" } }),
  S("stale", "stale"),
  S("early", "early"),
  S("old", "old"),
  S("away", "away"),
  S("empty", "empty"),
  S("loading", "never"),
  S("error", "fail"),
  S("many", "many"),
  S("many-down", "many", down),
  S("detail", "cpu", [{ click: ".hl-detail" }]),
  { ...S("orchestrated", "ok"), query: "?health=cpu", storage: { ...storage, "deck.health.node": LONG } },
];
