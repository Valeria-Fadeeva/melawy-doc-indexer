# `melawy-doc-indexer`

> 🌐 **Язык:** [English (`README.md`)](./README.md) | **Русский** · **Экосистема:** [Общий обзор](../README.ru.md) · [`ai-gateway`](../ai-gateway/README.ru.md) · [`persona-chat-platform`](../persona-chat-platform/README.ru.md)
>
> **Лицензия:** `AGPL-3.0-or-later` · **Стек:** Rust (`edition = "2024"`)

Инкрементальный системный векторный индексатор документации **Melawy Linux** (заголовочные файлы C/C++ из `/usr/include`, файлы `pkg-config` `.pc` и сжатые `man`-страницы).

## Архитектура (`Mermaid`)

```mermaid
flowchart LR
    Pacman["📦 alpm-хук pacman<br/>(sync-stdin)"] --> Idx["📚 melawy-doc-indexer"]
    Timer["⏱️ systemd timer<br/>(full-scan)"] --> Idx
    Idx --> Whitelist["🔒 Белый список путей<br/>(/usr/include, .pc, man)"]
    Whitelist --> State[("💾 state.db (SQLite WAL)<br/>BLAKE3 + mtime_ns")]
    State --> BGE["📐 BGE-large (:8081)"]
    BGE --> Qdrant[("🧊 Qdrant (:6333)<br/>melawy_headers / pkgconfig / man")]
```

## Основные возможности и CLI
* **Жёсткий белый список каталогов:** канонизация путей через `canonicalize()` и блокировка всего, что выходит за пределы `/usr/include`, `/usr/lib/pkgconfig`, `/usr/share/pkgconfig` и `/usr/share/man`.
* **Безопасность транзакций `pacman`:** запуск от пользователя `melawy-doc-indexer` и возврат кода `0` при временной недоступности `BGE` или `Qdrant`.
* **Команды CLI:**
  ```bash
  melawy-doc-indexer full-scan
  melawy-doc-indexer stats
  melawy-doc-indexer gc
  ```
* **Сборка пакета (Arch / Melawy Linux):** `cd packaging && makepkg -si`
