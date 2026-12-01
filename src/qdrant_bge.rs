// SPDX-FileCopyrightText: 2026 Valeria Fadeeva <valeria.fadeeva.me+melawy@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
// This file is part of melawy-doc-indexer; the full license text is in the LICENSE
// file and at <https://gnu.org>.

//! Клиенты `BGE-large` (`127.0.0.1:8081`) и `Qdrant` (`127.0.0.1:6333`) для системного индексатора.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    chunker::DocChunk,
    config::{BgeSettings, QdrantSettings},
    parser::DocKind,
};

#[derive(Clone)]
pub struct VectorClients {
    http: reqwest::Client,
    bge: BgeSettings,
    qdrant: QdrantSettings,
}

impl VectorClients {
    pub fn new(bge: BgeSettings, qdrant: QdrantSettings) -> Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(bge.connect_timeout_secs.max(1)))
            .timeout(Duration::from_secs(bge.request_timeout_secs.max(5)))
            .build()
            .context("ошибка создания HTTP-клиента")?;
        Ok(Self { http, bge, qdrant })
    }

    /// Идемпотентная инициализация всех трёх коллекций (`melawy_headers`, `melawy_pkgconfig`, `melawy_man`).
    pub async fn ensure_collections(&self) -> Result<()> {
        for col in self.qdrant.all_collections() {
            let url = self.qdrant.collection_url(col);
            let resp = self.http.get(&url).send().await?;
            if resp.status() == reqwest::StatusCode::NOT_FOUND {
                let create_body = json!({
                    "vectors": {
                        "size": self.bge.vector_dim,
                        "distance": "Cosine",
                        "on_disk": true
                    },
                    "quantization_config": {
                        "scalar": {
                            "type": "int8",
                            "quantile": self.qdrant.quantization_quantile,
                            "always_ram": true
                        }
                    },
                    "hnsw_config": {
                        "m": self.qdrant.hnsw_m,
                        "ef_construct": self.qdrant.hnsw_ef_construct,
                        "full_scan_threshold": 10000,
                        "on_disk": false
                    },
                    "optimizers_config": {
                        "deleted_threshold": 0.2,
                        "vacuum_min_vector_number": 1000,
                        "default_segment_number": 4,
                        "memmap_threshold": 20000
                    },
                    "on_disk_payload": true
                });
                self.http
                    .put(&url)
                    .json(&create_body)
                    .send()
                    .await?
                    .error_for_status()
                    .with_context(|| format!("не удалось создать коллекцию '{col}'"))?;
            }

            for field in ["file_path", "package_name", "doc_type", "symbol_or_section"] {
                let idx_body = json!({ "field_name": field, "field_schema": "keyword" });
                self.http
                    .put(self.qdrant.index_url(col))
                    .json(&idx_body)
                    .send()
                    .await?
                    .error_for_status()?;
            }
        }
        Ok(())
    }

    /// Получить батч эмбеддингов через `BGE-large` с защитой от превышения 512 токенов.
    pub async fn embed_batch(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let mut limit = 650usize;
        let resp: Value = loop {
            let safe_inputs: Vec<String> = texts
            .iter()
            .map(|t| t.chars().take(limit).collect())
            .collect();
            let body = json!({
                "model": self.bge.model_name,
                "input": safe_inputs,
            });
            let raw_resp = self
            .http
            .post(self.bge.embeddings_url())
            .json(&body)
            .send()
            .await
            .context("BGE недоступен")?;
            if raw_resp.status().is_success() {
                break raw_resp.json().await?;
            }
            let status = raw_resp.status();
            let err_body = raw_resp.text().await.unwrap_or_default();
            if status == reqwest::StatusCode::BAD_REQUEST
                && err_body.contains("exceed_context_size_error")
                && limit > 380
                {
                    limit = 380;
                    continue;
                }
                bail!("BGE вернул HTTP {status}: {err_body}");
        };

        let arr = resp
        .get("data")
        .and_then(Value::as_array)
        .context("некорректный JSON от BGE")?;
        if arr.len() != texts.len() {
            bail!(
                "BGE вернул {} эмбеддингов вместо {}",
                arr.len(),
                  texts.len()
            );
        }

        let mut out = Vec::with_capacity(arr.len());
        for item in arr {
            let emb = item
            .get("embedding")
            .and_then(Value::as_array)
            .context("отсутствует поле embedding")?;
            let vec: Vec<f32> = emb
            .iter()
            .filter_map(|v| v.as_f64().map(|f| f as f32))
            .collect();
            if vec.len() != self.bge.vector_dim {
                bail!(
                    "несовпадение размерности BGE: ожидалось {}, получено {}",
                    self.bge.vector_dim,
                    vec.len()
                );
            }
            out.push(vec);
        }
        Ok(out)
    }

    /// Удалить все точки конкретного файла из коллекции (перед переиндексацией или в `gc`).
    pub async fn delete_file_points(&self, collection: &str, file_path: &str) -> Result<()> {
        let body = json!({
            "filter": {
                "must": [
                    { "key": "file_path", "match": { "value": file_path } }
                ]
            }
        });
        self.http
            .post(self.qdrant.delete_points_url(collection))
            .json(&body)
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }

    /// Записать чанки файла в Qdrant батчами по 128 точек с детерминированными UUIDv5.
    pub async fn upsert_file_chunks(
        &self,
        collection: &str,
        file_path: &str,
        kind: DocKind,
        chunks: &[DocChunk],
        vectors: Vec<Vec<f32>>,
    ) -> Result<()> {
        let mut points = Vec::with_capacity(chunks.len());
        for (chunk, vec) in chunks.iter().zip(vectors) {
            let key = format!("{}:{}", file_path, chunk.index);
            let point_id = Uuid::new_v5(&Uuid::NAMESPACE_URL, key.as_bytes()).to_string();
            points.push(json!({
                "id": point_id,
                "vector": vec,
                "payload": {
                    "file_path": file_path,
                    "package_name": chunk.package_name,
                    "doc_type": kind.as_str(),
                              "symbol_or_section": chunk.section_hint,
                              "chunk_index": chunk.index,
                              "text": chunk.text,
                }
            }));
        }

        for batch in points.chunks(128) {
            let body = json!({ "points": batch });
            self.http
            .put(self.qdrant.points_url(collection))
            .json(&body)
            .send()
            .await?
            .error_for_status()?;
        }
        Ok(())
    }

}
