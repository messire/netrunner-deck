import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { markdown, pieces, restyle, restylePhrase, shield, unlike } from "./persona.mjs";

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
    // One part without an answer does not take the voice from the others.
    let n = 0;
    const once = async (q) => { if (++n === 3) throw new Error("late"); return ask(q); };
    const some = await restyle(long, "calm", once);
    // The third part alone stays as it was written.
    expect(some.why).toBeNull();
    expect(new Set(some.left.map((l) => l.why))).toEqual(new Set(["late"]));
    for (const { text } of some.left) expect(some.text).not.toContain(`Indeed, ${text}`);
    expect(some.text).toContain("Indeed, ");
  });

  it("leaves a quote whole and code inside a list item, and goes on after them", async () => {
    const ask = model((b) => `Indeed, ${b}`);
    const KEPT = "> This is the quoted original.\nThis is still in that quote.\n\n- ```sh\n  echo some important text\n  ```\n1. ~~~\n   more of the code\n   ~~~\n";
    const { text, left } = await restyle(`${KEPT}- an item after it\n\n\`\`\`npm test\`\`\` is what I ran.`, "calm", ask);
    expect(text).toBe(`${KEPT}- Indeed, an item after it\n\nIndeed, \`\`\`npm test\`\`\` is what I ran.`);
    expect(left).toEqual([]);
  });

  it.each([
    ["The temperature is -5 degrees.", "-5", "5"],
    ["The answer took <5 tries.", "<5", "5"],
    ["Please keep the -i option enabled.", "-i", "-f"],
    ["It took 30 ms on average.", "ms", "s"],
    ["The disk is 80 % full.", " %", ""],
    ["The service costs $50 each month.", "$", "€"],
    ["The bill came to -£1,200.50 this year.", "£", "$"],
    ["The bonus is paid in $ only.", "$", "€"],
    ["Файл занял 12 ГБ на диске.", "ГБ", "МБ"],
  ])("a sign, a unit and a short option stay: %s", async (plain, from, to) => {
    expect((await restyle(plain, "calm", model((b) => `Indeed, ${b}`))).text).toBe(`Indeed, ${plain}`);
    const swap = model((b) => b.replace(from, to));
    expect((await restyle(plain, "calm", swap)).text).toBe(plain);
  });

  it.each([
    "[the article](https://example.com/wiki/Function_(mathematics))",
    "[the [old] one](https://example.com/a \"a title\")",
    "[it](<https://example.com/a b>)",
    "https://example.com/wiki/Function_(mathematics)",
    "[the guide][setup]",
    "[setup][]",
    "[setup]",
    "\"no route to the host\"",
    "«нет места на диске»",
  ])("a link and a quotation are kept whole: %s", (link) => {
    expect(shield(`Please see (${link}), it helps.`)).toEqual({ kept: [link], text: "Please see (⟦1⟧), it helps." });
  });

  it("a hyphen inside a word is no option", () => {
    expect(shield("A well-known, long-running job of 3 rows").kept).toEqual([]);
  });

  it("leaves a table alone, with outer bars or without", async () => {
    const ask = model((b) => `Indeed, ${b}`);
    const TABLE = "Service | Current status\n--- | ---\nWorker queue | Running normally\nThe last one without a bar\n";
    expect((await restyle(`${TABLE}\nAll of it is well.`, "calm", ask)).text).toBe(`${TABLE}\nIndeed, All of it is well.`);
    expect(given(ask)).toBe("All of it is well.");
  });

  it("gets the circumstances as facts, and may use the names in them", async () => {
    const context = { ownerDisplayName: "Ann 007", recipientDisplayName: null, isFirstBotMessageInThread: true };
    const ask = model((b) => `I write for Ann 007. ${b}`);
    const { text, left } = await restyle("The report has 3 rows.", "calm", ask, { context });
    expect({ text, left }).toEqual({ text: "I write for Ann 007. The report has 3 rows.", left: [] });
    expect(JSON.parse(ask.asked[0].prompt).context).toEqual(context);
    expect((await restyle("The report has 3 rows.", "calm", ask)).left[0].why).toBe("a number changed");
    // What to do with them is the persona's business: no word of it in the frame.
    expect(ask.asked[0].system).toContain("only the persona decides");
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

  it("lets a paragraph end in a signature of its own line, a list item or a heading not", async () => {
    const ask = model((b) => `${b}\n\nYours, the bot`);
    expect((await restyle("It is all done.", "calm", ask)).text).toBe("It is all done.\n\nYours, the bot");
    for (const text of ["- one thing is done", "# The whole report"]) expect(await restyle(text, "calm", ask)).toMatchObject({ text, left: [{ why: "the structure changed" }] });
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

  it("a paragraph that begins with a mention or a link is prose, a record is not", () => {
    const prose = (line) => pieces(line).some((p) => p.prose);
    for (const line of ["<@U1> the fix is in, please look.", "<https://a.example/x|PR 5> is ready to read.", "[PR 5](https://a.example/x) is ready to read.", "- <@U1> looks at it"]) expect([line, prose(line)]).toEqual([line, true]);
    for (const line of ["<div class=a>some text here</div>", "[1, 2, 3] some values", "[INFO] server is up", "{ a: some value }"]) expect([line, prose(line)]).toEqual([line, false]);
  });

  it("reads an answer whose strings hold bare line breaks or quotes", async () => {
    const said = (answer) => restyle("One thing is done.\n\nThe other thing waits.", "calm", async () => answer);
    expect(await said('{"1": "At your service.\n\nOne thing is done.", "2": "The "other\\" thing waits."}'))
      .toEqual({ text: 'At your service.\n\nOne thing is done.\n\nThe "other" thing waits.', why: null, left: [] });
  });

  it("takes a single block that came without JSON, when its marks are there", async () => {
    const text = "<@U1> the fix is in, please look.";
    expect(await restyle(text, "calm", async () => "At your service.\n\n⟦1⟧, the fix is in, pray look.")).toEqual({ text: "At your service.\n\n<@U1>, the fix is in, pray look.", why: null, left: [] });
    expect((await restyle(text, "calm", async () => "Of course, sir!")).text).toBe(text);
  });

  it("asks for each point of a list with • by itself", () => {
    expect(pieces("Three ways:\n• the first one\n• the second one\n").filter((p) => p.prose).map((p) => p.lead + p.body)).toEqual(["Three ways:", "• the first one", "• the second one"]);
  });

  it("passes on what the user asked, above the persona", async () => {
    await restyle("This is the message.", "Always joke.", polite, { rules: "no jokes" });
    const { system, prompt } = polite.asked.at(-1);
    expect(JSON.parse(prompt).rules).toBe("no jokes");
    expect(system).toContain('"rules" come before the persona');
    expect(system.endsWith("<persona>\nAlways joke.\n</persona>")).toBe(true);
  });
});

describe("Slack's own markup", () => {
  it("becomes Markdown when the text has no bold of its own", () => {
    expect(markdown("*Plan*: 2 * 3 and a*b*c\n* one\n* two *big* things, <https://a.example/x|the PR>")).toBe("**Plan**: 2 * 3 and a*b*c\n* one\n* two **big** things, [the PR](https://a.example/x)");
    expect(markdown("*so* and `*code*`\n```\n*raw*\n```\n[[verbatim]]*as is*[[/verbatim]] <@U1> <https://a.example>")).toBe("**so** and `*code*`\n```\n*raw*\n```\n[[verbatim]]*as is*[[/verbatim]] <@U1> <https://a.example>");
  });

  it("stays as it is in every form of code", () => {
    for (const code of ["- ```sh\n  echo \"*foo*\"\n  ```", "Run it:\n\n    echo *foo* now\n", "See ``a ` *foo* b`` there.", "~~~\n*foo*\n~~~", "In `a [[verbatim]]*b*[[/verbatim]]` it is."]) expect(markdown(code)).toBe(code);
  });

  it("leaves the asterisks of addresses and patterns", () => {
    const text = "Get [the build](https://a.example/*latest*/build), src/*.ts and lib/*.js, *.md,*.txt too, or *.md and src/*";
    expect(markdown(text)).toBe(text);
    expect(markdown("*see <https://a.example/*x*/y|it>* or *https://a.example/z*.")).toBe("**see [it](https://a.example/*x*/y)** or **https://a.example/z**.");
  });

  it("stays when the text is Markdown", () => {
    const text = "**Plan** with *care*, ***both***";
    expect(markdown(text)).toBe(text);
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
    const to = async (context) => { await restylePhrase(PHRASE, "loud", ask, { dir, lang: "en", context }); return ask.asked.length; };
    expect(await to({ isOwnerRecipient: true })).toBe(5);
    expect(await to({ isOwnerRecipient: false })).toBe(6);
    expect(await to({ isOwnerRecipient: true })).toBe(6);
  });

  it("that failed is asked for again", async () => {
    const PHRASE = "An agent waits for you.";
    expect((await restylePhrase(PHRASE, "calm", async () => { throw new Error("late"); }, { dir, lang: "en" })).why).toBe("late");
    expect((await restylePhrase(PHRASE, "calm", polite, { dir, lang: "en" })).text).toBe(`Indeed, ${PHRASE}`);
  });
});
