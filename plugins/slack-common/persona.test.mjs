import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { pieces, restyle, restylePhrase, shield, unlike } from "./persona.mjs";

/** A model that answers with `change` of every block it is given. */
const model = (change) => {
  const ask = async (q) => {
    ask.asked.push(q);
    return JSON.stringify(Object.fromEntries(Object.entries(JSON.parse(q.prompt).blocks).map(([n, b]) => [n, change(b, n)])));
  };
  ask.asked = [];
  return ask;
};
const polite = model((b) => `Indeed, ${b}`);
const given = (ask) => Object.values(JSON.parse(ask.asked.at(-1).prompt).blocks).join("\n");

const REPORT = `# Nightly report

The import is done, 17 of 1 284 orders were skipped, see src/import.ts and \`npm test\`.
Ask <@U123> or read https://example.com/a?b=1.

- the first cause is an empty address
- [x] the second one is fixed

| step | s |
|---|---|
| load | 4 |

\`\`\`sql
SELECT the, words FROM t
\`\`\`
2026-12-24 10:00:01 worker started at once
Error: the connection was reset
    at read (net.js:10:2)
{"status": "all is well"}

> what the user said before

Probably the index helps too.
`;

describe("the persona of the bot", () => {
  it("gives the model prose only, and the rest comes out letter for letter", async () => {
    expect(pieces(REPORT).map((p) => p.lead + p.body).join("")).toBe(REPORT);
    const ask = model((b) => `Indeed, ${b}`);
    const { text, why, left } = await restyle(REPORT, "calm", ask);
    expect({ why, left }).toEqual({ why: null, left: [] });
    for (const never of ["SELECT", "worker started", "connection was reset", "net.js", "status", "| load", "user said", "src/import.ts", "npm test", "example.com", "U123"]) expect(given(ask)).not.toContain(never);
    expect(text).toBe(REPORT
      .replace("# Nightly", "# Indeed, Nightly")
      .replace("The import", "Indeed, The import")
      .replace("- the first", "- Indeed, the first")
      .replace("- [x] the second", "- [x] Indeed, the second")
      .replace("Probably", "Indeed, Probably"));
  });

  it("decides by what a block is, not by the message's length", async () => {
    const ask = model((b) => `Indeed, ${b}`);
    const long = Array.from({ length: 60 }, (_, i) => `This is paragraph ${i} of a long story, told at some length.`).join("\n\n");
    const { text } = await restyle(long, "calm", ask);
    // In parts, asked for at once, each block in one of them.
    expect(ask.asked).toHaveLength(6);
    expect(ask.asked.flatMap((q) => Object.keys(JSON.parse(q.prompt).blocks))).toEqual(Array.from({ length: 60 }, (_, i) => String(i + 1)));
    expect(text.match(/Indeed,/g)).toHaveLength(60);
    // One part without an answer: no message half in one voice, half in another.
    let n = 0;
    const once = async (q) => { if (++n === 3) throw new Error("late"); return ask(q); };
    expect(await restyle(long, "calm", once)).toEqual({ text: long, why: "late", left: [] });
  });

  it("asks nothing for a message without prose", async () => {
    const ask = model((b) => b);
    for (const text of ["```\nnpm run build and more\n```", "https://example.com/x", "Done", "[[verbatim]]Take this as it is.[[/verbatim]]", "<@U1> `a b c`"]) {
      expect((await restyle(text, "calm", ask)).text).toBe(text.replace(/\[\[\/?verbatim\]\]/g, ""));
    }
    expect(ask.asked).toEqual([]);
  });

  it("keeps a verbatim part, over blocks and code too, and never shows it to the model", async () => {
    const ask = model((b) => `Indeed, ${b}`);
    const { text } = await restyle("The text of the letter is [[verbatim]]Dear all, 5 of us\n\ncome `at 8`.[[/verbatim]] and that is it.", "calm", ask);
    expect(text).toBe("Indeed, The text of the letter is Dear all, 5 of us\n\ncome `at 8`. and that is it.");
    expect(given(ask)).not.toContain("Dear");
  });

  it("leaves a block plain when its facts, marks or form did not survive", async () => {
    const block = shield("Release v1.2.3 failed for 3 of 240 users, ask Anna or @bob today.");
    expect(block.kept).toEqual(["v1.2.3", "@bob"]);
    const why = (styled) => unlike(block, styled);
    expect(why("Alas, release ⟦1⟧ failed for 3 of 240 users; Anna or ⟦2⟧ knows.")).toBeNull();
    expect(why("Release ⟦1⟧ failed for 3 of 240 users, ask Anna.")).toMatch(/protected/);
    expect(why("Release ⟦1⟧ ⟦1⟧ failed for 3 of 240 users, ask Anna or ⟦2⟧.")).toMatch(/protected/);
    expect(why("Release ⟦1⟧ failed for 4 of 240 users, ask Anna or ⟦2⟧.")).toMatch(/number/);
    expect(why("Release ⟦1⟧ failed for some of 240 users, ask Anna or ⟦2⟧.")).toMatch(/number/);
    expect(why("Release ⟦1⟧ failed for 3 of 240 users, ask her or ⟦2⟧.")).toMatch(/name/);
    expect(why("Release ⟦1⟧ failed for 3 of 240 users, ask Anna or ⟦2⟧ on https://x.y.")).toMatch(/link/);
    expect(why("- Release ⟦1⟧ failed for 3 of 240 users, ask Anna or ⟦2⟧.")).toMatch(/structure/);
    expect(why("")).toMatch(/empty/);
    expect(why(null)).toMatch(/empty/);

    const text = "The first part went well for 5 people.\n\nThe second part needs a day.";
    const done = await restyle(text, "calm", model((b, n) => (n === "1" ? b.replace("5", "6") : `Indeed, ${b}`)));
    expect(done.text).toBe("The first part went well for 5 people.\n\nIndeed, The second part needs a day.");
    expect(done.left).toEqual([{ text: "The first part went well for 5 people.", why: "a number changed" }]);
  });

  it("a block the model leaves out stays, and one it was not given is not taken", async () => {
    const { text } = await restyle("All of this is dense.", "calm", async () => '```json\n{"7": "Something else entirely."}\n```');
    expect(text).toBe("All of this is dense.");
  });

  it("sends the plain text whole when the model fails, is late or talks", async () => {
    const text = "One thing is done.\n\nThe other thing waits [[verbatim]]as is[[/verbatim]] here.";
    const plain = text.replace(/\[\[\/?verbatim\]\]/g, "");
    expect(await restyle(text, "calm", async () => { throw new Error("no answer within 5 seconds"); })).toEqual({ text: plain, why: "no answer within 5 seconds", left: [] });
    for (const said of ["Of course, sir!", "[1]", ""]) expect(await restyle(text, "calm", async () => said)).toMatchObject({ text: plain, why: "the model's answer cannot be read" });
  });

  it("passes on what the user asked, above the persona", async () => {
    await restyle("This is the message.", "Always joke.", polite, { rules: "no jokes" });
    const { system, prompt } = polite.asked.at(-1);
    expect(JSON.parse(prompt).rules).toBe("no jokes");
    expect(system).toContain('"rules" come before the persona');
    expect(system.endsWith("<persona>\nAlways joke.\n</persona>")).toBe(true);
  });
});

describe("a fixed phrase", () => {
  let dir;
  beforeEach(() => { dir = mkdtempSync(join(tmpdir(), "deck-persona-")); });
  afterEach(() => rmSync(dir, { recursive: true, force: true }));

  it("is asked for once, until the persona, the language or the phrase changes", async () => {
    const ask = model((b) => `Indeed, ${b}`);
    const say = async (phrase, persona, lang) => { await restylePhrase(phrase, persona, ask, { dir, lang }); return ask.asked.length; };
    const PHRASE = "An agent waits for you.";
    expect(await say(PHRASE, "calm", "en")).toBe(1);
    expect(await say(PHRASE, "calm", "en")).toBe(1);
    expect((await restylePhrase(PHRASE, "calm", ask, { dir, lang: "en" })).text).toBe(`Indeed, ${PHRASE}`);
    expect(await say("An agent waits for you now.", "calm", "en")).toBe(2);
    expect(await say(PHRASE, "calm", "ru")).toBe(3);
    expect(await say(PHRASE, "loud", "en")).toBe(4);
    expect(await say(PHRASE, "loud", "en")).toBe(4);
  });

  it("that failed is asked for again", async () => {
    const PHRASE = "An agent waits for you.";
    expect((await restylePhrase(PHRASE, "calm", async () => { throw new Error("late"); }, { dir, lang: "en" })).why).toBe("late");
    expect((await restylePhrase(PHRASE, "calm", polite, { dir, lang: "en" })).text).toBe(`Indeed, ${PHRASE}`);
  });
});
