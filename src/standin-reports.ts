/**
 * The browser stand-in's reports scene (`?orchestra=reports`, src/tauri.ts):
 * a MAIN chat with four runs behind its reports, two of them of the same
 * title, one closed. Answers `deck.agent.reports / reply / run_close /
 * run_restore` as deck-server does (ADR 0012), on synthetic data.
 * Test hooks: `window.__deckReplies` (what was delivered and where),
 * `window.__deckReplyFail` (the reason the next answers are refused with),
 * `window.__deckReportSignal(text)` (a new worker signal in the chat),
 * `window.__deckHandOver()` (the user asks, the MAIN hands it to a new run).
 */
interface Trial {
  tabs: { tab_id: string; label: string }[];
  panes: { pane_id: string; tab_id: string }[];
  agents: { pane_id: string; agent_status: string }[];
  roles?: { pane_id: string; main: boolean; started_by?: string | null }[];
}
type Chat = (n: number, label: string, status: string) => void;

export function reportsScene(trial: Trial, chat: Chat, emit: (event: string, payload: unknown) => void) {
  const SERVER = "deck-server/try", MAIN = "w1:p3";
  const now = Date.now();
  const at = (min: number) => new Date(Date.now() - min * 60_000).toISOString();
  interface Run { pane: string | null; n: number; title: string; status: string }
  const runs: Record<string, Run> = {
    csv: { pane: "w1:p4", n: 4, title: "Экспорт CSV", status: "idle" },
    ciA: { pane: "w1:p5", n: 5, title: "Тесты CI", status: "working" },
    ciB: { pane: "w1:p6", n: 6, title: "Тесты CI", status: "idle" },
    db: { pane: null, n: 7, title: "Миграция базы данных платежей на новую схему хранения", status: "idle" },
  };
  chat(3, "lead", "idle"); chat(4, runs.csv.title, "idle"); chat(5, runs.ciA.title, "working"); chat(6, runs.ciB.title, "idle");
  const roles = () => { trial.roles = [{ pane_id: MAIN, main: true }, ...Object.values(runs).filter((r) => r.pane).map((r) => ({ pane_id: r.pane!, main: false, started_by: MAIN }))]; };
  roles();
  interface Kept { run: string; turn: number; type: string; text: string | null; at: number; replies: { text: string; quote: string; at: number }[] }
  const kept: Record<string, Kept> = {
    "w1:p4/e/1": { run: "csv", turn: 1, type: "completed", at: now - 50 * 60_000, replies: [], text: "Экспорт готов: файл собирается потоком, 1,2 млн строк за 9 секунд.\n\n[deck:details]\n\n## Что сделано\n\n- `src/export.rs`: новый писатель\n- тесты: 14 из 14" },
    "w1:p5/e/1": { run: "ciA", turn: 1, type: "completed", at: now - 40 * 60_000, replies: [], text: "**Вердикт: на Windows падают 3 теста из 214, все из-за путей с обратной чертой.** Правка идёт.\n\n## Подробно\n\n- `paths.test.ts`: ждёт прямую черту;\n- `cache.test.ts`: ключ кеша зависит от диска;\n- `zip.test.ts`: имя внутри архива.\n\n## Не проверено\n\n- Windows на ARM." },
    "w1:p6/e/1": { run: "ciB", turn: 1, type: "blocked", at: now - 30 * 60_000, replies: [], text: "Нужно решение: кешировать зависимости между ветками или нет?" },
    "w1:p7/e/1": { run: "db", turn: 1, type: "completed", at: now - 20 * 60_000, replies: [], text: "Миграция прошла на копии, откат проверен." },
    "w1:p4/e/2": { run: "csv", turn: 2, type: "failed", at: now - 10 * 60_000, replies: [], text: null },
  };
  // Work the MAIN gave its runs: no reports, but events of the runs too.
  const hand = (run: string, min: number) => { kept[`${runs[run].pane ?? `w1:p${runs[run].n}`}/e/handed-${min}`] = { run, turn: 0, type: "handed", text: null, at: Date.parse(at(min)), replies: [] }; };
  let n = 0;
  const lines: string[] = [];
  const say = (min: number, text: string) => lines.push(JSON.stringify({ type: "assistant", uuid: `a${++n}`, timestamp: at(min), message: { id: `m${n}`, content: [{ type: "text", text }] } }));
  const bash = (min: number, command: string) => {
    lines.push(JSON.stringify({ type: "assistant", uuid: `a${++n}`, timestamp: at(min), message: { id: `m${n}`, content: [{ type: "tool_use", id: `t${n}`, name: "Bash", input: { command, description: command.slice(0, 60) } }] } }));
    lines.push(JSON.stringify({ type: "user", uuid: `r${n}`, timestamp: at(min), message: { content: [{ type: "tool_result", tool_use_id: `t${n}`, content: "ok" }] } }));
  };
  const user = (min: number, content: string) => lines.push(JSON.stringify({ type: "user", uuid: `u${++n}`, timestamp: at(min), message: { content } }));
  const signal = (min: number, body: string) => user(min, `[deck:worker-events] ${body}. Read a turn with: deck-server work result ID --turn N`);
  user(60, "Сделай экспорт в CSV, почини тесты в CI на Windows и Linux и проверь миграцию базы.");
  bash(59, "deck-server work start --title 'Экспорт CSV' 'Сделай экспорт в CSV'");
  for (const run of Object.keys(runs)) hand(run, 59);
  say(58.9, "Передал четыре задачи отдельным сессиям, результатов пока нет. Экспорт пишется потоком.\n\n**Что проверят сессии:**\n\n- не растёт ли память;\n- почему падают тесты на Windows;\n- можно ли откатить миграцию.\n\nПришлю итог по каждой.");
  signal(50, "w1:p4 [Экспорт CSV] turn 1 completed (event w1:p4/e/1)");
  bash(49, "deck-server work result w1:p4 --turn 1");
  say(49, "Экспорт готов и проверен.\n\n## Что проверено\n\n- память не растёт;\n- 14 тестов из 14.\n\nОткрыть PR?");
  signal(40, "w1:p5 [Тесты CI] turn 1 completed (event w1:p5/e/1)");
  say(39, "Причина падений на Windows найдена, правка идёт.");
  // Progress of the same task, as an older server told of every turn: only the latest shows.
  for (let i = 1; i <= 3; i++) {
    const event = `w1:p5/e/${i + 1}`;
    kept[event] = { run: "ciA", turn: i + 1, type: "completed", at: now - (39 - i) * 60_000, replies: [], text: i < 3 ? `Часть ${i} готова, жду остальные.` : "Все три теста на Windows исправлены, CI зелёный." };
    signal(39 - i, `w1:p5 [Тесты CI] turn ${i + 1} completed (event ${event})`);
    say(39 - i, "[deck:note]\nЖдём остальные части.");
  }
  signal(30, "w1:p6 [Тесты CI] turn 1 waits for the user (event w1:p6/e/1); w1:p7 [Миграция] turn 1 completed (event w1:p7/e/1)");
  say(29, "[deck:note]\nДве новости: по тестам на Linux нужен ваш ответ про кеш, миграция проверена и закрыта.");
  signal(10, "w1:p4 [Экспорт CSV] turn 2 failed (event w1:p4/e/2)");
  const w = window as unknown as Record<string, unknown>;
  const delivered = (w.__deckReplies ??= []) as { pane: string; event: string; text: string; quote: string }[];
  w.__deckReportSignal = (body: string, event: string, run: string, text: string) => {
    kept[event] = { run, turn: 9, type: "completed", text, at: Date.now(), replies: [] };
    signal(0, body);
    emit("deck://transcript", { session_id: `fake-${MAIN}`, len: lines.length });
  };
  w.__deckHandOver = () => {
    runs.docs = { pane: "w1:p8", n: 8, title: "Аудит документации", status: "working" };
    chat(8, runs.docs.title, "working");
    user(0.03, "Проверь документацию.");
    bash(0.02, "deck-server work start --title 'Аудит документации' 'Проверь документацию'");
    hand("docs", 0.02);
    say(0, "Передал аудит документации отдельной сессии.");
    changed();
    emit("deck://transcript", { session_id: `fake-${MAIN}`, len: lines.length });
  };
  const seen = new Set<string>();
  const changed = () => { roles(); emit("herdr://event", { server: SERVER, event: "layout_updated" }); };
  const refuse = (method: string, why: string): never => { throw new Error(`the server refused deck.agent.${method}: ${why}`); };
  const labelOf = (r: Run) => trial.tabs.find((t) => t.tab_id === trial.panes.find((p) => p.pane_id === r.pane)?.tab_id)?.label;
  const drop = <T,>(list: T[], is: (x: T) => boolean) => { const i = list.findIndex(is); if (i >= 0) list.splice(i, 1); };

  return {
    call(method: string, p: Record<string, unknown>): unknown {
      const ev = kept[String(p.event)];
      const run = ev && runs[ev.run];
      if (method === "reports") {
        return { reports: Object.fromEntries([...(p.events as string[]), ...(p.owner_session === `fake-${MAIN}` ? Object.keys(kept).filter((e) => kept[e].type === "handed") : [])].filter((e) => kept[e]).map((e) => {
          const k = kept[e], r = runs[k.run];
          r.title = labelOf(r) ?? r.title;
          return [e, { ...k, run: k.run, title: r.title, state: r.pane ? "open" : "closed", restorable: true, pane_id: r.pane, status: r.pane ? r.status : null, replies: [...k.replies] }];
        })) };
      }
      if (!run) return refuse(method, "this server does not know which session that message came from");
      if (method === "reply") {
        if (w.__deckReplyFail) refuse(method, String(w.__deckReplyFail));
        if (!run.pane) refuse(method, `not sent: "${run.title}" is closed`);
        if (seen.has(String(p.reply_id))) return { pane_id: run.pane, queued: false, repeated: true };
        seen.add(String(p.reply_id));
        const quote = String(p.quote ?? ev.text ?? "");
        delivered.push({ pane: run.pane!, event: String(p.event), text: String(p.text), quote });
        ev.replies.push({ text: String(p.text), quote, at: Date.now() });
        return { pane_id: run.pane, queued: false };
      }
      if (method === "run_close") {
        if (!run.pane) return { state: "closed" };
        if (run.status === "working" && !p.stop) return { state: "working", title: run.title };
        const pane = run.pane, tab = trial.panes.find((x) => x.pane_id === pane)?.tab_id;
        drop(trial.panes, (x) => x.pane_id === pane); drop(trial.tabs, (x) => x.tab_id === tab); drop(trial.agents, (x) => x.pane_id === pane);
        run.pane = null; run.status = "idle";
        changed();
        return { state: "closed" };
      }
      if (run.pane) return { pane_id: run.pane, existing: true };
      run.n += 10;
      chat(run.n, run.title, "idle");
      run.pane = `w1:p${run.n}`;
      changed();
      return { pane_id: run.pane, existing: false };
    },
    /** The live link of any chat of the scene: connected and idle. */
    watch(pane: string) {
      const status = Object.values(runs).find((r) => r.pane === pane)?.status ?? "idle";
      emit("deck://agent", { server: SERVER, pane_id: pane, line: { id: "s", result: { pane_id: pane, epoch: "fake", connected: true, status, session_id: `fake-${pane}` } } });
    },
    transcript(session: string, from: number) {
      const own = session === `fake-${MAIN}` ? lines : [];
      return { session_id: session, path: "", start: 0, end: own.length, len: own.length, lines: own.slice(from) };
    },
  };
}
