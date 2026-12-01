// SPDX-FileCopyrightText: 2026 Valeria Fadeeva <valeria.fadeeva.me+melawy@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
// This file is part of melawy-doc-indexer; the full license text is in the LICENSE
// file and at <https://gnu.org>.

//! Бинарник `melawy-doc-indexer`: инкрементальный системный индексатор документации Melawy Linux.

mod chunker;
mod config;
mod parser;
mod qdrant_bge;
mod state;

use std::{
    fs,
    io::{self, BufRead},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use sqlx::sqlite::SqlitePool;
use tracing::{info, warn};
use walkdir::WalkDir;

use crate::{
    chunker::chunk_document,
    config::IndexerConfig,
    parser::{classify_doc, read_document_text, resolve_allowed_path},
    qdrant_bge::VectorClients,
    state::{
        delete_tracked_file, get_scan_progress, get_tracked_file, init_state_pool,
        list_all_tracked_files, print_stats, update_scan_progress, upsert_tracked_file,
    },
};

#[derive(Parser, Debug)]
#[command(
    name = "melawy-doc-indexer",
    about = "Индексатор системной документации Melawy Linux"
)]
struct Cli {
    #[arg(short, long, default_value = "/etc/melawy-doc-indexer/config.toml")]
    config: PathBuf,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Принять список изменённых/удалённых относительных путей от pacman alpm-хука из stdin
    SyncStdin,
    /// Полное сканирование разрешённых каталогов /usr/{include,lib/pkgconfig,share/pkgconfig,share/man}
    FullScan,
    /// Показать статистику проиндексированных файлов и чанков
    Stats,
    /// Удалить из Qdrant и state.db записи для несуществующих на диске файлов
    Gc,
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

async fn index_single_path(
    cfg: &IndexerConfig,
    pool: &SqlitePool,
    clients: &VectorClients,
    raw_path: &Path,
) -> Result<bool> {
    let Some(canonical) = resolve_allowed_path(raw_path, &cfg.indexer.allowed_roots) else {
        // Если файл удалён при обновлении пакета — удаляем его следы из Qdrant и state.db
        let raw_str = raw_path.to_string_lossy();
        if let Some(tracked) = get_tracked_file(pool, &raw_str).await? {
            clients
                .delete_file_points(&tracked.collection, &tracked.file_path)
                .await?;
            delete_tracked_file(pool, &tracked.file_path).await?;
        }
        return Ok(false);
    };

    let Some(kind) = classify_doc(&canonical) else {
        return Ok(false);
    };
    let path_str = canonical.to_string_lossy().to_string();
    let collection = kind.collection_name(&cfg.qdrant).to_string();

    let meta = fs::metadata(&canonical)?;
    let mtime_ns = meta.mtime_nsec();
    let size_bytes = meta.size() as i64;

    if let Some(prev) = get_tracked_file(pool, &path_str).await?
        && prev.mtime_ns == mtime_ns
        && prev.size_bytes == size_bytes
    {
        return Ok(false);
    }

    let raw_bytes = fs::read(&canonical)?;
    let hash = blake3::hash(&raw_bytes).to_hex().to_string();
    if let Some(prev) = get_tracked_file(pool, &path_str).await?
        && prev.blake3_hash == hash
    {
        upsert_tracked_file(
            pool,
            &path_str,
            &collection,
            kind.as_str(),
            mtime_ns,
            size_bytes,
            &hash,
            prev.chunk_count,
            unix_now(),
        )
        .await?;
        return Ok(false);
    }

    let text = read_document_text(&canonical, kind)?;
    let chunks = chunk_document(
        &canonical,
        kind,
        &text,
        cfg.indexer.chunk_target_chars,
        cfg.indexer.chunk_overlap_chars,
    );

    clients.delete_file_points(&collection, &path_str).await?;
    if chunks.is_empty() {
        delete_tracked_file(pool, &path_str).await?;
        return Ok(false);
    }

    let mut all_vectors = Vec::with_capacity(chunks.len());
    for batch in chunks.chunks(cfg.indexer.batch_size) {
        let texts: Vec<String> = batch.iter().map(|c| c.text.clone()).collect();
        let vecs = clients.embed_batch(&texts).await?;
        all_vectors.extend(vecs);
    }

    clients
        .upsert_file_chunks(&collection, &path_str, kind, &chunks, all_vectors)
        .await?;
    upsert_tracked_file(
        pool,
        &path_str,
        &collection,
        kind.as_str(),
        mtime_ns,
        size_bytes,
        &hash,
        chunks.len() as i64,
        unix_now(),
    )
    .await?;

    Ok(true)
}

async fn run_gc(pool: &SqlitePool, clients: &VectorClients) -> Result<usize> {
    let tracked = list_all_tracked_files(pool).await?;
    let mut removed = 0usize;
    for (file_path, collection) in tracked {
        if !Path::new(&file_path).is_file() {
            clients.delete_file_points(&collection, &file_path).await?;
            delete_tracked_file(pool, &file_path).await?;
            removed += 1;
        }
    }
    Ok(removed)
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let cfg = IndexerConfig::load(&cli.config)?;
    let pool = init_state_pool(Path::new(&cfg.indexer.state_db_path)).await?;
    let clients = VectorClients::new(cfg.bge.clone(), cfg.qdrant.clone())?;

    match cli.command {
        Commands::Stats => {
            for (col, files, chunks) in print_stats(&pool).await? {
                println!("{col}: {files} файлов, {chunks} чанков");
            }
            if let Some(p) = get_scan_progress(&pool).await? && p.total_files > 0 {
                let pct = (p.processed_files as f64 / p.total_files as f64) * 100.0;
                let elapsed = (unix_now() - p.started_at).max(1);
                let rate = p.processed_files as f64 / elapsed as f64;
                let rem_files = (p.total_files - p.processed_files).max(0);
                let eta_secs = if rate > 0.01 { (rem_files as f64 / rate) as i64 } else { 0 };
                let state_lbl = if p.is_running { "идёт сканирование" } else { "завершено" };
                println!(
                    "Прогресс ({state_lbl}): {}/{} ({pct:.1}%, новых: {}) | скорость: {rate:.1} файл/с | осталось: ~{} мин {} с",
                         p.processed_files, p.total_files, p.indexed_files, eta_secs / 60, eta_secs % 60
                );
            }
        }
        Commands::Gc => {
            let n = run_gc(&pool, &clients).await?;
            info!("GC завершён: удалено устаревших записей: {n}");
        }
        Commands::SyncStdin => {
            if let Err(e) = clients.ensure_collections().await {
                warn!(
                    "sync-stdin: Qdrant/BGE недоступны во время транзакции pacman ({e}), пропускаем до full-scan"
                );
                return Ok(());
            }
            let stdin = io::stdin();
            let mut updated = 0usize;
            for line in stdin.lock().lines().map_while(Result::ok) {
                let trimmed = line.trim().trim_start_matches('/');
                if trimmed.is_empty() {
                    continue;
                }
                let abs = PathBuf::from("/").join(trimmed);
                match index_single_path(&cfg, &pool, &clients, &abs).await {
                    Ok(true) => updated += 1,
                    Ok(false) => {}
                    Err(e) => warn!("sync-stdin ({}): {e}", abs.display()),
                }
            }
            info!("sync-stdin: проиндексировано файлов: {updated}");
        }
        Commands::FullScan => {
            clients
            .ensure_collections()
            .await
            .context("не удалось инициализировать коллекции Qdrant")?;
            let mut candidates = Vec::new();
            for root in &cfg.indexer.allowed_roots {
                if !root.exists() {
                    continue;
                }
                for entry in WalkDir::new(root).follow_links(false).into_iter().flatten() {
                    if entry.file_type().is_file() && classify_doc(entry.path()).is_some() {
                        candidates.push(entry.into_path());
                    }
                }
            }
            let total = candidates.len() as i64;
            let started = unix_now();
            let mut updated = 0i64;
            let _ = update_scan_progress(&pool, true, total, 0, 0, started, started).await;

            for (idx, path) in candidates.iter().enumerate() {
                match index_single_path(&cfg, &pool, &clients, path).await {
                    Ok(true) => updated += 1,
                    Ok(false) => {}
                    Err(e) => warn!("full-scan ({}): {e}", path.display()),
                }
                let processed = (idx + 1) as i64;
                if processed % 25 == 0 || processed == total {
                    let _ = update_scan_progress(&pool, true, total, processed, updated, started, unix_now()).await;
                }
            }
            let cleaned = run_gc(&pool, &clients).await?;
            let _ = update_scan_progress(&pool, false, total, total, updated, started, unix_now()).await;
            info!("full-scan завершён: обновлено {updated} из {total} файлов, очищено {cleaned}");
        }
    }

    Ok(())
}
