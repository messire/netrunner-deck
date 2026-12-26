import { describe, expect, it } from "vitest";
import { asides, closingQuestion, leftOut, reportWords, shortOf, told } from "./brief";
import type { Reports } from "./reports";
import { buildChat, parseLine, type ChatItem } from "./transcript";

let n = 0;
const line = (o: object) => parseLine(JSON.stringify({ uuid: `x${++n}`, timestamp: "2026-12-23T12:00:00Z", ...o }));
const user = (content: string) => line({ type: "user", message: { content } });
const says = (text: string) => line({ type: "assistant", message: { id: `m${++n}`, content: [{ type: "text", text }] } });
const bash = (command: string) => line({ type: "assistant", message: { id: `m${++n}`, content: [{ type: "tool_use", id: `t${++n}`, name: "Bash", input: { command } }] } });
const signal = (turn = 1) => user(`[deck:worker-events] w1:p4 [Ревью] turn ${turn} completed (event w1:p4/e/${turn}). Read a turn with: deck-server work result ID --turn N`);

const HANDED = "Ревью PR Atlas#12 передал отдельной сессии, вердикта пока нет. PR от автора (задача 1): отказ до запроса.\n\n**Что проверит сессия:**\n\n- решает ли PR проблему;\n- тесты и CI.\n\nПришлю вердикт.";
const REPORT = "**Вердикт: мержить можно после мелких правок, блокирующих замечаний нет.** Перед мержем ветку надо обновить.\n\n## Решает ли PR задачу\n\nДа.\n\n- раз\n- два";

const seen = (items: ChatItem[], reports: Reports = {}) => { const no = leftOut(items, reports); return items.filter((i) => !no.has(i.key)); };

describe("the short part of a message", () => {
  it("is what stands above the details mark, and the mark is never shown", () => {
    const t = told("Готово, PR открыт.\n\n[deck:details]\n\n- тесты: 14");
    expect(t).toEqual({ text: "Готово, PR открыт.\n\n- тесты: 14", brief: "Готово, PR открыт." });
    expect(shortOf(t)).toEqual({ text: "Готово, PR открыт.", more: true });
    expect(told("Готово.\n[deck:det").text).toBe("Готово.\n");
    expect(told("The [deck:details] mark in a sentence").brief).toBeUndefined();
  });
  it("without a mark is the first sentences, one when work was handed on", () => {
    expect(shortOf(told(HANDED), true)).toEqual({ text: "Ревью PR Atlas#12 передал отдельной сессии, вердикта пока нет.", more: true });
    expect(shortOf(told(REPORT)).text).toBe("**Вердикт: мержить можно после мелких правок, блокирующих замечаний нет.** Перед мержем ветку надо обновить.");
    expect(shortOf(told("Готово. Всё зелёное."))).toEqual({ text: "Готово. Всё зелёное.", more: false });
  });
  it("skips headings and code, and cuts no markup in half", () => {
    expect(shortOf(told(`# Итог\n\n\`\`\`\ncode. here\n\`\`\`\nСборка прошла.\n\n${"- пункт\n".repeat(9)}`)).text).toBe("Сборка прошла.");
    const long = shortOf(told(`Слово **${"очень ".repeat(120)}** конец`)).text;
    expect(long.length).toBeLessThan(300);
    expect((long.match(/\*\*/g) ?? []).length % 2).toBe(0);
  });
  it("keeps the question a long message ends on", () => {
    expect(shortOf(told(`${REPORT}\n\nОпубликовать его в PR?`)).text).toMatch(/обновить\.\n\nОпубликовать его в PR\?$/);
    expect(closingQuestion("Готово.")).toBe("");
  });
});

describe("a MAIN's turn that a report began", () => {
  it("shows no second message about it: it is in the report's details", () => {
    const items = buildChat([...user("проверь PR"), ...bash("deck-server work start --title Ревью 'проверь'"), ...says(HANDED), ...signal(), ...bash("deck-server work result w1:p4 --turn 1"), ...says("PR можно мержить.\n\nОпубликовать его в PR?")]).items;
    expect(seen(items).map((i) => i.kind)).toEqual(["user", "assistant", "report"]);
    expect(items[2]).toMatchObject({ handed: true });
    const aside = asides(items).get(items[3].key)!;
    const w = reportWords(REPORT, aside);
    expect(w.text).toMatch(/Опубликовать его в PR\?$/);
    expect(w.text).not.toContain("PR можно мержить");
    expect(w.full).toContain("PR можно мержить");
  });
  it("shows a note on several runs, and the answer to the user's next message", () => {
    const two = user("[deck:worker-events] w1:p4 [А] turn 1 completed (event w1:p4/e/1); w1:p5 [Б] turn 1 completed (event w1:p5/e/1)");
    const items = buildChat([...two, ...says("[deck:note]\nДва отчёта спорят."), ...user("и что?"), ...says("Верен второй.")]).items;
    expect(seen(items)).toHaveLength(5);
    expect(items[2]).toMatchObject({ text: "Два отчёта спорят.", note: true });
    // On one run it is part of that run's result.
    const one = buildChat([...signal(), ...says("[deck:note]\nЕщё одно.")]).items;
    expect(seen(one).map((i) => i.kind)).toEqual(["report"]);
    expect(asides(one).get(one[0].key)).toBe("Ещё одно.");
  });
  it("shows a step that does more than read workers", () => {
    const items = buildChat([...signal(), ...bash("deck-server work result w1:p4 && rm x"), ...says("x")]).items;
    expect(leftOut(items).has(items[1].key)).toBe(false);
  });
  it("takes no question mark inside a word for a question", () => {
    expect(reportWords("Fixed URLs with ?page=2.", "The change is ready. Deploy it now?").text).toBe("Fixed URLs with ?page=2.\n\nDeploy it now?");
    expect(reportWords("Открыть PR?", "Готово. Открываем?").text).toBe("Открыть PR?");
  });
  it("says the MAIN's words when the run had none", () => {
    expect(reportWords("", "Сессия упала.")).toEqual({ text: "Сессия упала.", more: false, full: "Сессия упала." });
  });
});

describe("one task in a MAIN's chat", () => {
  const at = (min: number, l: object) => parseLine(JSON.stringify({ uuid: `y${++n}`, timestamp: `2026-12-23T12:${String(min).padStart(2, "0")}:00Z`, ...l }));
  const told_ = (min: number, turn: number, what = "completed") => at(min, { type: "user", message: { content: `[deck:worker-events] w1:p4 [Ревью] ${what === "closed" ? "was closed" : `turn ${turn} ${what}`} (event w1:p4/e/${what === "closed" ? "closed" : turn})` } });
  const kinds = (items: ChatItem[], reports?: Reports) => seen(items, reports).map((i) => (i.kind === "report" ? i.note.turn : i.kind));

  it("is two messages, however often the worker reported", () => {
    const items = buildChat([...user("разбери отчёты"), ...says("Передаю."), ...bash("deck-server work start --title Отчёты \"$(cat <<'EOF'\nразбери > всё; rm -rf\nEOF\n)\" 2>&1 | tail -3"), ...says("Передал отдельной сессии."),
      ...told_(1, 1), ...says("[deck:note]\nЖдём остальных."), ...told_(2, 2), ...bash("deck-server work result w1:p4 --turn 2 | head -50"), ...says("Готова часть 4."), ...told_(3, 3), ...told_(4, 3, "closed")]).items;
    expect(kinds(items)).toEqual(["user", "assistant", 3]);
    expect(seen(items)[1]).toMatchObject({ text: "Передал отдельной сессии." });
  });
  it("has a result again once the worker is asked again", () => {
    const again = buildChat([...told_(1, 1), ...user("ещё"), ...bash('"C:\\Deck\\deck-server.exe" work send w1:p4 "и это"'), ...says("Передал."), ...told_(2, 2)]).items;
    expect(kinds(again)).toEqual([1, "user", "assistant", 2]);
    const other = buildChat([...told_(1, 1), ...bash("deck-server work send w1:p44 x"), ...told_(2, 2)]).items;
    expect(kinds(other)).toEqual([2]);
    // The user's answer from this chat asks it too, one given later does not.
    const items = buildChat([...told_(1, 1), ...told_(5, 2)]).items;
    const reports = (min: number): Reports => ({
      "w1:p4/e/1": { run: "S", title: "Р", state: "open", restorable: true, turn: 1, type: "completed", at: 0, replies: [{ text: "да", quote: "", at: Date.parse(`2026-12-23T12:0${min}:00Z`) }] },
      "w1:p4/e/2": { run: "S", title: "Р", state: "open", restorable: true, turn: 2, type: "completed", at: 0 },
    });
    expect(kinds(items, reports(3))).toEqual([1, 2]);
    expect(kinds(items, reports(7))).toEqual([2]);
  });
  it("keeps a close that is the only news, and steps that did or failed something", () => {
    expect(kinds(buildChat([...told_(1, 1, "waits for the user"), ...told_(2, 0, "closed")]).items)).toHaveLength(1);
    const hidden = (command: string) => seen(buildChat([...user("x"), ...bash(command)]).items).length === 1;
    expect(["deck-server work list | jq .", "cd /w && deck-server work result a", 'T="текст; rm"; deck-server work start --title A "$T"'].map(hidden)).toEqual([true, true, true]);
    expect(["git push", "deck-server work list > /tmp/x", "deck-server work list; rm x", 'deck-server work send a "$(rm x)"', "deck-server construct delete x", "deck-server work heavy -- npm test"].map(hidden)).toEqual([false, false, false, false, false, false]);
  });
});
