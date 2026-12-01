# Рекомендации по безопасности и доработке `melawy-doc-indexer` (Melawy Linux)

## 1. Исправления в текущей документации и упаковке
1. **Единое имя systemd-юнита:** в `SPEC.md` (раздел 5) заменить опечатку `melawy-doc-indexer-gc.service` на `melawy-doc-indexer.service` (чтобы совпадало с `PKGBUILD`, `melawy-doc-indexer.service` и `melawy-doc-indexer.timer`).
2. **Права доступа к SQLite при вызове из `pacman`:** в `90-melawy-doc-indexer.hook` вызывать бинарник строго через `/usr/bin/runuser -u melawy-doc-indexer -- /usr/bin/melawy-doc-indexer sync-stdin`. Иначе при первой транзакции `pacman` файл `/var/lib/melawy-doc-indexer/state.db` создастся с владельцем `root:root`, и фоновый `melawy-doc-indexer.service` получит ошибку записи (`readonly database`).
3. **Зависимости через `cargo add`:** при инициализации проекта в `../melawy-doc-indexer/` использовать строго `cargo add` без ручных версий, `edition = "2024"`, `license = "AGPL-3.0-or-later"`.

## 2. Инварианты безопасности индексатора (защита от утечки секретов в Qdrant)
1. **Жёсткий белый список (Allowlist) корневых директорий:**
   * Индексатор обязан принимать к обработке **только** пути внутри четырёх системных каталогов:
     * `/usr/include`
     * `/usr/lib/pkgconfig`
     * `/usr/share/pkgconfig`
     * `/usr/share/man`
   * Перед чтением каждый путь проходит нормализацию (`fs::canonicalize`) и проверку `path.starts_with(allowed_root)`. Любые симлинки, ведущие в `/etc`, `/home`, `/var` или `/root`, отклоняются с записью в лог.
2. **Запрет индексации конфигураций и секретов:**
   * Категорически запрещено расширять сканирование на `/etc/*`, `.env`, `*.key`, `*.pem`, `*shadow*` или файлы токенов, чтобы исключить их попадание в векторную базу `Qdrant` и последующую выдачу через RAG.
3. **Изоляция сбоев при обновлении ОС (`pacman`):**
   * При недоступности `BGE-large` (`:8081`) или `Qdrant` (`:6333`) команда `sync-stdin` обязана завершаться с кодом возврата `0` (не ломая транзакцию `pacman`), а пропущенные файлы автоматически подхватятся ежедневным таймером `melawy-doc-indexer.timer` (`full-scan`).
4. **Прямой контур доверия (`ai-gateway`):**
   * При обращении к `BGE-large` (`127.0.0.1:8081`) индексатор работает в контуре `internal_service` (без смешивания с публичным банком `social-chat` и коллекцией `social_chat_episodes`).

## 3. Почему `persona-chat-platform` и `melawy-doc-indexer` разделены, но используют общий пайплайн
* **Общий фундамент:** оба проекта на Rust (`edition = "2024"`) используют локальный `BGE-large` (`1024d`) и `Qdrant` с единым профилем экономии памяти (`scalar int8` + `always_ram: true`, `on_disk: true`).
* **Изоляция данных:**
  * `melawy-doc-indexer` пишет системную документацию в коллекции `melawy_headers`, `melawy_pkgconfig`, `melawy_man`.
  * `persona-chat-platform` имеет собственный авто-инициализатор (`ensure_qdrant_collection` + `ensure_memory_bank`), который при первом запуске сам поднимает коллекцию `social_chat_episodes` и банк `social-chat` в `Hindsight` и наполняет их только очищенными диалогами (`trust_score >= 70`).
