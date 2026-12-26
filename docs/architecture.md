# Netrunner Deck — архитектура

Состояние: версия 0.14.0 плюс ветка `self-org` (ADR 0007), декабрь 2026.

## Коротко

Deck — терминал к нескольким серверам сразу. Всё, что видно в дереве (репозитории, пространства,
табы, сессии), живёт на серверах; Deck хранит только свои заметки и настройки UI.

- **Сервер** — процесс Herdr-протокола на машине: `deck-server` (наш, из `server/`) или обычный
  Herdr. На каждой машине свой, работает в фоне без окна, переживает закрытие Deck.
- **Мост** — единственный способ связи Deck с сервером, локальным или удалённым
  ([ADR 0002](adr/0002-one-connection-type.md)).
- **Сессия на deck-server** — Claude Code без терминала, Deck показывает её как чат
  ([ADR 0003](adr/0003-headless-claude.md), [ADR 0004](adr/0004-chat-only-panes-and-accounts.md)).
  Панель Herdr остаётся терминалом (вид TERM, [ADR 0001](adr/0001-pane-stream.md)).
- **Машина** отвечает за свой диск: аккаунты Claude, git, клонирование, перенос, `~/.claude`.
  Deck сам не читает чужой диск и не запускает git.

```
Deck (Tauri: Rust + Solid)
 ├─ мост этой машины (код bridge.rs внутри Deck) ──► deck-server / Herdr здесь
 └─ ssh host deck-server bridge ─────────────────► deck-server / Herdr там
        в каждом канале — JSON-lines API Herdr + расширения deck.*
```

## Подключение

- `src-tauri/src/endpoint.rs` — адрес сервера: `local:<путь к сокету>` или
  `user@host[:port]:/abs/path/herdr.sock`. Адреса хранятся только в `preferences.json` Deck.
- `src-tauri/src/bridge.rs` + `server/src/deck_server/bridge.rs` — один мост на машину, каждое
  соединение — канал внутри него. Для своей машины мост — тот же код в потоке Deck, для другой —
  `ssh host deck-server bridge` (OpenSSH пользователя, Deck ничего не спрашивает). Канал
  открывается вместе с запросом: один запрос — один round trip.
- Кроме сокетов серверов, мост открывает канал `deck:machine` — работа самой машины
  (`server/crates/deck-accounts/src/machine.rs`): clone, GitHub, перенос, ARCHIVES, LOADOUT, UPLINK.
  Поэтому это работает и на машине с обычным Herdr.
- `src-tauri/src/herdr.rs` — клиент протокола: запрос — строка JSON, ответ — строка JSON;
  дедлайн 15 с, не больше двух параллельных вызовов на сервер; `events.subscribe` держит своё
  соединение. `src-tauri/src/runtime.rs` — всё, что Deck просит у сервера, в одном трейте.
- `src-tauri/src/servers.rs` — реестр серверов. Discovery находит локальные сокеты в каталогах
  `herdr`, `herdr-dev`, `deck-server`, `deck-server-dev` (корень и `sessions/<имя>/`) и на
  добавленных хостах; найденное только **предлагается**, подключает пользователь
  (DECK CONFIG › NODES). Подключённые запоминаются и поднимаются при следующем старте. У
  каждого подключённого — свой event pump; события помечаются id сервера.
- Вкладка NETRUNNER DECK — фильтр видимости (ALL или один сервер), подключения не меняет.

## deck-server

Сервер Herdr без TUI и CLI (`server/`, Apache-2.0, см. `server/NOTICE`), со своими каталогами
(`deck-server`, `deck-server-dev` для debug-сборки), поэтому живёт рядом с Herdr.

- Запуск: `deck-server start|stop|status [--session NAME]`, `--foreground` для отладки.
  Windows: ставится инсталлятором в `%LOCALAPPDATA%\deck-server\bin`, стартует при входе
  ([ADR 0006](adr/0006-installer-kinds.md)). Linux: `server/packaging/deck-server-linux/install.sh`
  (бинарь в `~/.local/bin`, systemd user unit).
- Самообновление (`server/src/deck_server/self_update.rs`, [ADR 0008](adr/0008-release-channels.md)):
  раз в несколько минут сервер читает `deck-server.json` своего канала (Stable или Preview) и
  сообщает находку в `deck.server.info`; ставит её только по `deck.server.update.install`:
  скачивает, проверяет SHA-256 и передаёт панели новому процессу без остановки
  (`server.live_handoff`; на Windows — перезапуск). `deck-server update` просит о том же работающий
  сервер, поэтому сессия, из которой его вызвали, может закрыться раньше. Локальные сборки не
  обновляются. Порядок обновления узлов, проверка и откат: [constructs.md](constructs.md#updating-a-node-and-going-back).
- Каждая панель — `deck-server agent` (хост, `server/src/deck_server/agent_host.rs`): запускает
  `claude -p` на stream-json control protocol и ретранслирует его на сервер. Хост добавляет
  `--append-system-prompt` с коротким описанием среды и убирает из окружения `claude`
  `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN` и прочие переменные провайдеров — только подписка.
- Расширения API рядом с Herdr (разбираются до типизированного парсинга, схема Herdr не
  меняется): `deck.agent.*` (`server/src/api/agent.rs`), `deck.transcript.*`, `deck.accounts.*`,
  `deck.server.info`, `deck.server.restart`, `deck.server.update.*`, методы машины.

## Чат на deck-server

- `deck.agent.subscribe` — replay текущего хода и живые события; `send | respond | interrupt |
  set | resume | restart | result | list`. Несколько Deck могут смотреть одну сессию; первый ответ
  на запрос разрешения выигрывает.
- Deck: `src-tauri/src/agent.rs` (подписка на панель, переподключение без потерь по epoch/seq) →
  `src/agent.ts` (состояние чата) → `src/components/ChatView.tsx` (сообщения, карточки
  разрешений, AskUserQuestion, план, панель AGENTS).
- История — транскрипт Claude Code с машины сессии (`deck.transcript.read/stat`); Deck держит его
  копию в `<app cache>/transcripts/` (`transcript_cache.rs`), так что чат открывается сразу и
  «earlier messages» грузятся локально.
- Счётчик хода: под каждым ходом — длительность и контекст (`ctx 45k/200k`), у последнего — 5h %
  активной учётки (`src/transcript.ts`, `meterText`).
- Вложения: файл уходит на машину сессии кусками (`deck.agent.attach`), Claude получает путь.

## Агенты сами организуют работу (ADR 0007)

`deck-server work` в оболочке агента говорит с сервером своей панели (`HERDR_SOCKET_PATH`,
вызывающий — `HERDR_PANE_ID`): `start`, `list`, `wait`, `result`, `send`, `stop`, `meter`.
Воркер — обычный чат-таб, видимый в дереве; его разрешения идут пользователю. Логика CLI —
`server/crates/deck-agent/src/work.rs` (чистая, с тестами), ввод-вывод —
`server/src/deck_server/work.rs`. Счётчик (`meter.rs`): контекст, окно модели, 5h %, сигнал лимита.
Оркестратора, очередей и workflow в Deck нет — как делить задачу, решает модель.

### Оркестраторы (ADR 0011)

Движка по-прежнему нет. Сервер делает четыре вещи: помечает чат как MAIN (абзац в промпте),
сообщает владельцу одной строкой, когда его воркер закончил ход, ждёт пользователя, упал или
закрыт (журнал событий `orchestra/journal.json` рядом с сокетом, доставка без потерь и повторов,
в том числе после рестарта), даёт воркеру свой git worktree (`work start --worktree`,
`work clean`) и ограничивает автоматическую работу (`work limits`: циклы, глубина, число
воркеров, если его задал пользователь; иначе только перегрузка узла). Правила — `server/crates/deck-agent/src/orchestra.rs` и `orchestra_store.rs` (с
тестами), привязка к серверу — `server/src/api/agent.rs`. Deck только показывает: группа MAIN
наверху сервера, воркеры вложены под владельца (`src/tree.ts`, `buildForest`).

Отчёты воркеров в чате MAIN (ADR 0012): под каждым отчётом можно ответить этому воркеру, открыть,
закрыть и вернуть его. Связь держит сервер: id события → id сессии Claude → её вкладка сейчас
(`server/crates/deck-agent/src/reports.rs`, методы — `server/src/api/agent/runs.rs`). Deck шлёт
только id события (`src/reports.ts`, `src/components/RunReport.tsx`), по названиям и тексту
получатель не ищется.

## Аккаунты

- Каждая машина хранит свои аккаунты Claude (`server/crates/deck-accounts`, слоты в
  `<config>/accounts/`), вход — OAuth без консоли, usage — с кэшем (активная учётка ≤ 30 с,
  остальные 180 с). Deck показывает аккаунты сервера выбранной сессии; переключить вручную можно
  всегда (`deck.accounts.switch`).
- AUTO-SWITCH живёт на сервере (`server/src/api/accounts.rs`, `deck-accounts/src/autoswitch.rs`):
  проверка раз в 30 с и сразу по сигналу лимита из потока агента; следующая свободная учётка по
  порядку пользователя, исключённые пропускаются; после переключения — одно «continue» каждому
  обрезанному ходу и пауза 2 мин. Заданный порядок — это приоритет: пока активная учётка пригодна,
  переход только на вышестоящую, и только когда свежий usage (оба окна) подтвердил, что лимит
  восстановлен; в момент сброса usage запрашивается заново и, если места ещё нет, один раз через 30 с.
  Без заданного порядка все учётки равны: переход только у лимита. Ручной выбор держится 2 мин,
  дальше снова действует порядок. Отказ записывается на ту учётку, на которой запущен этот `claude`
  (её называет хост в `deck_host running`). Пауза и отказы — в `accounts/auto-switch-state.json`:
  переживают рестарт и общие для всех серверов пользователя (`--session`), решения — под файловой
  блокировкой `auto-switch.lock`. Настройки — `<config>/accounts/auto-switch.json`,
  `deck.accounts.autoswitch.get/set`; последнее решение — поле `switched` в `deck.accounts.list`.
- Deck (DECK CONFIG › IDENTITIES): секция на каждый подключённый сервер. Сервер без
  `autoswitch.*` (старый deck-server) Deck переключает сам по локальным настройкам, пока тот не
  обновится; тогда настройки отправляются серверу один раз. Имена учёток (RENAME) — только в Deck.

## Работа машины

Всё через `deck:machine` или API deck-server ([ADR 0005](adr/0005-clone-and-transfer.md)):

- clone (`deck.git.clone.*`), вход в GitHub через `gh` машины (`deck.github.*`);
- COPY TO / MOVE TO между любыми серверами: источник пакует, Deck пересылает куски, цель
  распаковывает и открывает сессии (`src-tauri/src/machine.rs`, `src/transfer.ts`);
- ARCHIVES (`archive.rs`): закрытые сессии машины, описания и надгробия — в `archive.json` Deck;
- LOADOUT (`harness.rs`): `~/.claude` машины (skills, agents, commands), перенос между машинами;
- UPLINK (`uplink.rs`): git pull на машине, журнал — в `uplink.json` Deck;
- QUICKHACKS (`quickhacks.rs`): закреплённые skills/commands, запуск в новой сессии;
- CONSTRUCTS (`server/crates/deck-constructs`, `src/constructStore.ts`): автономные боты узла. Их запускает deck-server;
  Deck показывает карточки и передаёт запросы между узлами ([ADR 0013](adr/0013-constructs.md), [constructs.md](constructs.md));
- KEY VAULT: `~/.claude/.env` машины; CONNECTIONS: вход в GitHub по машинам.

Долгое — job: `*.start` → `{job}`, `*.status` (`src/jobs.ts`).

## Панели Herdr

Обычный Herdr показывается терминалом: снапшоты `pane.read`, инкрементальная отрисовка
(`src/render-plan.ts`), рамки диалога по эвристикам (`src/dialogue.ts`), клавиши в имена Herdr
(`src/keys.ts`). Аккаунтами Herdr Deck не управляет.

## Что Deck хранит у себя

Каталог данных (`%APPDATA%\dev.messire.netrunner-deck`, переопределяется `DECK_DATA_DIR`):
`preferences.json` (серверы и их адреса), `archive.json`, `quickhacks.json`, `uplink.json`;
`localStorage` webview — UI-выбор, имена учёток, локальные настройки AUTO-SWITCH для старых
серверов. Кэш транскриптов и логи — в `%LOCALAPPDATA%\dev.messire.netrunner-deck`
(`logs/deck.log`, `logs/deck-diag.log`). Состояния сессий Deck не хранит.

## Модули

| Где | Что |
|---|---|
| `src/App.tsx` | состояние, события, меню, хоткеи, опрос серверов |
| `src/lexicon/` | все слова интерфейса: сущности, разделы, действия, состояния, фразы ([lexicon.md](lexicon.md)) |
| `src/ui/` | общие кнопки и метки: Button, IconButton, Tag, Badge ([ui.md](ui.md)) |
| `src/components/` | `Sidebar` (дерево, аккаунты, Activity Matrix), `ChatView`, `TerminalView`, `Prefs`, `HarnessView`, `ArchiveView`, `UplinkView`, `QuickHacks`, диалоги |
| `src/*.ts` | чистая логика с тестами рядом (`tree`, `agent`, `transcript`, `accountPrefs`, `servers`, `transfer`, …) |
| `src/tauri.ts` | заглушка Tauri для браузера (`npm run dev`) |
| `src-tauri/src/` | команды Tauri, мост, реестр серверов, чат, аккаунты, машина, архив, транскрипты |
| `server/src/deck_server*` | вход deck-server, хост агента, мост, `work`, самообновление |
| `server/src/api/` | расширения API `deck.*` |
| `server/crates/deck-agent` | протокол `claude`, статус, replay, счётчик, логика `work` |
| `server/crates/deck-accounts` | аккаунты, AUTO-SWITCH, работа машины (git, gh, перенос, архив, harness) |

## Сборка и CI

- `build.yml` (push в main, PR): typecheck, vitest, `cargo fmt/clippy/test` для `src-tauri`,
  сборка Windows без updater.
- `release.yml` (тег `v*`): подписанный NSIS-инсталлятор с deck-server внутри, сборки deck-server,
  `latest.json` и `deck-server.json`; копия манифестов самого нового релиза — в релизе `preview`.
- `deck-server.yml` (push в main по `server/**`): статические Linux-сборки и Windows-сборка в
  релиз `deck-server-latest`; тесты `cargo test -p deck-agent -p deck-accounts`. Сборке нужен
  Zig 0.16 (vendored libghostty-vt).

## Факты об API Herdr

Проверены по исходникам форка `herdr-punk` (2026-10-24); на них ссылаются комментарии в коде.

| # | Факт |
|---|---|
| F1 | События приходят в поле `event` в snake_case (`pane_updated`); подписка принимает точечные имена (`pane.updated`). |
| F2 | `pane_updated` — событие метаданных (имя агента, токены, заголовок), payload `pane: PaneInfo`. |
| F2a | Подписки `pane.agent_status_changed`, `pane.scroll_changed`, `pane.output_matched` требуют `pane_id`; подписка с неизвестным именем отвергается целиком. |
| F3 | `pane.output_changed` есть только в форке; Deck пробует подписку с ним и без него при отказе. |
| F4 | `pane.read` → `{read:{pane_id, …, text, revision, truncated}}`; `lines` ≤ 1000; `format=ansi` — отрендеренные строки экрана. |
| F5 | `pane.send_text` оборачивает текст в bracketed paste, если панель его включила. |
| F6 | `pane.send_keys` принимает имена `parse_key_combo`; upstream не знает `home/end/pageup/pagedown/insert/delete`, форк знает. |
| F7 | У Herdr есть свой thin-client протокол (`PaneSurface`), Deck его не использует. |
| F8 | Listener — `interprocess` local socket; параллельные подключения на Windows могут дать `ERROR_PIPE_BUSY`. |
| F9 | Есть `pane.wait_for_output` и `events.wait`. |
| F10 | `herdr agent read <pane> --source recent --format ansi --ansi` даёт сырой ANSI. |
