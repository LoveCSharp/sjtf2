# 本地开发入口（Windows pwsh 下直接 `just <recipe>`）
set shell := ["pwsh", "-NoProfile", "-c"]

build:
    cargo build --release

test:
    cargo test

fmt:
    cargo fmt --all

clippy:
    cargo clippy --all-targets -- -D warnings

# 交叉构建三目标（需要对应 target 已 rustup target add）
cross-win:
    cargo build --release --target x86_64-pc-windows-msvc

cross-linux:
    cargo build --release --target x86_64-unknown-linux-gnu

cross-mac:
    cargo build --release --target aarch64-apple-darwin
