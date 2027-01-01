/**
 * The browser stand-in's chat scenes (`?chat=…`, src/tauri.ts): one conversation with every kind of thing COMMS draws,
 * on invented data. Kinds, by comma:
 * - `talk` a long answer, one step, a group, a failed step, code, a long path, a picture, Russian text;
 * - `feed` the same place as a MAIN: two runs report in turn, one failed, one waits for an answer;
 * - `work` a step that runs and an answer being written; `hold` a permission; `question` a question; `plan` a plan.
 */
interface Roles { roles?: { pane_id: string; main: boolean; started_by?: string | null }[] }
type Say = (msg: Record<string, unknown>) => void;
type Ask = (id: string, tool: string, input: Record<string, unknown>, extra?: Record<string, unknown>) => void;

const PICTURE = "iVBORw0KGgoAAAANSUhEUgAAAKAAAABkAgMAAAB82NMcAAAADFBMVEUWHixalsjmtFDIRlAy7/MNAAAAb0lEQVR42mNgGAWjYDgDRqyCIQwMDKtRxZiINXFUIXUUshBSIOrAwPB7w2g4Eh2OsAAbDZ4hnhVWMTAwXGscDZ4hFoWsAQwM/9eMBg8DAwMDA///////jKaeUYWjCoexQlLa4aFEKHt9YLTLQmcAAK+/D6BDz4NmAAAAAElFTkSuQmCC";
const PATH = "/home/me/work/atlas/packages/importer/src/readers/spreadsheet/very-long-folder-name-for-a-reader/StreamingSheetReader.integration.test.ts";

export function chatScene(kinds: readonly string[], trial: object, chat: (n: number, label: string, status: string) => void) {
  const OWN = "w1:p2", now = Date.now();
  const at = (min: number) => new Date(now - min * 60_000).toISOString();
  const lines: string[] = [];
  let n = 0;
  const say = (min: number, text: string) => lines.push(JSON.stringify({ type: "assistant", uuid: `a${++n}`, timestamp: at(min), message: { id: `m${n}`, content: [{ type: "text", text }] } }));
  const think = (min: number, thinking: string) => lines.push(JSON.stringify({ type: "assistant", uuid: `a${++n}`, timestamp: at(min), message: { id: `m${n}`, content: [{ type: "thinking", thinking }] } }));
  const user = (min: number, content: unknown) => lines.push(JSON.stringify({ type: "user", uuid: `u${++n}`, timestamp: at(min), message: { content } }));
  /** One step; `took` seconds, null: it still runs. */
  const step = (min: number, name: string, input: Record<string, unknown>, took: number | null = 1, out = "ok", bad = false) => {
    lines.push(JSON.stringify({ type: "assistant", uuid: `a${++n}`, timestamp: at(min), message: { id: `m${n}`, content: [{ type: "tool_use", id: `t${n}`, name, input }] } }));
    if (took !== null) lines.push(JSON.stringify({ type: "user", uuid: `r${n}`, timestamp: at(min - took / 60), message: { content: [{ type: "tool_result", tool_use_id: `t${n}`, content: out, is_error: bad }] } }));
  };
  const has = (k: string) => kinds.includes(k);
  const feed = has("feed");
  const runs = [
    { run: "imp", pane: "w1:p3", title: "Импорт таблиц: потоковое чтение больших файлов", status: "working" },
    { run: "ci", pane: "w1:p4", title: "Windows CI", status: "idle" },
  ];
  const kept: Record<string, { run: string; turn: number; type: string; text: string | null; at: number; replies: never[] }> = {};
  if (feed) {
    runs.forEach((r, i) => chat(i + 3, r.title, r.status));
    (trial as Roles).roles = [{ pane_id: OWN, main: true }, ...runs.map((r) => ({ pane_id: r.pane, main: false, started_by: OWN }))];
    const report = (min: number, i: number, turn: number, type: "completed" | "failed" | "blocked", text: string | null) => {
      const r = runs[i], event = `${r.pane}/e/${turn}`;
      kept[event] = { run: r.run, turn, type, text, at: now - min * 60_000, replies: [] };
      const words = { completed: "completed", failed: "failed", blocked: "waits for the user" }[type];
      user(min, `[deck:worker-events] ${r.pane} [${r.title}] turn ${turn} ${words} (event ${event}). Read a turn with: deck-server work result ID --turn N`);
    };
    user(62, "Сделай импорт больших таблиц без загрузки файла в память, а второй задачей почини CI на Windows.");
    step(61, "Bash", { command: "deck-server work start --title 'Импорт таблиц' 'Сделай импорт'", description: "Передать задачу про импорт" });
    runs.forEach((r) => { kept[`${r.pane}/e/handed`] = { run: r.run, turn: 0, type: "handed", text: null, at: now - 61 * 60_000, replies: [] }; });
    say(60.8, "Передал обе задачи отдельным сессиям: импорт и CI.");
    report(44, 0, 1, "completed", "Импорт читает файл потоком: 1,2 млн строк за 9 секунд, память не растёт.\n\n[deck:details]\n\n## Что сделано\n\n- чтение по частям;\n- 14 тестов из 14.");
    report(37, 1, 1, "completed", "**Three tests fail on Windows, all of them on paths with a back slash.** The fix is on its way.\n\n[deck:details]\n\nThe reader joined paths by hand.");
    user(36, "А `\\\\server\\share` проверили?");
    say(35, "Да, сетевые пути есть в тестах: они прошли.");
    report(21, 0, 2, "failed", null);
    report(12, 1, 2, "blocked", "Нужно решение: кешировать зависимости между ветками или собирать каждую с нуля?");
  } else {
    user(34, "Импорт падает на больших таблицах. Найди причину, почини и проверь на файле из вложения.");
    think(33.6, "The reader loads the whole sheet. I look at how it is opened first.");
    step(33.4, "Read", { file_path: PATH }, 0.4, "import { test } from \"vitest\";\n\ntest(\"reads a sheet by parts\", () => { /* … */ });");
    say(33, "Причина найдена: `readSheet()` разбирает файл целиком и держит в памяти все строки сразу, поэтому на файле больше 300 МБ процесс останавливает система.\n\nЧто я сделаю:\n\n1. читать лист частями по 5000 строк;\n2. отдавать строки потоком, не собирая массив;\n3. добавить тест на файле, который раньше не открывался.");
    step(32, "Grep", { pattern: "readSheet\\(", path: "packages/importer/src" }, 0.8, "src/open.ts:41\nsrc/preview.ts:12");
    step(31.8, "Read", { file_path: "/home/me/work/atlas/packages/importer/src/open.ts" }, 0.3, "export function open() {}");
    step(31, "Edit", { file_path: "/home/me/work/atlas/packages/importer/src/open.ts", old_string: "readSheet(file)", new_string: "streamSheet(file, { part: 5000 })" }, 0.5);
    step(30, "Bash", { command: "npm test -- importer", description: "Run the importer's tests" }, 74, "Tests  14 passed (14)");
    say(28, "The reader streams now. The part that matters:\n\n```ts\nfor await (const part of streamSheet(file, { part: 5000 })) {\n  await store.append(part.rows); // nothing is kept between parts\n}\n```\n\n| File | Before | Now |\n|---|--:|--:|\n| 40 MB | 3.1 s | 0.9 s |\n| 310 MB | out of memory | 9.2 s |\n\nThe fixture lies in `" + PATH + "`.");
    user(20, [{ type: "text", text: "Вот график памяти до правки. Сравни с новым и прогони проверку типов:\n```\nnpm run typecheck\n```" }, { type: "image", source: { type: "base64", media_type: "image/png", data: PICTURE } }]);
    step(19, "Bash", { command: "npm run typecheck", description: "Check the types of the whole workspace" }, 12, "packages/importer/src/preview.ts(12,18): error TS2345: Argument of type 'string' is not assignable to parameter of type 'SheetFile'.\n\nnpm error code 2", true);
    say(18, "Проверка типов не прошла: `preview.ts` ещё передаёт путь строкой. Исправляю.");
    step(17, "Edit", { file_path: "/home/me/work/atlas/packages/importer/src/preview.ts", old_string: "a", new_string: "b" }, 0.4);
    step(16, "Bash", { command: "npm run typecheck", description: "Check the types of the whole workspace" }, 11, "");
    say(15, "Типы сходятся, память держится на 60 МБ.");
  }
  if (has("work")) { user(1, "Собери пакет."); step(0.8, "Read", { file_path: "/home/me/work/atlas/package.json" }, 0.2, "{}"); step(0.6, "Bash", { command: "npm run build", description: "Build the importer" }, null); }
  const own = (id: string) => id === "fake-session" || id === `fake-${OWN}`;
  return {
    call(method: string, p: Record<string, unknown>): unknown {
      if (method !== "reports") throw new Error(`the server refused deck.agent.${method}: not in this scene`);
      const ids = [...(p.events as string[]), ...Object.keys(kept).filter((e) => kept[e].type === "handed")];
      return { reports: Object.fromEntries(ids.filter((e) => kept[e]).map((e) => {
        const r = runs.find((x) => x.run === kept[e].run)!;
        return [e, { ...kept[e], title: r.title, state: "open", restorable: true, pane_id: r.pane, status: r.status }];
      })) };
    },
    transcript(session: string, from: number) {
      const l = own(session) ? lines : [];
      return { session_id: session, path: "", start: 0, end: l.length, len: l.length, lines: l.slice(from) };
    },
    /** What the session's stream says once it is asked. */
    start(emit: Say, ask: Ask, write: (text: string) => Promise<void>) {
      if (has("work")) void write("Собираю пакет, после этого проверю его размер. ");
      else if (has("hold")) ask("h1", "Bash", { command: "git push origin importer-stream", description: "Push the branch" }, { description: "Push the branch", permission_suggestions: [{ type: "setMode", mode: "acceptEdits", destination: "session" }] });
      else if (has("question")) ask("q1", "AskUserQuestion", { questions: [{ question: "Как поступить со старыми файлами импорта?", header: "Импорт", multiSelect: false, options: [{ label: "Перечитать все", description: "около часа, нагрузка на диск" }, { label: "Только новые", description: "старые останутся как есть" }, { label: "Keep both readers for one release and decide by the numbers", description: "the old one behind a flag" }] }] });
      else if (has("plan")) ask("p1", "ExitPlanMode", { plan: "## План\n\n1. Вынести чтение в поток.\n2. Удалить старый код.\n\nРиск: формат дат." });
      else emit({ type: "result", subtype: "success", is_error: false, result: "ok" });
    },
  };
}
