# Netrunner Deck — roadmap

Состояние на 2026-12-09. Что уже сделано — в [CHANGELOG.md](../../CHANGELOG.md) и
[architecture.md](../architecture.md); здесь только то, что впереди.

## Сейчас есть

- Deck 0.14.0: дерево сессий всех серверов, чаты Claude Code на deck-server, терминал для Herdr,
  ARCHIVE, HARNESS, UPLINK, QUICKHACKS, SECRETS, CONNECTIONS, перенос между серверами,
  уведомления, обновления.
- deck-server на Windows и Linux: headless Claude Code, аккаунты машины, работа с диском машины,
  самообновление с live handoff, установка вместе с Deck или отдельно.
- Ветка `self-org` (ADR 0007): `deck-server work` и счётчик для агентов, AUTO-SWITCH на сервере,
  строка счётчика под ходом в чате, ACCOUNTS по всем серверам.

## Дальше

1. **Влить `self-org` в main.** После этого CI выпустит новый deck-server, установленные серверы
   и узлы обновятся сами и возьмут AUTO-SWITCH на себя; Deck перестанет переключать их сам.
   Затем релиз Deck (минорный).
2. **`started_by` в дереве.** Показывать, какая сессия открыла воркера (данные уже есть в
   `deck.agent.list`).
3. **Воркеры на других серверах.** `work start --server …`: агент открывает сессию на другой
   машине. Нужна связь сервер–сервер, которой в ADR 0002 нет; сначала решение (ADR).
4. **Откат хода.** Снимок рабочего дерева перед каждым ходом (теневой git) и откат к нему из чата.

## Позже

- Поиск по истории чатов и по архиву; экспорт сессии в Markdown.
- Расход токенов и стоимость по сессиям и учёткам.
- Наблюдение за процессами агентов: память, CPU, зависшие `claude`.
- Сборки Deck для Linux и macOS; подпись инсталлятора Authenticode.
- Терминал Herdr: split view, режим `alternate_screen` (vim, less), рамки для Codex.

## Техдолг

- Тестовая цель бинаря deck-server не компилируется (общий тестовый код Herdr); CI гоняет только
  `deck-agent` и `deck-accounts`, поэтому чистая логика держится в этих крейтах.
- `src/fonts/Rajdhani-*.ttf` больше не используются (шрифты — Oxanium, Golos Text, JetBrains Mono
  из fontsource).
- Unix-ветки `src-tauri` не собираются в CI.
