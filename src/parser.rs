// SPDX-FileCopyrightText: 2026 Valeria Fadeeva <valeria.fadeeva.me+melawy@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
// This file is part of melawy-doc-indexer; the full license text is in the LICENSE
// file and at <https://gnu.org>.

//! Фильтрация путей по белому списку, определение типа системного документа
//! (`.h`/`.hpp`, `.pc`, `.man`/`.man.gz`) и распаковка gzip-страниц справки.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use flate2::read::GzDecoder;

use crate::config::QdrantSettings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocKind {
    Header,
    PkgConfig,
    ManPage,
}

impl DocKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Header => "header",
            Self::PkgConfig => "pkgconfig",
            Self::ManPage => "man",
        }
    }

    pub fn collection_name(self, cfg: &QdrantSettings) -> &str {
        match self {
            Self::Header => &cfg.headers_collection,
            Self::PkgConfig => &cfg.pkgconfig_collection,
            Self::ManPage => &cfg.man_collection,
        }
    }
}

/// Проверить, что канонический путь лежит строго внутри одного из разрешённых корней (`allowed_roots`).
pub fn resolve_allowed_path(raw_path: &Path, allowed_roots: &[PathBuf]) -> Option<PathBuf> {
    let canonical = fs::canonicalize(raw_path).ok()?;
    if !canonical.is_file() {
        return None;
    }
    let in_whitelist = allowed_roots.iter().any(|root| {
        let canon_root = fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        canonical.starts_with(&canon_root)
    });
    if in_whitelist { Some(canonical) } else { None }
}

/// Определить тип документа по пути и расширению файла.
pub fn classify_doc(path: &Path) -> Option<DocKind> {
    let path_str = path.to_string_lossy();
    let file_name = path.file_name()?.to_string_lossy().to_ascii_lowercase();

    if path_str.starts_with("/usr/include/") {
        let is_header = matches!(
            path.extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .as_deref(),
            Some("h" | "hpp" | "hh" | "hxx" | "inl")
        ) || !file_name.contains('.'); // C++ stdlib заголовки вроде <vector>, <string>
        if is_header {
            return Some(DocKind::Header);
        }
    }

    if (path_str.starts_with("/usr/lib/pkgconfig/")
        || path_str.starts_with("/usr/share/pkgconfig/"))
        && file_name.ends_with(".pc")
    {
        return Some(DocKind::PkgConfig);
    }

    if path_str.starts_with("/usr/share/man/") {
        return Some(DocKind::ManPage);
    }

    None
}

/// Прочитать и очистить содержимое файла (с распаковкой `.gz` для man-страниц).
pub fn read_document_text(path: &Path, kind: DocKind) -> Result<String> {
    let bytes = fs::read(path)
        .with_context(|| format!("не удалось прочитать файл '{}'", path.display()))?;

    let raw_text = if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("gz"))
    {
        let mut decoder = GzDecoder::new(&bytes[..]);
        let mut out = String::new();
        decoder.read_to_string(&mut out).unwrap_or_default();
        if out.is_empty() {
            // Повторное декодирование в байты с lossy UTF-8 на случай не-UTF8 man-страниц
            let mut decoder_bytes = GzDecoder::new(&bytes[..]);
            let mut raw_buf = Vec::new();
            decoder_bytes.read_to_end(&mut raw_buf)?;
            String::from_utf8_lossy(&raw_buf).into_owned()
        } else {
            out
        }
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    };

    Ok(match kind {
        DocKind::ManPage => clean_roff_markup(&raw_text),
        DocKind::Header | DocKind::PkgConfig => raw_text,
    })
}

/// Упростить troff/groff разметку man-страниц для качественного семантического поиска.
fn clean_roff_markup(raw: &str) -> String {
    let mut lines = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with(".\\\"") || trimmed.starts_with("'\\\"") {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix(".SH ") {
            lines.push(format!("\n## {}", rest.trim_matches('"')));
        } else if let Some(rest) = trimmed.strip_prefix(".SS ") {
            lines.push(format!("### {}", rest.trim_matches('"')));
        } else if trimmed.starts_with('.') {
            // Пропускаем управляющие директивы форматирования (.TP, .BR, .PP и т.д.),
            // оставляя аргументы после имени макроса
            if let Some((_, args)) = trimmed.split_once(' ') {
                let clean = args
                    .replace("\\fB", "")
                    .replace("\\fI", "")
                    .replace("\\fR", "");
                if !clean.trim().is_empty() {
                    lines.push(clean);
                }
            }
        } else {
            let clean = trimmed
                .replace("\\fB", "")
                .replace("\\fI", "")
                .replace("\\fR", "")
                .replace("\\-", "-");
            if !clean.is_empty() {
                lines.push(clean);
            }
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_system_documents_and_rejects_etc() {
        assert_eq!(
            classify_doc(Path::new("/usr/include/sqlite3.h")),
            Some(DocKind::Header)
        );
        assert_eq!(
            classify_doc(Path::new("/usr/include/c++/14.2.1/vector")),
            Some(DocKind::Header)
        );
        assert_eq!(
            classify_doc(Path::new("/usr/lib/pkgconfig/openssl.pc")),
            Some(DocKind::PkgConfig)
        );
        assert_eq!(
            classify_doc(Path::new("/usr/share/man/man1/ls.1.gz")),
            Some(DocKind::ManPage)
        );
        assert_eq!(classify_doc(Path::new("/etc/shadow")), None);
        assert_eq!(classify_doc(Path::new("/home/user/.env")), None);
    }
}
