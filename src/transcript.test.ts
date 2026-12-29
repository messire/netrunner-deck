import { describe, expect, it } from "vitest";
import { ChatBuilder, backgroundTasks, buildChat, fmtDuration, fmtTokens, maybeSilent, meterText, parseLine, spoken, toolSummary, turnFooters, readAgent, readUser, withQuotes } from "./transcript";
import { wholeText } from "./elided";

const line = (o: unknown) => JSON.stringify(o);

describe("parseLine", () => {
  it("user prompt as a string, and as text parts with images", () => {
    expect(parseLine(line({ type: "user", uuid: "u1", timestamp: "2026-11-16T10:00:00.000Z", message: { role: "user", content: "почини X" } })))
      .toEqual([{ kind: "user", uuid: "u1", ts: Date.parse("2026-11-16T10:00:00.000Z"), text: "почини X", images: [] }]);
    const parts = parseLine(line({ type: "user", uuid: "u2", message: { content: [{ type: "text", text: "see" }, { type: "image", source: { type: "base64", media_type: "image/png", data: "AAAA" } }] } }));
    expect(parts).toMatchObject([{ kind: "user", text: "see", images: ["data:image/png;base64,AAAA"] }]);
  });
  it("tool results come from user lines, with error flag and array content", () => {
    const b = parseLine(line({ type: "user", uuid: "u3", message: { content: [{ type: "tool_result", tool_use_id: "t1", content: [{ type: "text", text: "ok" }], is_error: true }] } }));
    expect(b).toEqual([{ kind: "tool_result", uuid: "u3", ts: 0, toolUseId: "t1", text: "ok", isError: true }]);
  });
  it("assistant text, thinking summary and tool_use blocks; empty thinking is dropped", () => {
    const b = parseLine(line({ type: "assistant", uuid: "a1", message: { id: "m1", content: [{ type: "thinking", thinking: " Проверяю конфиг. " }, { type: "thinking", thinking: "", signature: "sig" }, { type: "text", text: "Готово." }, { type: "tool_use", id: "t2", name: "Bash", input: { command: "ls", description: "List" } }] } }));
    expect(b).toEqual([
      { kind: "assistant", uuid: "a1", ts: 0, msgId: "m1", text: "Проверяю конфиг.", summary: true },
      { kind: "assistant", uuid: "a1", ts: 0, msgId: "m1", text: "Готово." },
      { kind: "tool_use", uuid: "a1", ts: 0, msgId: "m1", id: "t2", name: "Bash", input: { command: "ls", description: "List" } },
    ]);
  });
  it("system notes and the session title; bookkeeping, sidechain and meta lines are ignored", () => {
    expect(parseLine(line({ type: "system", subtype: "away_summary", content: "Делаю X", uuid: "s1" }))).toMatchObject([{ kind: "system", subtype: "away_summary", text: "Делаю X" }]);
    expect(parseLine(line({ type: "ai-title", title: "Build monitor" }))).toMatchObject([{ kind: "title", text: "Build monitor" }]);
    expect(parseLine(line({ type: "api-request-blob", message: { content: [{ type: "text", text: "huge" }] } }))).toEqual([]);
    // What deck-server writes into a chat itself is a note, not the user's message.
    expect(parseLine(line({ type: "user", uuid: "d1", message: { content: "[deck:worker-events] w1:p2 [api] turn 1 completed (event w1:p2/9-1/6); w1:p3 turn 2 waits for the user (event w1:p3/9-2/4). Read a turn with: deck-server work result ID --turn N" } })))
      .toEqual([
        { kind: "report", uuid: "d1", ts: 0, mid: false, note: { event: "w1:p2/9-1/6", worker: "w1:p2", label: "api", turn: 1, what: "completed" } },
        { kind: "report", uuid: "d1", ts: 0, mid: false, note: { event: "w1:p3/9-2/4", worker: "w1:p3", label: "", turn: 2, what: "blocked" } },
      ]);
    // A task's step that shares the line with them is said too, once.
    const step = "task t1/fix needs a look: deck-server task show t1/fix (event t1/fix/2)";
    for (const both of [`${step}; w1:p2 [api] turn 1 completed (event a/1)`, `w1:p2 [api] turn 1 completed (event a/1); ${step}`]) {
      expect(parseLine(line({ type: "user", uuid: "d4", message: { content: `[deck:worker-events] ${both}. Read a turn with: deck-server work result ID --turn N` } })))
        .toMatchObject([{ kind: "report", note: { worker: "w1:p2" } }, { kind: "system", subtype: "workers", text: step }]);
    }
    // A signal in words this Deck does not know stays readable.
    expect(parseLine(line({ type: "user", uuid: "d3", message: { content: "[deck:worker-events] something new" } }))).toMatchObject([{ kind: "system", subtype: "workers", text: "something new" }]);
    expect(parseLine(line({ type: "user", uuid: "d2", message: { content: [{ type: "text", text: "[deck:from MAIN session w1:p1] shared finding" }] } })))
      .toMatchObject([{ kind: "system", subtype: "from MAIN session w1:p1", text: "shared finding" }]);
    expect(parseLine(line({ type: "user", isSidechain: true, message: { content: "sub" } }))).toEqual([]);
    expect(parseLine(line({ type: "user", isMeta: true, message: { content: "meta" } }))).toEqual([]);
    expect(parseLine(line({ type: "user", message: { content: "<local-command-stdout>x</local-command-stdout>" } }))).toEqual([]);
    expect(parseLine(line({ type: "user", uuid: "c1", message: { content: "<command-message>weekly-report</command-message><command-name>/weekly-report</command-name><command-args>7d</command-args>" } })))
      .toMatchObject([{ kind: "user", text: "/weekly-report 7d" }]);
    expect(parseLine(line({ type: "user", uuid: "c2", message: { content: [{ type: "text", text: "<command-name>compact</command-name>" }] } }))).toMatchObject([{ kind: "user", text: "/compact" }]);
    expect(parseLine("not json")).toEqual([]);
    expect(parseLine(line({ type: "user", uuid: "c1", message: { content: "This session is being continued from a previous conversation that ran out of context. The summary…" } }))).toMatchObject([{ kind: "compact", uuid: "c1" }]);
  });
});

describe("toolSummary", () => {
  it("picks the human line per tool", () => {
    expect(toolSummary("Bash", { command: "git status\ngit log", description: "Show status" })).toBe("Show status");
    expect(toolSummary("Bash", { command: "git status\ngit log" })).toBe("git status");
    expect(toolSummary("Read", { file_path: "C:\\x\\a.rs" })).toBe("C:\\x\\a.rs");
    expect(toolSummary("Grep", { pattern: "foo", path: "src" })).toBe("foo in src");
    expect(toolSummary("Skill", { skill: "some-skill" })).toBe("some-skill");
    expect(toolSummary("mcp__slack__send", { channel: "#general", text: "hi" })).toBe("#general");
  });
});

describe("buildChat", () => {
  const blocks = [
    ...parseLine(line({ type: "ai-title", title: "T" })),
    ...parseLine(line({ type: "user", uuid: "u1", timestamp: 1, message: { content: "do it" } })),
    ...parseLine(line({ type: "assistant", uuid: "a1", timestamp: 2, message: { id: "m1", content: [{ type: "text", text: "Starting." }] } })),
    ...parseLine(line({ type: "assistant", uuid: "a2", timestamp: 3, message: { id: "m1", content: [{ type: "tool_use", id: "t1", name: "Bash", input: { command: "ls" } }] } })),
    ...parseLine(line({ type: "assistant", uuid: "a3", timestamp: 4, message: { id: "m1", content: [{ type: "tool_use", id: "t2", name: "Read", input: { file_path: "f" } }] } })),
    ...parseLine(line({ type: "user", uuid: "u2", timestamp: 5, message: { content: [{ type: "tool_result", tool_use_id: "t1", content: "a\nb" }] } })),
    ...parseLine(line({ type: "assistant", uuid: "a4", timestamp: 6, message: { id: "m2", content: [{ type: "text", text: "Done." }] } })),
    ...parseLine(line({ type: "assistant", uuid: "a5", timestamp: 7, message: { id: "m2", content: [{ type: "text", text: "Next?" }] } })),
    ...parseLine(line({ type: "system", uuid: "s1", timestamp: 8, subtype: "away_summary", content: "note" })),
  ];
  it("folds blocks into user / assistant / tools / system items", () => {
    const chat = buildChat(blocks);
    expect(chat.title).toBe("T");
    expect(chat.items.map((i) => i.kind)).toEqual(["user", "assistant", "tools", "assistant", "system"]);
    const tools = chat.items[2];
    if (tools.kind !== "tools") throw new Error("expected tools");
    expect(tools.calls.map((c) => [c.name, c.summary, c.result])).toEqual([["Bash", "ls", "a\nb"], ["Read", "f", undefined]]);
    expect(chat.pendingTools).toBe(1);
    const last = chat.items[3];
    if (last.kind !== "assistant") throw new Error("expected assistant");
    expect(last.text).toBe("Done.\n\nNext?");
  });
  it("a tool result arriving after other items still lands on its call", () => {
    const chat = buildChat([...blocks, ...parseLine(line({ type: "user", uuid: "u9", timestamp: 9, message: { content: [{ type: "tool_result", tool_use_id: "t2", content: "late", is_error: true }] } }))]);
    const tools = chat.items[2];
    if (tools.kind !== "tools") throw new Error("expected tools");
    expect(tools.calls[1]).toMatchObject({ result: "late", isError: true });
    expect(chat.pendingTools).toBe(0);
  });
});

describe("backgroundTasks", () => {
  it("lists pending Agent calls and background shells, with their descriptions", () => {
    const chat = buildChat([
      ...parseLine(line({ type: "assistant", uuid: "a1", timestamp: 1, message: { id: "m1", content: [{ type: "tool_use", id: "t1", name: "Agent", input: { description: "Разбираю JSON логов", prompt: "…", subagent_type: "general-purpose", run_in_background: true } }] } })),
      ...parseLine(line({ type: "assistant", uuid: "a2", timestamp: 2, message: { id: "m1", content: [{ type: "tool_use", id: "t2", name: "Bash", input: { command: "npm start", run_in_background: true } }] } })),
      ...parseLine(line({ type: "assistant", uuid: "a3", timestamp: 3, message: { id: "m1", content: [{ type: "tool_use", id: "t3", name: "Agent", input: { description: "done one" } }] } })),
      ...parseLine(line({ type: "assistant", uuid: "a4", timestamp: 3, message: { id: "m1", content: [{ type: "tool_use", id: "t4", name: "Bash", input: { command: "ls" } }] } })),
      ...parseLine(line({ type: "user", uuid: "u1", timestamp: 4, message: { content: [{ type: "tool_result", tool_use_id: "t3", content: "ok" }] } })),
    ]);
    expect(backgroundTasks(chat.items)).toEqual([
      { id: "t1", kind: "agent", label: "Разбираю JSON логов", since: 1, detail: "general-purpose" },
      { id: "t2", kind: "shell", label: "npm start", since: 2, detail: undefined },
    ]);
  });
});

describe("turnFooters", () => {
  it("one footer per answered turn, after its last item, with the time the agent took", () => {
    const chat = buildChat([
      ...parseLine(line({ type: "user", uuid: "u1", timestamp: 1000, message: { content: "q1" } })),
      ...parseLine(line({ type: "assistant", uuid: "a1", timestamp: 4000, message: { id: "m1", content: [{ type: "tool_use", id: "t1", name: "Bash", input: { command: "ls" } }] } })),
      ...parseLine(line({ type: "user", uuid: "r1", timestamp: 9000, message: { content: [{ type: "tool_result", tool_use_id: "t1", content: "ok" }] } })),
      ...parseLine(line({ type: "assistant", uuid: "a2", timestamp: 14000, message: { id: "m2", content: [{ type: "text", text: "done" }] } })),
      ...parseLine(line({ type: "user", uuid: "u2", timestamp: 20000, message: { content: "q2" } })),
    ]);
    const f = turnFooters(chat.items);
    expect([...f.entries()]).toEqual([[2, { start: 1000, end: 14000, ms: 13000, lastIndex: 2, open: false }]]);
    expect(fmtDuration(13000)).toBe("13s");
    expect(fmtDuration(125000)).toBe("2m 05s");
    expect(fmtDuration(4330000)).toBe("1h 12m");
  });
});

describe("ChatBuilder (incremental)", () => {
  it("keeps untouched items by identity and replaces only the ones that changed", () => {
    const b = new ChatBuilder();
    b.push(parseLine(line({ type: "user", uuid: "u1", timestamp: 1, message: { content: "q" } })));
    b.push(parseLine(line({ type: "assistant", uuid: "a1", timestamp: 2, message: { id: "m1", content: [{ type: "tool_use", id: "t1", name: "Bash", input: { command: "ls" } }] } })));
    const s1 = b.state();
    const [user1, tools1] = s1.items;
    expect(s1.pendingTools).toBe(1);
    b.push(parseLine(line({ type: "user", uuid: "r1", timestamp: 3, message: { content: [{ type: "tool_result", tool_use_id: "t1", content: "ok" }] } })));
    b.push(parseLine(line({ type: "assistant", uuid: "a2", timestamp: 4, message: { id: "m2", content: [{ type: "text", text: "done" }] } })));
    const s2 = b.state();
    expect(s2.items[0]).toBe(user1);          // untouched: same object
    expect(s2.items[1]).not.toBe(tools1);     // its call got a result: fresh object
    expect(s2.items[1].kind === "tools" && s2.items[1].calls[0].result).toBe("ok");
    expect(s2.pendingTools).toBe(0);
    expect(s2.items[2]).toMatchObject({ kind: "assistant", text: "done" });
    // a later result for a call in a replaced card still lands
    b.push(parseLine(line({ type: "assistant", uuid: "a3", timestamp: 5, message: { id: "m2", content: [{ type: "tool_use", id: "t2", name: "Read", input: { file_path: "f" } }] } })));
    b.state();
    b.push(parseLine(line({ type: "user", uuid: "r2", timestamp: 6, message: { content: [{ type: "tool_result", tool_use_id: "t2", content: "late", is_error: true }] } })));
    const s3 = b.state();
    expect(s3.items[3].kind === "tools" && s3.items[3].calls[0]).toMatchObject({ result: "late", isError: true });
    expect(buildChat([])).toEqual({ items: [], title: null, pendingTools: 0, taskNotes: [], forks: 0 });
  });
});

describe("thinking summaries", () => {
  it("each summary is its own bubble between tool runs, never merged with the reply text", () => {
    const s = buildChat([
      ...parseLine(line({ type: "user", uuid: "u1", timestamp: 1, message: { content: "go" } })),
      ...parseLine(line({ type: "assistant", uuid: "a1", timestamp: 2, message: { id: "m1", content: [{ type: "tool_use", id: "t1", name: "Bash", input: { command: "ls" } }] } })),
      ...parseLine(line({ type: "assistant", uuid: "a2", timestamp: 3, message: { id: "m2", content: [{ type: "thinking", thinking: "Сначала выясняю X." }] } })),
      ...parseLine(line({ type: "assistant", uuid: "a3", timestamp: 4, message: { id: "m2", content: [{ type: "tool_use", id: "t2", name: "Bash", input: { command: "pwd" } }] } })),
      ...parseLine(line({ type: "assistant", uuid: "a4", timestamp: 5, message: { id: "m3", content: [{ type: "thinking", thinking: "Почти готово." }] } })),
      ...parseLine(line({ type: "assistant", uuid: "a5", timestamp: 6, message: { id: "m3", content: [{ type: "text", text: "Готово." }] } })),
    ]);
    expect(s.items.map((i) => [i.kind, i.kind === "assistant" ? `${i.summary ? "~" : ""}${i.text}` : ""])).toEqual([
      ["user", ""], ["tools", ""], ["assistant", "~Сначала выясняю X."], ["tools", ""], ["assistant", "~Почти готово."], ["assistant", "Готово."],
    ]);
    expect(new Set(s.items.map((i) => i.key)).size).toBe(s.items.length);
  });
});

describe("turn meter (ADR 0007)", () => {
  it("keeps the context of a turn's last main-thread call", () => {
    const usage = (input: number, cached: number) => ({ input_tokens: input, cache_read_input_tokens: cached, cache_creation_input_tokens: 0 });
    const lines = [
      line({ type: "user", uuid: "u1", timestamp: 1000, message: { content: "go" } }),
      line({ type: "assistant", uuid: "a1", timestamp: 2000, message: { id: "m1", content: [{ type: "tool_use", id: "t1", name: "Bash", input: { command: "ls" } }], usage: usage(10, 30_000) } }),
      line({ type: "assistant", uuid: "s1", timestamp: 2500, isSidechain: true, message: { id: "m9", content: [{ type: "text", text: "sub" }], usage: usage(1, 90_000) } }),
      line({ type: "assistant", uuid: "a2", timestamp: 3000, message: { id: "m2", content: [{ type: "text", text: "done" }], usage: usage(5, 45_000) } }),
    ];
    const chat = buildChat(lines.flatMap(parseLine));
    const turns = [...turnFooters(chat.items).values()];
    expect(turns).toHaveLength(1);
    expect(turns[0].ctx).toBe(45_005);
  });
  it("formats the meter", () => {
    expect(meterText(45_005, 200_000, 41.6)).toBe("ctx 45k/200k · 5h 42%");
    expect(meterText(1_200_000, 1_000_000, null)).toBe("ctx 1.2M/1M");
    expect(meterText(undefined, 200_000, null)).toBe("");
    expect(fmtTokens(999)).toBe("1k");
  });
});

describe("queued messages and edited messages (branches)", () => {
  const L = (o: Record<string, unknown>) => JSON.stringify({ timestamp: "2026-12-17T21:17:28.000Z", ...o });
  const user = (uuid: string, parentUuid: string | null, text: string) => L({ type: "user", uuid, parentUuid, message: { role: "user", content: text } });
  const reply = (uuid: string, parentUuid: string, id: string, text: string) => L({ type: "assistant", uuid, parentUuid, message: { id, role: "assistant", content: [{ type: "text", text }] } });
  const tool = (uuid: string, parentUuid: string, id: string) => L({ type: "assistant", uuid, parentUuid, message: { id: `m${id}`, role: "assistant", content: [{ type: "tool_use", id, name: "Bash", input: { command: "ping" } }] } });
  const result = (uuid: string, parentUuid: string, id: string) => L({ type: "user", uuid, parentUuid, message: { role: "user", content: [{ type: "tool_result", tool_use_id: id, content: "ok" }] } });
  const chat = (lines: string[]) => buildChat(lines.flatMap(parseLine));

  it("shows a message sent during the turn (queued command)", () => {
    const line = L({ type: "attachment", uuid: "q1", parentUuid: "snap", attachment: { type: "queued_command", prompt: "also say BANANA", source_uuid: "e1" } });
    const blocks = parseLine(line);
    expect(blocks).toMatchObject([{ kind: "user", text: "also say BANANA" }]);
    // Its line has an id of its own; the message is known by the one it was sent with.
    const b = new ChatBuilder(); b.push(blocks);
    expect([b.state().items[0], b.has("e1"), b.has("q1")]).toMatchObject([{ key: "q1", sent: "e1" }, true, true]);
    expect(parseLine(L({ type: "attachment", uuid: "x", attachment: { type: "file" } }))).toEqual([]);
    expect(parseLine(L({ type: "queue-operation", operation: "enqueue", content: "also say BANANA" }))).toEqual([]);
  });

  it("drops the old branch when the conversation went back to an earlier message", () => {
    const old = [
      user("u1", null, "ping it"),
      tool("a1", "u1", "t1"),
      result("r1", "a1", "t1"),
      L({ type: "attachment", uuid: "q1", parentUuid: "r1", attachment: { type: "queued_command", prompt: "also BANANA" } }),
      reply("a2", "q1", "m2", "Done. BANANA."),
    ];
    expect(chat(old).items.map((i) => i.kind)).toEqual(["user", "tools", "user", "assistant"]);
    const after = chat([...old, user("u2", "a1", "say CHERRY"), reply("a3", "u2", "m3", "CHERRY")]);
    expect(after.items.map((i) => (i.kind === "user" || i.kind === "assistant" ? i.text : i.kind))).toEqual(["ping it", "tools", "say CHERRY", "CHERRY"]);
    expect(after.forks).toBe(1);
  });

  it("drops the old branch fed a line at a time too", () => {
    const b = new ChatBuilder();
    for (const l of [user("u1", null, "one"), reply("a1", "u1", "m1", "first"), user("u2", "a1", "two"), reply("a2", "u2", "m2", "second")]) b.push(parseLine(l));
    expect(b.state().items).toHaveLength(4);
    b.push(parseLine(user("u3", "a1", "two, better")));
    const s = b.state();
    expect(s.items.map((i) => (i.kind === "user" || i.kind === "assistant" ? i.text : ""))).toEqual(["one", "first", "two, better"]);
  });

  it("keeps an ordinary conversation whole", () => {
    const lines = [
      user("u1", null, "one"),
      reply("a1", "u1", "m1", "first"),
      L({ type: "system", uuid: "s1", parentUuid: "a1", subtype: "turn_duration" }),
      user("u2", "s1", "two"),
      tool("a2", "u2", "t2"),
      L({ type: "user", uuid: "r2", parentUuid: "a2", message: { role: "user", content: [{ type: "tool_result", tool_use_id: "t2", content: "ok" }, { type: "text", text: "and a note" }] } }),
      reply("a3", "r2", "m3", "done"),
    ];
    const s = chat(lines);
    expect(s.forks).toBe(0);
    expect(s.items.map((i) => i.kind)).toEqual(["user", "assistant", "user", "tools", "user", "assistant"]);
  });

  it("knows where an edit of each message goes back to", () => {
    const s = chat([user("u1", null, "one"), reply("a1", "u1", "m1", "first"), L({ type: "system", uuid: "s1", parentUuid: "a1" }), user("u2", "s1", "two")]);
    const users = s.items.filter((i) => i.kind === "user");
    expect(users.map((u) => (u.kind === "user" ? u.at : undefined))).toEqual([null, "a1"]);
  });
});

describe("a MAIN with nothing to add to a report", () => {
  const TAG = "[deck:nothing-to-add]";
  const says = (id: string, text: string) => parseLine(JSON.stringify({ type: "assistant", uuid: id, timestamp: "2026-12-23T00:00:00Z", message: { id, content: [{ type: "text", text }] } }));
  it("shows no message, and the next one as usual", () => {
    expect(buildChat([...says("1", TAG), ...says("2", "Нужно решение.")]).items.map((i) => i.kind === "assistant" && i.text)).toEqual(["Нужно решение."]);
  });
  it("loses only the mark when it said something after all", () => {
    expect(spoken(`Два отчёта спорят.\n\n${TAG}\n`)).toBe("Два отчёта спорят.");
    expect(spoken(`The mark ${TAG} is hidden by Deck.`)).toContain(TAG);
  });
  it("is not shown while it is being written", () => {
    expect(["[", "[deck:not", TAG].every(maybeSilent)).toBe(true);
    expect(maybeSilent("") || maybeSilent("[1] first")).toBe(false);
  });
});

describe("a message of the user that no block is made of", () => {
  const has = (o: Record<string, unknown>, id: string) => { const b = new ChatBuilder(); b.push(parseLine(line(o))); return [b.has(id), b.state().items.length]; };
  const said = (content: unknown) => ({ type: "user", uuid: "u1", message: { role: "user", content } });
  it("is known to be there", () => {
    const image = { type: "image", source: { type: "base64", media_type: "image/png", data: "AA" } };
    const queued = { type: "attachment", uuid: "q1", attachment: { type: "queued_command", source_uuid: "e1", prompt: [image] } };
    expect(has(queued, "e1")).toEqual([true, 0]);
    expect(has(said("<b>bold</b> words"), "u1")).toEqual([true, 0]);
    const note = "look: <task-notification><task-id>t</task-id><status>completed</status></task-notification>";
    expect(has(said(note), "u1")).toEqual([true, 0]);
    expect(has({ ...queued, attachment: { ...queued.attachment, prompt: note } }, "e1")).toEqual([true, 1]);
  });
  it("one that is shown is said once", () => {
    expect(parseLine(line(said("go"))).map((b) => b.kind)).toEqual(["user"]);
    expect(parseLine(line({ ...said("go"), isMeta: true }))).toEqual([]);
  });
});

describe("an answer whose text was left out (#145)", () => {
  const head = "[deck:reply-to message by=user] The user refers to this:\n";
  const long = "w ".repeat(20_000);
  const load = async (raw: string) => {
    const [it_] = buildChat(parseLine(JSON.stringify({ type: "user", uuid: "u", message: { content: { deck_elided: { offset: 7, bytes: raw.length, kind: "text", head: raw.slice(0, 512) } } } }))).items;
    if (it_.kind !== "user") throw new Error("not the user's");
    return { it: it_, read: readUser(await wholeText(it_.text, async () => raw)) };
  };
  it("a quote that ends in the known beginning is not lost, nor any word after it", async () => {
    const { it: i, read } = await load(`${head}> short\n\n${long}end`);
    expect([i.reply?.quote, read.text]).toEqual(["short", `${long}end`]);
  });
  it("a quote that goes on, and a file list, are taken off once it is loaded", async () => {
    const { it: i, read } = await load(`${head}> ${long}q\n\nmine\n\n[Attached files]\n- /up/a.txt`);
    expect(i.reply).toBeUndefined();
    expect(read).toMatchObject({ text: "mine", files: ["/up/a.txt"], reply: { quote: `${long}q`, by: "user" } });
  });
  it("the agent's words come without Deck's marks", () => expect(readAgent("[deck:note]\nshort\n[deck:details]\nrest\n[deck:nothing-to-add]")).toBe("short\n\nrest"));
  it("drawn, every quote stands apart: also in messages that were taken as one", () => {
    expect(withQuotes(`first\n${head}> a\n> b\n\nsecond`)).toEqual(["first\n", { head: `${head}> a\n> b\n\n`, quote: "a\nb", by: "user" }, "second"]);
    expect(withQuotes("> plain")).toEqual(["> plain"]);
  });
});

describe("an answer that quotes a task's notification (#145)", () => {
  const note = "<task-notification>\n<task-id>t1</task-id>\n</task-notification>";
  it("is the user's message, not a notification", () => {
    const text = `[deck:reply-to message by=user] The user refers to this:\n${note.split("\n").map((l) => `> ${l}`).join("\n")}\n\nwhat is it?`;
    expect(parseLine(line({ type: "user", uuid: "u1", message: { content: text } }))).toMatchObject([{ kind: "user", text: "what is it?", reply: { quote: note } }]);
    expect(parseLine(line({ type: "user", uuid: "u1", message: { content: note } }))[0]).toMatchObject({ kind: "task_note" });
  });
});
