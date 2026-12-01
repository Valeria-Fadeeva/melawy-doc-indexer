# Техническое задание (SPEC.md): Инкрементальный индексатор системной документации `melawy-doc-indexer` на Rust

## 1. Общие положения и инварианты
* **Назначение:** Сверхбыстрый инкрементальный индексатор заголовочных файлов (`/usr/include`), файлов `pkg-config` (`*.pc`) и `man`-страниц (`/usr/share/man`) для Melawy Linux, вызываемый из `pacman` alpm-хука (`NeedsTargets`) или вручную.
* **Лицензия:** `AGPL-3.0-or-later` (обязательный файл `LICENSE` в корне репозитория).
* **Редакция языка:** Rust `edition = "2024"`.
* **Зависимости:** Все библиотеки добавляются строго через `cargo add` без ручного прописывания версий (`tokio`, `reqwest`, `sqlx` с `sqlite`, `serde`, `serde_json`, `toml`, `blake3`, `flate2`, `clap`, `tracing`, `tracing-subscriber`, `walkdir`, `uuid`).
* **Конфигурация адресов:** В `config.toml` раздельно задаются `host`, `port` и `endpoint` для `BGE-large` (`127.0.0.1`, `8081`, `/v1/embeddings`) и `Qdrant` (`127.0.0.1`, `6333`, `/collections`).

---

## 2. Структура проекта (`melawy-doc-indexer`)

```text
melawy-doc-indexer/
├── Cargo.toml                  # AGPL-3.0-or-later, edition = "2024"
├── LICENSE                     # Полный текст GNU AGPLv3
├── config.example.toml         # Раздельные host / port / endpoint
├── packaging/
│   └── 90-melawy-doc-indexer.hook
└── src/
    ├── main.rs                 # CLI (clap): sync-stdin, full-scan, stats, gc
    ├── config.rs               # Загрузка и валидация TOML-конфига
    ├── state.rs                # SQLite WAL реестр BLAKE3-хэшей файлов (защита от лишних пересчётов)
    ├── parser.rs               # Парсеры C/C++ headers, .pc и распаковка .gz man-страниц (flate2)
    ├── chunker.rs              # Умная нарезка на чанки (~400-512 токенов) с сохранением контекста
    ├── embedder.rs             # Батч-клиент к BGE-large (127.0.0.1:8081)
    └── qdrant.rs               # Идемпотентный upsert и удаление по payload-индексу file_path
```

---

## 3. Механизм инкрементального обновления (только при изменении файлов)

1. **Приём путей из `pacman` (`sync-stdin`):**
   * `pacman` передаёт список затронутых относительных путей (без ведущего `/`, например `usr/include/stdio.h` или `usr/share/man/man3/printf.3.gz`) в `stdin` программы.
   * Программа нормализует пути к виду `/usr/...`, дедуплицирует их и фильтрует только поддерживаемые расширения (`.h`, `.hpp`, `.hh`, `.hxx`, `.inc`, `.pc`, `.gz`, секции `man1`–`man8`).
2. **Проверка изменений по BLAKE3 + SQLite WAL (`src/state.rs`):**
   * База состояния `/var/lib/melawy-doc-indexer/state.db` работает в режиме `PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;`.
   * Таблица `indexed_files`:
     ```sql
     CREATE TABLE IF NOT EXISTS indexed_files (
         file_path TEXT PRIMARY KEY,
         collection TEXT NOT NULL,
         package_name TEXT,
         blake3_hash TEXT NOT NULL,
         mtime_ns INTEGER NOT NULL,
         size_bytes INTEGER NOT NULL,
         chunks_count INTEGER NOT NULL,
         updated_at TEXT NOT NULL
     );
     ```
   * **Алгоритм обработки каждого пути `path`:**
     * **Случай А — файл удалён с диска (`!path.exists()`):** если запись есть в `indexed_files`, удаляем все точки в `Qdrant` через `POST /collections/{collection}/points/delete` с фильтром `must: [{"key": "file_path", "match": {"value": path}}]` и удаляем строку из SQLite.
     * **Случай Б — файл существует, но `mtime_ns` и `size_bytes` не изменились:** пропускаем мгновенно (0 I/O на чтение).
     * **Случай В — изменились `mtime` или размер:** читаем файл, считаем криптографический хэш `blake3::hash(&bytes)`. Если `blake3_hash` совпадает со значением в `indexed_files` (например, пакет пересобрали без изменения самого заголовка) — обновляем только `mtime_ns` в SQLite и **не трогаем BGE и Qdrant**.
     * **Случай Г — контент реально изменился или файл новый:**
       1. Определяем владельца пакета (кэшированный вызов `pacman -Qoq <path>` или разбор `/var/lib/pacman/local/*/files`).
       2. Парсим текст (`parser.rs`) и нарезаем на чанки (`chunker.rs`).
       3. Считаем эмбеддинги батчами по 32 чанка через `BGE-large` (`127.0.0.1:8081`, `/v1/embeddings`).
       4. Удаляем старые точки этого `file_path` в `Qdrant` и записываем новые (`UUIDv5` от `file_path + ":" + chunk_index`) с payload (`file_path`, `package_name`, `doc_type`, `symbol_or_section`, `chunk_index`, `text`).
       5. Атомарно фиксируем новый `blake3_hash` в `indexed_files`.

---

## 4. Правила парсинга и нарезки (`parser.rs` & `chunker.rs`)
* **Коллекция `melawy_headers` (`/usr/include/**`):**
  * Сохранять в начало каждого чанка шапку контекста: `// File: /usr/include/... | Package: <pkg>`.
  * Резать по границам объявлений (`struct`, `enum`, `typedef`, `class`, `namespace`, прототипов функций) размером ~1400–1800 символов с перекрытием 200 символов.
* **Коллекция `melawy_pkgconfig` (`/usr/lib/pkgconfig/*.pc`, `/usr/share/pkgconfig/*.pc`):**
  * Не дробить: один `.pc`-файл целиком помещается в один чанк (сохраняет `Name`, `Description`, `Version`, `Requires`, `Libs`, `Cflags`).
* **Коллекция `melawy_man` (`/usr/share/man/**`):**
  * Распаковывать `.gz` в памяти через `flate2::read::GzDecoder`.
  * Очищать `troff`/`groff`-макросы (`.TH`, `.SH`, `.TP`, `B`, `I`, `R`) в читаемый структурированный текст с сохранением заголовков секций (`NAME`, `SYNOPSIS`, `DESCRIPTION`, `OPTIONS`) в поле `symbol_or_section`.

---

## 5. Безопасность при запуске от `root` из `pacman`
* Поскольку `alpm`-хук запускается от `root` во время транзакции `pacman`, CLI-команда `sync-stdin` должна:
  1. Использовать таймаут HTTP-клиента (connect 2s, request 15s) и мягко завершаться с кодом `0` при недоступности `Qdrant` или `BGE` (чтобы сбой векторной БД никогда не блокировал обновление системных пакетов в `pacman`, записывая предупреждение в `journald` / stderr).
  2. Ограничивать число параллельных батчей к `BGE-large` (`concurrency = 2`), чтобы не перегружать CPU/GPU во время установки пакетов.
  3. Иметь `systemd`-юнит и таймер раз в сутки (`melawy-doc-indexer-gc.service`) для фоновой синхронизации (`full-scan` + очистка осиротевших записей).
