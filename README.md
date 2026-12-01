# `melawy-doc-indexer`

> 🌐 **Language:** **English** | [Русский (`README.ru.md`)](./README.ru.md) · **Ecosystem:** [Main Overview](../README.md) · [`ai-gateway`](../ai-gateway/README.md) · [`persona-chat-platform`](../persona-chat-platform/README.md)
>
> **License:** `AGPL-3.0-or-later` · **Stack:** Rust (`edition = "2024"`)

Incremental system documentation vector indexer for **Melawy Linux** (`C/C++` headers in `/usr/include`, `pkg-config` `.pc` files, and gzipped `man` pages).

## Architecture (`Mermaid`)

```mermaid
flowchart LR
    Pacman["📦 pacman alpm hook<br/>(sync-stdin)"] --> Idx["📚 melawy-doc-indexer"]
    Timer["⏱️ systemd timer<br/>(full-scan)"] --> Idx
    Idx --> Whitelist["🔒 Canonical Path Allowlist<br/>(/usr/include, .pc, man)"]
    Whitelist --> State[("💾 state.db (SQLite WAL)<br/>BLAKE3 + mtime_ns")]
    State --> BGE["📐 BGE-large (:8081)"]
    BGE --> Qdrant[("🧊 Qdrant (:6333)<br/>melawy_headers / pkgconfig / man")]
```

## Key Features & CLI
* **Strict Path Allowlist:** Canonicalizes all file paths and rejects anything outside `/usr/include`, `/usr/lib/pkgconfig`, `/usr/share/pkgconfig`, and `/usr/share/man` to prevent indexing `/etc` or secrets.
* **Transaction-Safe `pacman` Hook:** Runs as unprivileged user `melawy-doc-indexer` and exits cleanly (`0`) if `BGE` or `Qdrant` are temporarily offline.
* **Commands:**
  ```bash
  melawy-doc-indexer full-scan
  melawy-doc-indexer stats
  melawy-doc-indexer gc
  ```
* **Packaging (Arch / Melawy Linux):** `cd packaging && makepkg -si`
