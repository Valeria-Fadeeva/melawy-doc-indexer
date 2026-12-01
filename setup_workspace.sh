#!/usr/bin/env bash
set -euo pipefail

# Скрипт инициализации Cargo-проекта для melawy-doc-indexer (Edition 2024, AGPL-3.0-or-later)
# Инвариант: ни одной версии крейта не вписывается вручную,
# все зависимости устанавливаются строго через CLI `cargo add`.

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE}")" && pwd)"
cd "$ROOT_DIR"

mkdir -p src scripts packaging

if [ ! -f LICENSE ] && [ -f ../persona-chat-platform/LICENSE ]; then
    cp ../persona-chat-platform/LICENSE ./LICENSE
fi

cat > Cargo.toml <<'EOF'
[package]
name = "melawy-doc-indexer"
version = "0.1.0"
edition = "2024"
license = "AGPL-3.0-or-later"
authors = ["Valeria Fadeeva <valeria.fadeeva.me+melawy@gmail.com>"]

[lints.rust]
unsafe_code = "forbid"

[lints.clippy]
unwrap_used = "deny"
expect_used = "deny"
panic = "deny"
todo = "deny"
unimplemented = "deny"
dbg_macro = "deny"
EOF

if [ ! -f src/main.rs ]; then
    cat > src/main.rs <<'EOF'
fn main() {
    println!("melawy-doc-indexer initialized");
}
EOF
fi

# Добавление актуальных зависимостей строго через cargo add
cargo add tokio --features full
cargo add reqwest --no-default-features --features json
cargo add sqlx --features runtime-tokio,sqlite
cargo add serde --features derive
cargo add serde_json
cargo add toml
cargo add blake3
cargo add flate2
cargo add clap --features derive
cargo add walkdir
cargo add uuid --features v5
cargo add anyhow
cargo add tracing
cargo add tracing-subscriber --features env-filter,fmt

cargo check
echo "Проект melawy-doc-indexer успешно инициализирован и проверен!"
