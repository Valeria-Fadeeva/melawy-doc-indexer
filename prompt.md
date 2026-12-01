Изучи `SPEC.md` и `SECURITY_AND_DEV_NOTES.md` в корне `melawy-doc-indexer`.
Реализуй проект на Rust (`edition = "2024"`, лицензия `AGPL-3.0-or-later`, файл `LICENSE` обязателен):
1. Все зависимости добавь строго через `cargo add` (`tokio`, `reqwest --no-default-features --features json`, `sqlx --features runtime-tokio,sqlite`, `serde --features derive`, `serde_json`, `toml`, `blake3`, `flate2`, `clap --features derive`, `tracing`, `tracing-subscriber --features env-filter,fmt`, `walkdir`, `uuid --features v5`, `anyhow`).
2. Раздельные `host`, `port`, `endpoint` в `config.example.toml` и `src/config.rs` для `BGE-large` (`127.0.0.1:8081`) и `Qdrant` (`127.0.0.1:6333`).
3. Никаких `.unwrap()` и `.expect()` в `src/`. Обязательный белый список путей (`/usr/include`, `/usr/lib/pkgconfig`, `/usr/share/pkgconfig`, `/usr/share/man`) с `canonicalize()` и запретом выхода за пределы разрешённых каталогов.
4. Реализуй режимы `sync-stdin` (с возвратом кода 0 при недоступности Qdrant/BGE), `full-scan`, `stats`, `gc` и покрой парсеры/чанкер/фильтр путей unit-тестами (`cargo test`).
