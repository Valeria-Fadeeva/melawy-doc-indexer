// SPDX-FileCopyrightText: 2026 Valeria Fadeeva <valeria.fadeeva.me+melawy@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
// This file is part of melawy-doc-indexer; the full license text is in the LICENSE
// file and at <https://gnu.org>.

//! Загрузка и валидация `config.toml` для `melawy-doc-indexer`.
//! Инвариант: все сетевые адреса задаются раздельно через `host`, `port` и `endpoint`.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, bail};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexerConfig {
    pub indexer: CoreIndexerSettings,
    pub bge: BgeSettings,
    pub qdrant: QdrantSettings,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoreIndexerSettings {
    pub state_db_path: String,
    pub batch_size: usize,
    pub max_concurrency: usize,
    pub chunk_target_chars: usize,
    pub chunk_overlap_chars: usize,
    pub allowed_roots: Vec<PathBuf>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BgeSettings {
    pub host: String,
    pub port: u16,
    pub embeddings_endpoint: String,
    pub model_name: String,
    pub vector_dim: usize,
    pub connect_timeout_secs: u64,
    pub request_timeout_secs: u64,
}

impl BgeSettings {
    pub fn embeddings_url(&self) -> String {
        format!(
            "http://{}:{}{}",
            self.host, self.port, self.embeddings_endpoint
        )
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QdrantSettings {
    pub host: String,
    pub http_port: u16,
    pub grpc_port: u16,
    pub collections_endpoint: String,
    pub headers_collection: String,
    pub pkgconfig_collection: String,
    pub man_collection: String,
    pub quantization_quantile: f32,
    pub hnsw_m: u32,
    pub hnsw_ef_construct: u32,
}

impl QdrantSettings {
    pub fn base_url(&self) -> String {
        format!("http://{}:{}", self.host, self.http_port)
    }

    pub fn collection_url(&self, collection: &str) -> String {
        format!(
            "{}{}/{}",
            self.base_url(),
            self.collections_endpoint,
            collection
        )
    }

    pub fn index_url(&self, collection: &str) -> String {
        format!("{}/index?wait=true", self.collection_url(collection))
    }

    pub fn points_url(&self, collection: &str) -> String {
        format!("{}/points?wait=true", self.collection_url(collection))
    }

    pub fn delete_points_url(&self, collection: &str) -> String {
        format!(
            "{}/points/delete?wait=true",
            self.collection_url(collection)
        )
    }

    pub fn all_collections(&self) -> [&str; 3] {
        [
            &self.headers_collection,
            &self.pkgconfig_collection,
            &self.man_collection,
        ]
    }
}

impl IndexerConfig {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("не удалось прочитать конфиг '{}'", path.display()))?;
        let cfg: Self = toml::from_str(&raw).context("ошибка разбора TOML")?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        if self.bge.port == 0 || self.qdrant.http_port == 0 {
            bail!("порт сервиса не может быть равен 0");
        }
        if self.indexer.max_concurrency == 0 || self.qdrant.grpc_port == 0 {
            bail!("max_concurrency и grpc_port должны быть > 0");
        }
        if !self.bge.embeddings_endpoint.starts_with('/')
            || !self.qdrant.collections_endpoint.starts_with('/')
        {
            bail!("endpoint должен начинаться с '/'");
        }
        if self.indexer.allowed_roots.is_empty() {
            bail!("список allowed_roots не может быть пустым");
        }
        for root in &self.indexer.allowed_roots {
            if !root.starts_with("/usr/") {
                bail!(
                    "безопасность: запрещённый корневой каталог '{}' (разрешены только пути внутри /usr/)",
                    root.display()
                );
            }
        }
        if self.indexer.batch_size == 0 || self.indexer.chunk_target_chars == 0 {
            bail!("batch_size и chunk_target_chars должны быть > 0");
        }
        Ok(())
    }
}

#[test]
fn example_config_loads_and_enforces_usr_allowlist() -> anyhow::Result<()> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("config.example.toml");
    let cfg = IndexerConfig::load(&path)?;
    assert_eq!(cfg.bge.port, 8081);
    assert_eq!(cfg.qdrant.http_port, 6333);
    assert_eq!(cfg.indexer.allowed_roots.len(), 4);
    Ok(())
}
