// SPDX-FileCopyrightText: 2026 Valeria Fadeeva <valeria.fadeeva.me+melawy@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
// This file is part of melawy-doc-indexer; the full license text is in the LICENSE
// file and at <https://gnu.org>.

//! Нарезка системной документации на чанки с перекрытием по границам строк.

use std::path::Path;

use crate::parser::DocKind;

#[derive(Debug, Clone)]
pub struct DocChunk {
    pub index: usize,
    pub text: String,
    pub package_name: String,
    pub section_hint: String,
}

/// Извлечь имя пакета или каталога из пути файла.
pub fn infer_package_name(path: &Path, kind: DocKind) -> String {
    match kind {
        DocKind::PkgConfig => path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown")
            .to_string(),
        DocKind::Header => path
            .strip_prefix("/usr/include")
            .ok()
            .and_then(|rel| rel.components().next())
            .and_then(|c| c.as_os_str().to_str())
            .unwrap_or("libc")
            .to_string(),
        DocKind::ManPage => path
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|name| name.split('.').next())
            .unwrap_or("man")
            .to_string(),
    }
}

/// Разбить текст файла на перекрывающиеся чанки с префиксом контекста пути.
pub fn chunk_document(
    path: &Path,
    kind: DocKind,
    text: &str,
    target_chars: usize,
    overlap_chars: usize,
) -> Vec<DocChunk> {
    let target = target_chars.max(256);
    let overlap = overlap_chars.min(target / 2);
    let pkg = infer_package_name(path, kind);
    let path_display = path.display().to_string();

    let lines: Vec<&str> = text.lines().collect();
    if lines.is_empty() {
        return Vec::new();
    }

    let mut chunks = Vec::new();
    let mut start_line = 0usize;
    let mut current_section = "general".to_string();

    while start_line < lines.len() {
        let mut end_line = start_line;
        let mut acc_chars = 0usize;
        let mut body = String::new();

        while end_line < lines.len() {
            let line = lines[end_line];
            if let Some(sec) = line.strip_prefix("## ") {
                current_section = sec.trim().to_string();
            }
            let line_len = line.chars().count() + 1;
            if acc_chars > 0 && acc_chars + line_len > target {
                break;
            }
            if !body.is_empty() {
                body.push('\n');
            }
            body.push_str(line);
            acc_chars += line_len;
            end_line += 1;
        }

        let trimmed = body.trim();
        if !trimmed.is_empty() {
            let formatted = format!("File: {path_display}\n{trimmed}");
            chunks.push(DocChunk {
                index: chunks.len(),
                text: formatted,
                package_name: pkg.clone(),
                section_hint: current_section.clone(),
            });
        }

        if end_line >= lines.len() {
            break;
        }

        // Отступаем назад на `overlap` символов по строкам
        let mut back_chars = 0usize;
        let mut next_start = end_line;
        while next_start > start_line + 1 {
            let prev_len = lines[next_start - 1].chars().count() + 1;
            if back_chars + prev_len > overlap {
                break;
            }
            back_chars += prev_len;
            next_start -= 1;
        }
        start_line = next_start.max(start_line + 1);
    }

    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_long_header_into_overlapping_chunks() {
        let sample = (0..120)
            .map(|i| format!("int melawy_api_func_{i}(int arg_{i}, const char *buf);"))
            .collect::<Vec<_>>()
            .join("\n");
        let chunks = chunk_document(
            Path::new("/usr/include/melawy/api.h"),
            DocKind::Header,
            &sample,
            600,
            100,
        );
        assert!(chunks.len() >= 4);
        assert_eq!(chunks[0].package_name, "melawy");
        assert!(
            chunks[0]
                .text
                .starts_with("File: /usr/include/melawy/api.h")
        );
    }
}
