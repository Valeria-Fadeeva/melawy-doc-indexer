// SPDX-FileCopyrightText: 2026 Valeria Fadeeva <valeria.fadeeva.me+melawy@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
// This file is part of melawy-doc-indexer; the full license text is in the LICENSE
// file and at <https://gnu.org>.

//! Локальная база состояний `state.db` (SQLite WAL) для инкрементального
//! отслеживания изменённых и удалённых системных файлов.

use std::{path::Path, str::FromStr, time::Duration};

use anyhow::{Context, Result};
use sqlx::{
    Row,
    sqlite::{
        SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions, SqliteSynchronous,
    },
};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS indexed_files (
    file_path TEXT PRIMARY KEY,
    collection TEXT NOT NULL,
    doc_type TEXT NOT NULL,
    mtime_ns INTEGER NOT NULL,
    size_bytes INTEGER NOT NULL,
    blake3_hash TEXT NOT NULL,
    chunk_count INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_files_collection ON indexed_files (collection);
";

#[derive(Debug, Clone)]
pub struct TrackedFile {
    pub file_path: String,
    pub collection: String,
    pub mtime_ns: i64,
    pub size_bytes: i64,
    pub blake3_hash: String,
    pub chunk_count: i64,
}

const PROGRESS_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS scan_progress (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    is_running INTEGER NOT NULL,
    total_files INTEGER NOT NULL,
    processed_files INTEGER NOT NULL,
    indexed_files INTEGER NOT NULL,
    started_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
";

#[derive(Debug, Clone)]
pub struct ScanProgress {
    pub is_running: bool,
    pub total_files: i64,
    pub processed_files: i64,
    pub indexed_files: i64,
    pub started_at: i64,
}

pub async fn init_state_pool(db_path: &Path) -> Result<SqlitePool> {
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("не удалось создать каталог '{}'", parent.display()))?;
    }
    let url = format!("sqlite://{}", db_path.display());
    let opts = SqliteConnectOptions::from_str(&url)?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(Duration::from_millis(5000))
        .pragma("cache_size", "-32768")
        .pragma("temp_store", "MEMORY");

    let pool = SqlitePoolOptions::new()
        .max_connections(4)
        .connect_with(opts)
        .await
        .with_context(|| format!("ошибка открытия SQLite '{}'", db_path.display()))?;

    sqlx::raw_sql(SCHEMA)
        .execute(&pool)
        .await
        .context("ошибка инициализации схемы state.db")?;

    sqlx::raw_sql(PROGRESS_SCHEMA)
         .execute(&pool)
         .await
         .context("ошибка инициализации схемы прогресса state.db")?;

    Ok(pool)
}

pub async fn get_tracked_file(pool: &SqlitePool, file_path: &str) -> Result<Option<TrackedFile>> {
    let row = sqlx::query(
        "SELECT file_path, collection, mtime_ns, size_bytes, blake3_hash, chunk_count \
         FROM indexed_files WHERE file_path = ?1",
    )
    .bind(file_path)
    .fetch_optional(pool)
    .await?;

    let Some(r) = row else {
        return Ok(None);
    };
    Ok(Some(TrackedFile {
        file_path: r.try_get("file_path")?,
        collection: r.try_get("collection")?,
        mtime_ns: r.try_get("mtime_ns")?,
        size_bytes: r.try_get("size_bytes")?,
        blake3_hash: r.try_get("blake3_hash")?,
        chunk_count: r.try_get("chunk_count")?,
    }))
}

#[allow(clippy::too_many_arguments)]
pub async fn upsert_tracked_file(
    pool: &SqlitePool,
    file_path: &str,
    collection: &str,
    doc_type: &str,
    mtime_ns: i64,
    size_bytes: i64,
    blake3_hash: &str,
    chunk_count: i64,
    updated_at: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO indexed_files (file_path, collection, doc_type, mtime_ns, size_bytes, blake3_hash, chunk_count, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
         ON CONFLICT(file_path) DO UPDATE SET \
           collection = excluded.collection, \
           doc_type = excluded.doc_type, \
           mtime_ns = excluded.mtime_ns, \
           size_bytes = excluded.size_bytes, \
           blake3_hash = excluded.blake3_hash, \
           chunk_count = excluded.chunk_count, \
           updated_at = excluded.updated_at",
    )
    .bind(file_path)
    .bind(collection)
    .bind(doc_type)
    .bind(mtime_ns)
    .bind(size_bytes)
    .bind(blake3_hash)
    .bind(chunk_count)
    .bind(updated_at)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn delete_tracked_file(pool: &SqlitePool, file_path: &str) -> Result<()> {
    sqlx::query("DELETE FROM indexed_files WHERE file_path = ?1")
        .bind(file_path)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn list_all_tracked_files(pool: &SqlitePool) -> Result<Vec<(String, String)>> {
    let rows = sqlx::query("SELECT file_path, collection FROM indexed_files")
        .fetch_all(pool)
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push((r.try_get("file_path")?, r.try_get("collection")?));
    }
    Ok(out)
}

pub async fn update_scan_progress(
    pool: &SqlitePool,
    is_running: bool,
    total_files: i64,
    processed_files: i64,
    indexed_files: i64,
    started_at: i64,
    updated_at: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO scan_progress (id, is_running, total_files, processed_files, indexed_files, started_at, updated_at) \
           VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6) \
           ON CONFLICT(id) DO UPDATE SET \
           is_running = excluded.is_running, \
           total_files = excluded.total_files, \
           processed_files = excluded.processed_files, \
           indexed_files = excluded.indexed_files, \
           started_at = excluded.started_at, \
           updated_at = excluded.updated_at",
    )
    .bind(i64::from(is_running))
    .bind(total_files)
    .bind(processed_files)
    .bind(indexed_files)
    .bind(started_at)
    .bind(updated_at)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn get_scan_progress(pool: &SqlitePool) -> Result<Option<ScanProgress>> {
    let row = sqlx::query(
        "SELECT is_running, total_files, processed_files, indexed_files, started_at, updated_at \
        FROM scan_progress WHERE id = 1",
    )
    .fetch_optional(pool)
    .await?;
    let Some(r) = row else { return Ok(None) };
    Ok(Some(ScanProgress {
        is_running: r.try_get::<i64, _>("is_running")? != 0,
            total_files: r.try_get("total_files")?,
            processed_files: r.try_get("processed_files")?,
            indexed_files: r.try_get("indexed_files")?,
            started_at: r.try_get("started_at")?,
    }))
}

pub async fn print_stats(pool: &SqlitePool) -> Result<Vec<(String, i64, i64)>> {
    let rows = sqlx::query(
        "SELECT collection, COUNT(*) as files_cnt, COALESCE(SUM(chunk_count), 0) as chunks_cnt \
         FROM indexed_files GROUP BY collection ORDER BY collection",
    )
    .fetch_all(pool)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push((
            r.try_get("collection")?,
            r.try_get("files_cnt")?,
            r.try_get("chunks_cnt")?,
        ));
    }
    Ok(out)
}
