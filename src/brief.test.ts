import { describe, expect, it } from "vitest";
import { asides, closingQuestion, leftOut, reportWords, shortOf, told } from "./brief";
import { buildChat, parseLine } from "./transcript";

let n = 0;
const line = (o: object) => parseLine(JSON.stringify({ uuid: `x${++n}`, timestamp: "2026-12-23T12:00:00Z", ...o }));
const user = (content: string) => line({ type: "user", message: { content } });
const says = (text: string) => line({ type: "assistant", message: { id: `m${++n}`, content: [{ type: "text", text }] } });
const bash = (command: string) => line({ type: "assistant", message: { id: `m${++n}`, content: [{ type: "tool_use", id: `t${++n}`, name: "Bash", input: { command } }] } });
const signal = (turn = 1) => user(`[deck:worker-events] w1:p4 [Ревью] turn ${turn} completed (event w1:p4/e/${turn}). Read a turn with: deck-server work result ID --turn N`);

const HANDED = "Ревью PR Elly2#3148 передал отдельной сессии, вердикта пока нет. PR от автора (задача 1): отказ до запроса.\n\n**Что проверит сессия:**\n\n- решает ли PR проблему;\n- тесты и CI.\n\nПришлю вердикт.";
const REPORT = "**Вердикт: мержить можно после мелких правок, блокирующих замечаний нет.** Перед мержем ветку надо обновить.\n\n## Решает ли PR задачу\n\nДа.\n\n- раз\n- два";

describe("the short part of a message", () => {
  it("is what stands above the details mark, and the mark is never shown", () => {
    const t = told("Готово, PR открыт.\n\n[deck:details]\n\n- тесты: 14");
    expect(t).toEqual({ text: "Готово, PR открыт.\n\n- тесты: 14", brief: "Готово, PR открыт." });
    expect(shortOf(t)).toEqual({ text: "Готово, PR открыт.", more: true });
    expect(told("Готово.\n[deck:det").text).toBe("Готово.\n");
    expect(told("The [deck:details] mark in a sentence").brief).toBeUndefined();
  });
  it("without a mark is the first sentences, one when work was handed on", () => {
    expect(shortOf(told(HANDED), true)).toEqual({ text: "Ревью PR Elly2#3148 передал отдельной сессии, вердикта пока нет.", more: true });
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
    expect(items.map((i) => [i.kind, leftOut(i)])).toEqual([["user", false], ["tools", false], ["assistant", false], ["report", false], ["tools", true], ["assistant", true]]);
    expect(items[2]).toMatchObject({ handed: true });
    const aside = asides(items).get(items[3].key)!;
    const w = reportWords(REPORT, aside);
    expect(w.text).toMatch(/Опубликовать его в PR\?$/);
    expect(w.text).not.toContain("PR можно мержить");
    expect(w.full).toContain("PR можно мержить");
  });
  it("shows a note, and the answer to the user's next message", () => {
    const items = buildChat([...signal(), ...says("[deck:note]\nДва отчёта спорят."), ...user("и что?"), ...says("Верен второй.")]).items;
    expect(items.map(leftOut)).toEqual([false, false, false, false]);
    expect(items[1]).toMatchObject({ text: "Два отчёта спорят.", note: true });
  });
  it("shows a step that does more than read workers", () => {
    const items = buildChat([...signal(), ...bash("deck-server work result w1:p4 && rm x"), ...says("x")]).items;
    expect(leftOut(items[1])).toBe(false);
  });
  it("takes no question mark inside a word for a question", () => {
    expect(reportWords("Fixed URLs with ?page=2.", "The change is ready. Deploy it now?").text).toBe("Fixed URLs with ?page=2.\n\nDeploy it now?");
    expect(reportWords("Открыть PR?", "Готово. Открываем?").text).toBe("Открыть PR?");
  });
  it("says the MAIN's words when the run had none", () => {
    expect(reportWords("", "Сессия упала.")).toEqual({ text: "Сессия упала.", more: false, full: "Сессия упала." });
  });
});
