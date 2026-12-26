#!/usr/bin/env node
// Prints the newest bot contract the deck-server of this checkout reads. The workflows put it into deck-server.json as
// `bot_contract`: a node learns from it that an offered build is too old for its bots (deck-constructs, release.rs).
import { readFileSync } from "node:fs";

const spec = readFileSync(new URL("../server/crates/deck-constructs/src/spec.rs", import.meta.url), "utf8");
const found = /^pub const NEWEST: u32 = (\d+);$/m.exec(spec);
if (!found) { console.error("no NEWEST in spec.rs"); process.exit(1); }
console.log(found[1]);
