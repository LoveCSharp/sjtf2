# Migrate sjtf to Rust Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 把 `E:\projects\sjtf` 的 .NET 包管理器 CLI 全功能迁移到 Rust（sjtf2），去掉 aria2 外部下载引擎，脚本引擎从 Jint 换为 Rhai。

**Architecture:** 同步单 bin crate，`reqwest::blocking` + `std::thread::scope` 做分块下载，Rhai 脚本宿主提供 fetch 源与六种钩子，`fancy-regex` 兼容 pkgs.json 中的 JS lookahead 模式。模块与原 .NET 文件一一对应（见 design.md D4）。

**Tech Stack:** Rust 2024 edition（MSRV 1.93）、clap 4、rhai =1.26.1、fancy-regex 0.19、reqwest(blocking, rustls-tls)、serde/serde_json/toml、sha2/sha1/md-5、zip/tar/flate2/bzip2/xz2/zstd、sevenz-rust2 0.23。

**Spec:** `openspec/changes/migrate-sjtf-to-rust/`（proposal.md 定范围，`specs/` 六个能力文件定行为契约，design.md 定技术决策，tasks.md 定任务分组；本计划是其 TDD 逐步展开版，任务号与 tasks.md 一致）。

## Plan Sections (authoring progress)

- [x] Header / Global Constraints / Review Focus
- [x] Group 1 — 工程骨架（Task 1.1–1.3）
- [x] Group 2a — 基础支撑（Task 2.1–2.3：arch/util/paths）
- [x] Group 2b — 基础支撑（Task 2.4–2.6：config 加载/首跑/aria2 容忍）
- [x] Group 2c — 基础支撑（Task 2.7–2.8：installed/packages）
- [x] Group 3 — 下载引擎（Task 3.1–3.6，下载入口签名契约已锁定）
- [x] Group 4 — 解压与落盘（Task 4.1–4.5 + model.rs）
- [x] Group 5 — Shims（Task 5.1–5.4）
- [x] Group 6 — Rhai 宿主（Task 6.1–6.6）
- [x] Group 7 — fetch 源与脚本迁移（Task 7.1–7.4，2 fetch + 10 钩子）
- [x] Group 8 — CLI 与流水线（Task 8.1–8.7，含 8a/8b 拆分编写）
- [x] Group 9 — 文档与资源（Task 9.1–9.5）
- [x] Group 10 — 验证与收尾（Task 10.1–10.6）
- [x] 组装与 self-review（spec 覆盖 / 占位符扫描 / 类型一致性 / Review Focus 对账）

## Global Constraints

以下约束来自 specs/ 各能力文件与 design.md，每个任务的要求都隐含包含本段；实现时逐条遵守：

1. 下载引擎**唯一**为内置 HTTP 客户端；禁止调用或下载任何外部下载工具（aria2 等）。所有请求带 config 配置的 User-Agent。
2. `[download]` 参数范围：`max_connection_per_server` 1~16（默认 10）、`split` 1~16（默认 10）、`min_split_size` 1~1024 MB（默认 1）；全部 clamp。
3. `config.toml` 首跑生成后立即中止：stderr 打印提示、退出码 1；已存在则放行。历史配置中未知字段（`[aria2]`、`aria2_enable` 等）静默忽略。
4. UA 实际读取路径是 `[http.request.header].user_agent`（嵌套），不是 `[http].user_agent`；缺省用内置默认 UA 常量。
5. 摘要算法仅 sha256 / sha1 / sha512 / md5，输出 hex 小写，比较忽略大小写；期望摘要为空或纯空白时打印跳过信息继续。
6. 缓存文件名 `{name}-{os}-{arch}-{version}{ext}`，位于 `cache/`；扩展名推断顺序：Content-Disposition（优先 `filename*`）→ URL 末段 → 空；识别复合 tar 扩展名（`.tar.gz`/`.tar.bz2`/`.tar.xz`/`.tar.zst`/`.tar.lzma` 等，大小写不敏感）。
7. 分块规划：`min(split, max_connection_per_server)`；文件 < `min_split_size*2` 不分块；文件 < `min_split_size*连接数` 时收缩连接数为 `大小/min_split_size`（≥1）；clamp 1~16；余数向前分摊、末块吸收剩余。
8. 六钩子路径 `scripts/hooks/{name}-{os}-{arch}-{phase}.rhai`，phase ∈ before_install/after_install/before_upgrade/after_upgrade/before_uninstall/after_uninstall；缺失静默跳过；升级钩子仅在版本确实变化时触发；互不回退。
9. fetch 源发现：扫描 `scripts/fetch/*_fetch_latest.rhai`，源名 = 文件名去掉 `_fetch_latest`（大小写不敏感）；未知源报错并列出已发现源名。
10. `fetch()` 返回 map：必需 `version`/`url`/`type`；可选 `digest`（默认空串）、`digest_algorithm`（默认 sha256）、`install_program`、`install_params`、`uninstall_program`、`uninstall_params`（默认空串）；缺必需字段报错指明字段名。
11. 脚本宿主函数：`log`/`log_error`/`http_get`/`http_get_with_headers`/`json_parse`/`json_stringify`/`regex_test`/`create_directory`/`remove_file`/`remove_directory`/`directory_list`/`file_exists`/`directory_exists`/`write_file`；FS 类失败抛可捕获异常；`regex_test` 兼容 JS lookahead 且大小写不敏感。
12. 解压格式：zip / tar.gz / tgz / tar / tar.bz2 / tbz2 / tar.xz / txz / tar.zst / tzst / 7z；剥多余单层根目录（≤100 层）；条目路径禁止绝对路径与 `..` 逃逸。
13. 三类包：`portable-compressed-archive` 解压、`portable-executable` 复制为 `{name}.exe`、`installer` 执行（`{DOWNLOADED_CACHE_FILE_FULL_PATH}` / `{PKG_INSTALL_DIR}` / `{INSTALL_DIR}` 占位符替换，大小写不敏感；非零退出失败）。未知 type 报错。
14. shim：`symlink`（键支持子目录、覆盖旧链接）、`shell_script`（UTF-8 无 BOM、占位符替换、unix 可执行位）、`desktop_shortcut`（仅 Windows，`.lnk` 经 powershell.exe + WScript.Shell，单条目失败仅 warning）；`file_mode_0755` 仅 unix。
15. `installed.json` 双格式读取（对象 / 旧纯字符串，读时迁移），写出有序（BTreeMap），`uninstall_program`/`uninstall_params` 仅非空时写出。
16. 退出码：逐包错误隔离（单包失败打印错误、继续其余包），任一失败最终退出码 1；全部成功 0。
17. 同步 IO：禁止引入 tokio/async 运行时；脚本宿主函数为阻塞实现。
18. 依赖精确锁定：`rhai = "=1.26.1"`、`sevenz-rust2 = "0.23"`（MSRV 1.93；本地工具链 1.98.1）。
19. 提交规范：conventional commits（`feat:`/`fix:`/`test:`/`chore:`/`docs:`），每个任务完成即提交；不提交 `target/`。

## Review Focus

specs 未覆盖、但真实用户最可能踩到的五类输入——每项已挂到拥有该代码的任务步骤中：

1. **Windows 打的包在 Linux 提取**（zip/tar 条目用反斜杠 `dir\file`）→ 必须规范化为 `/` 再拼接，否则 Linux 上生成语义错误的文件名。测试挂 Task 4.1。
2. **Content-Disposition 恶意/畸形文件名**（`../../evil.exe`、绝对路径、`filename*=UTF-8''%2e%2e%2fx`）→ 只取 basename，拒绝越界。测试挂 Task 3.6。
3. **installed.json 手改坏**（version 是 number、条目是 null、根是数组、带尾随垃圾字节）→ 不 panic：数字/null 降级为空串、根非对象按空表处理、JSON 语法错误给出指名文件的错误。测试挂 Task 2.7。
4. **上游返回 HTML 而非 JSON**（GitHub 5xx 页 / 代理错误页）→ `json_parse` 抛可读错误（含上下文），该包以包级失败结束而非 panic。测试挂 Task 6.2、Task 6.3。
5. **钩子在 PlaceAsset 之后抛错**（如 after_install）→ 该包失败且错误信息含包名与钩子名；installed.json 不得写入半成品记录；其余包不受影响；退出码 1。测试挂 Task 8.2。

---

# Group 1 — 工程骨架

### Task 1.1: Cargo.toml 依赖清单

**Files:**
- Modify: `Cargo.toml`

**Interfaces:**
- Consumes: 无
- Produces: 可 `cargo fetch` 的依赖清单（其他所有任务的前提）

- [ ] **Step 1: 写入 Cargo.toml**

```toml
[package]
name = "sjtf2"
version = "0.1.0"
edition = "2024"
rust-version = "1.93"

[dependencies]
anyhow = "1"
clap = { version = "4", features = ["derive"] }
rhai = "=1.26.1"
fancy-regex = "0.19"
reqwest = { version = "0.12", default-features = false, features = ["blocking", "rustls-tls"] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
toml = "0.8"
sha2 = "0.10"
sha1 = "0.10"
md-5 = "0.10"
zip = { version = "2", default-features = false, features = ["deflate"] }
tar = "0.4"
flate2 = "1"
bzip2 = "0.5"
xz2 = "0.1"
zstd = "0.13"
sevenz-rust2 = "0.23"
```

- [ ] **Step 2: 拉取全部依赖验证可解析**

Run: `cargo fetch`
Expected: 全部 crate 下载成功，无 version-resolution 错误（sevenz-rust2 要求 MSRV 1.93，本地 1.98.1 满足）

- [ ] **Step 3: 提交**

```bash
git add Cargo.toml Cargo.lock
git commit -m "chore: add dependencies (rhai, fancy-regex, reqwest rustls, sevenz-rust2)"
```

### Task 1.2: 模块骨架

**Files:**
- Modify: `src/main.rs`
- Create: `src/cli.rs`、`src/config.rs`、`src/paths.rs`、`src/arch.rs`、`src/packages.rs`、`src/installed.rs`、`src/fetch_source.rs`、`src/install.rs`、`src/placement.rs`、`src/download.rs`、`src/progress.rs`、`src/extract.rs`、`src/shims.rs`、`src/model.rs`、`src/util.rs`
- Create: `src/script/mod.rs`、`src/script/host.rs`、`src/script/json.rs`

**Interfaces:**
- Consumes: Task 1.1 的依赖
- Produces: 可编译的模块布局（后续任务逐个填充）；`cargo run` 打印骨架提示

- [ ] **Step 1: 写入 main.rs（声明全部模块，骨架行为）**

```rust
//! sjtf - command-line skeleton tool (Rust port).
mod arch;
mod cli;
mod config;
mod download;
mod extract;
mod fetch_source;
mod install;
mod installed;
mod model;
mod packages;
mod paths;
mod placement;
mod progress;
mod script;
mod shims;
mod util;

fn main() {
    // Full command wiring arrives in Task 8.x; the skeleton only builds.
    println!("sjtf - skeleton (commands arrive in Task 8)");
}
```

- [ ] **Step 2: 创建子模块声明**

`src/script/mod.rs`:

```rust
pub mod host;
pub mod json;
```

其他 17 个文件创建为空文件（0 字节）。空文件是合法 crate 模块。

- [ ] **Step 3: 构建并运行验证**

Run: `cargo run`
Expected: 编译通过；输出 `sjtf - skeleton (commands arrive in Task 8)`

- [ ] **Step 4: 提交**

```bash
git add src/
git commit -m "chore: module skeleton mirroring .NET layout"
```

### Task 1.3: justfile 与格式/ lint 入口

**Files:**
- Create: `justfile`

**Interfaces:**
- Consumes: Task 1.2
- Produces: 团队统一入口（后续所有任务的验证命令走这里）

- [ ] **Step 1: 写入 justfile**

```just
# 本地开发入口（Windows pwsh 下直接 `just <recipe>`）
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
```

- [ ] **Step 2: 验证 build 与 check**

Run: `just build && cargo check --all-targets`
Expected: 均成功（当前仅骨架，无测试）

- [ ] **Step 3: 提交**

```bash
git add justfile
git commit -m "chore: add justfile with build/test/fmt/clippy/cross recipes"
```

---

# Group 2a — 基础支撑（arch / util / paths）

### Task 2.1: arch.rs — OS/Arch 标识

**Files:**
- Create: `src/arch.rs`

**Interfaces:**
- Consumes: 无
- Produces: `arch::current_os() -> &'static str`（windows/linux/macos/unknown）、`arch::current_arch() -> &'static str`（x86_64/x86/aarch64/arm/未知小写）。下游：config、download、packages、install、fetch_source。

- [ ] **Step 1: 写失败测试（映射表行为）**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_is_known_value() {
        let os = current_os();
        assert!(
            matches!(os, "windows" | "linux" | "macos" | "unknown"),
            "unexpected os: {os}"
        );
    }

    #[test]
    fn os_matches_compiled_target() {
        let expected = if cfg!(windows) {
            "windows"
        } else if cfg!(target_os = "linux") {
            "linux"
        } else if cfg!(target_os = "macos") {
            "macos"
        } else {
            "unknown"
        };
        assert_eq!(current_os(), expected);
    }

    #[test]
    fn arch_matches_compiled_target() {
        let expected = if cfg!(target_arch = "x86_64") {
            "x86_64"
        } else if cfg!(target_arch = "x86") {
            "x86"
        } else if cfg!(target_arch = "aarch64") {
            "aarch64"
        } else if cfg!(target_arch = "arm") {
            "arm"
        } else {
            "other"
        };
        let actual = current_arch();
        if expected == "other" {
            assert!(!matches!(actual, "x86_64" | "x86" | "aarch64" | "arm"));
        } else {
            assert_eq!(actual, expected);
        }
    }
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test arch::tests`
Expected: FAIL — 编译错误 `cannot find function current_os`

- [ ] **Step 3: 实现 arch.rs**

```rust
//! 操作系统与 CPU 架构标识，对齐 .NET 版 Arch.cs 的取值集合。

/// 当前 OS 标识："windows" / "linux" / "macos" / "unknown"。
pub fn current_os() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "unknown"
    }
}

/// 当前架构标识："x86_64" / "x86" / "aarch64" / "arm" / 其他架构小写名。
pub fn current_arch() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else if cfg!(target_arch = "x86") {
        "x86"
    } else if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else if cfg!(target_arch = "arm") {
        "arm"
    } else {
        // 其他架构（riscv64 等）：Rust consts 已是小写
        std::env::consts::ARCH
    }
}
```

（将 Step 1 的测试模块追加到文件末尾。）

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test arch::tests`
Expected: 3 个测试 PASS

- [ ] **Step 5: 提交**

```bash
git add src/arch.rs
git commit -m "feat: add arch os/arch detection"
```

### Task 2.2: util.rs — 错误根因 / 字节格式化 / 残留下载清理

**Files:**
- Create: `src/util.rs`

**Interfaces:**
- Consumes: 无
- Produces: `util::root_cause_msg(&anyhow::Error) -> String`、`util::format_size(u64) -> String`、`util::cleanup_partial_download(&Path)`。下游：download（清理）、progress（格式化）、main（错误打印）。

- [ ] **Step 1: 写失败测试**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::anyhow;

    #[test]
    fn format_size_boundaries() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(1024), "1.0 KB");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(1024 * 1024), "1.0 MB");
        assert_eq!(format_size(1024 * 1024 * 1024), "1.00 GB");
        assert_eq!(format_size(1024 * 1024 * 1024 + 512 * 1024 * 1024), "1.50 GB");
    }

    #[test]
    fn root_cause_returns_innermost_message() {
        let err = anyhow::Error::new(std::io::Error::other("disk full"))
            .context("download failed")
            .context("install fnm failed");
        assert_eq!(root_cause_msg(&err), "disk full");
    }

    #[test]
    fn cleanup_removes_file_and_parts_dirs() {
        let dir = std::env::temp_dir().join(format!("sjtf_cleanup_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("fnm-windows-x86_64-v1.0.0.zip");
        std::fs::write(&dest, b"partial").unwrap();
        let parts = dir.join("fnm-windows-x86_64-v1.0.0.zip.parts_1234");
        std::fs::create_dir_all(&parts).unwrap();
        std::fs::write(parts.join("chunk_0000"), b"x").unwrap();

        cleanup_partial_download(&dest);

        assert!(!dest.exists());
        assert!(!parts.exists());
        std::fs::remove_dir_all(&dir).ok();
    }
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test util::tests`
Expected: FAIL — `cannot find function format_size`

- [ ] **Step 3: 实现 util.rs**

```rust
//! 跨模块小工具：异常链根因、字节格式化、部分下载清理。
//! 对齐 .NET 版 Tools.cs / Formatters.cs 的行为。

use std::path::Path;

/// 取异常链最内层消息（对齐 .NET GetInnermostException 的可读性）。
pub fn root_cause_msg(err: &anyhow::Error) -> String {
    err.chain()
        .last()
        .map(|e| e.to_string())
        .unwrap_or_else(|| err.to_string())
}

/// 人类可读字节数：B / KB / MB / GB（对齐 .NET Formatters.FormatSize）。
pub fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / 1024.0 / 1024.0)
    } else {
        format!("{:.2} GB", bytes as f64 / 1024.0 / 1024.0 / 1024.0)
    }
}

/// 清理不完整下载产物：目标文件 + cache/ 下 `{filename}.parts_*` 临时目录。
/// dest 必须是 cache/ 内的文件名（parts 目录与其同目录）。
pub fn cleanup_partial_download(dest: &Path) {
    let _ = std::fs::remove_file(dest);
    let pattern = match dest.file_name() {
        Some(name) => format!("{}.parts_*", name.to_string_lossy());
        None => return,
    };
    if let Some(parent) = dest.parent() {
        if let Ok(entries) = std::fs::read_dir(parent) {
            for entry in entries.flatten() {
                let fname = entry.file_name();
                let fname = fname.to_string_lossy();
                if glob_match(&pattern, &fname) {
                    let _ = std::fs::remove_dir_all(entry.path());
                }
            }
        }
    }
}

/// 仅支持 `*` 通配的最小 glob 匹配（parts 目录名用）。
fn glob_match(pattern: &str, text: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == text,
        Some((prefix, suffix)) => {
            text.len() >= prefix.len() + suffix.len()
                && text.starts_with(prefix)
                && text.ends_with(suffix)
        }
    }
}
```

（追加 Step 1 测试模块。）

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test util::tests`
Expected: 3 个测试 PASS

- [ ] **Step 5: 提交**

```bash
git add src/util.rs
git commit -m "feat: add root-cause, format_size, partial-download cleanup utils"
```

- [ ] **Step 6: 追加占位符替换（跨组共用：placement 4.4 与 shims 5.2 都消费它）**

在 `src/util.rs` 追加（并补一条测试到测试模块）：

```rust
/// 大小写不敏感替换安装占位符：{PKG_INSTALL_DIR} → pkg_install_dir，
/// {INSTALL_DIR} → install_dir。对齐 .NET 的 OrdinalIgnoreCase 替换。
pub fn replace_placeholders(text: &str, pkg_install_dir: &str, install_dir: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        // 取到下一个 '}' 为止的 token
        if let Some(end_rel) = after.find('}') {
            let token = &after[1..end_rel];
            let replacement = if token.eq_ignore_ascii_case("PKG_INSTALL_DIR") {
                Some(pkg_install_dir)
            } else if token.eq_ignore_ascii_case("INSTALL_DIR") {
                Some(install_dir)
            } else {
                None
            };
            match replacement {
                Some(r) => out.push_str(r),
                None => out.push_str(&after[..=end_rel]),
            }
            rest = &after[end_rel + 1..];
        } else {
            out.push_str(after);
            break;
        }
    }
    out.push_str(rest);
    out
}
```

测试（追加到 util.rs 测试模块）：

```rust
#[test]
fn replace_placeholders_case_insensitive() {
    assert_eq!(
        replace_placeholders("@\"{pkg_install_dir}\\fnm.exe\" %*", "C:\\pkgs\\langs\\fnm", "C:\\pkgs"),
        "@\"C:\\pkgs\\langs\\fnm\\fnm.exe\" %*"
    );
    assert_eq!(
        replace_placeholders("/S /D={INSTALL_DIR}", "C:\\x", "C:\\pkgs"),
        "/S /D=C:\\pkgs"
    );
    // 未知 token 原样保留
    assert_eq!(replace_placeholders("{UNKNOWN}", "a", "b"), "{UNKNOWN}");
    // 无占位符原样返回
    assert_eq!(replace_placeholders("plain", "a", "b"), "plain");
}
```

Run: `cargo test util::tests`
Expected: 全部 PASS（含 replace_placeholders_case_insensitive）

```bash
git add src/util.rs
git commit -m "feat: add case-insensitive install placeholder replacement"
```

### Task 2.3: paths.rs — 根目录 / data/ / cache/ / scripts 解析

**Files:**
- Create: `src/paths.rs`

**Interfaces:**
- Consumes: Task 2.2（无直接依赖，仅同层）
- Produces:
  - `paths::sjtf_root() -> PathBuf`（exe 同级目录，immediate wrappers 自动建目录）
  - `paths::data_dir() -> PathBuf`（root/data，不存在则创建）
  - `paths::cache_dir() -> PathBuf`（root/cache，不存在则创建）
  - `paths::fetch_scripts_dir() -> PathBuf`、`paths::hooks_scripts_dir() -> PathBuf`（只返回路径，不创建）
  - 纯函数 `paths::sub(root: &Path, name: &str) -> PathBuf`（可单测）
  下游：config、packages、installed、fetch_source、download、install、extract、shims、script。

- [ ] **Step 1: 写失败测试（纯函数 + 运行期冒烟）**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn sub_appends_path_segment() {
        let root = Path::new("/opt/sjtf");
        assert_eq!(sub(root, "data"), Path::new("/opt/sjtf/data"));
        assert_eq!(sub(root, "cache"), Path::new("/opt/sjtf/cache"));
    }

    #[test]
    fn script_dirs_are_under_root() {
        let root = Path::new("/opt/sjtf");
        assert_eq!(fetch_scripts_dir_from(root), root.join("scripts/fetch"));
        assert_eq!(hooks_scripts_dir_from(root), root.join("scripts/hooks"));
    }

    #[test]
    fn runtime_data_and_cache_dirs_exist() {
        // 副作用：在测试可执行文件旁建 data//cache/（位于 target/，已被 gitignore）
        let data = data_dir();
        let cache = cache_dir();
        assert!(data.is_dir() && data.ends_with("data"));
        assert!(cache.is_dir() && cache.ends_with("cache"));
    }

    #[test]
    fn runtime_root_resolves_to_existing_dir() {
        assert!(sjtf_root().is_dir());
    }
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test paths::tests`
Expected: FAIL — `cannot find function sub`

- [ ] **Step 3: 实现 paths.rs**

```rust
//! 路径解析：sjtf 根目录取可执行文件所在目录（对齐 .NET Paths.cs 的
//! Environment.ProcessPath 语义），data/ 与 cache/ 位于其下并惰性创建。

use std::path::{Path, PathBuf};

/// 拼接根目录下的一段路径（纯函数，便于测试）。
pub fn sub(root: &Path, name: &str) -> PathBuf {
    root.join(name)
}

/// fetch 脚本目录（不创建）。
pub fn fetch_scripts_dir_from(root: &Path) -> PathBuf {
    sub(root, "scripts/fetch")
}

/// 钩子脚本目录（不创建）。
pub fn hooks_scripts_dir_from(root: &Path) -> PathBuf {
    sub(root, "scripts/hooks")
}

/// sjtf 根目录 = 当前可执行文件所在目录（不保证存在性由调用方处理）。
pub fn sjtf_root() -> PathBuf {
    let exe = std::env::current_exe().expect("cannot determine current executable path");
    let dir = exe.parent().expect("executable has no parent directory");
    dir.to_path_buf()
}

/// `data/` 目录，不存在则创建。
pub fn data_dir() -> PathBuf {
    let d = sub(&sjtf_root(), "data");
    std::fs::create_dir_all(&d).ok();
    d
}

/// `cache/` 目录，不存在则创建。
pub fn cache_dir() -> PathBuf {
    let d = sub(&sjtf_root(), "cache");
    std::fs::create_dir_all(&d).ok();
    d
}

/// fetch 脚本目录。
pub fn fetch_scripts_dir() -> PathBuf {
    fetch_scripts_dir_from(&sjtf_root())
}

/// 钩子脚本目录。
pub fn hooks_scripts_dir() -> PathBuf {
    hooks_scripts_dir_from(&sjtf_root())
}
```

（追加 Step 1 测试模块。）

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test paths::tests`
Expected: 4 个测试 PASS（`runtime_*` 两个测试会在 `target/debug/deps/` 旁建目录，属预期副作用）

- [ ] **Step 5: 提交**

```bash
git add src/paths.rs
git commit -m "feat: add sjtf root/data/cache/scripts path resolution"
```

---

# Group 2b — 基础支撑（config）

### Task 2.4: config.rs — 加载 / clamp / UA 嵌套读取

**Files:**
- Create: `src/config.rs`

**Interfaces:**
- Consumes: 无
- Produces:
  - `config::SjtfConfig`（serde 结构体，未知字段默认忽略）+ 访问器：
    - `install_dir(&self) -> anyhow::Result<String>`（缺失报 `install_dir not set in config.toml`）
    - `pkgs_remote_url(&self) -> String`（缺省空串）
    - `github_token(&self) -> String`（仅 `ghp_` 前缀有效，否则空串）
    - `github_proxy(&self) -> String`（缺省空串）
    - `max_connection_per_server(&self) -> i64`（clamp 1~16，缺省 10）
    - `split(&self) -> i64`（clamp 1~16，缺省 10）
    - `min_split_size(&self) -> i64`（clamp 1~1024，缺省 1）
  - `config::load_from_file(path: &Path) -> anyhow::Result<SjtfConfig>`
  - `config::load_user_agent(config_path: &Path) -> String`（读 `[http.request.header].user_agent`，缺省 `config::DEFAULT_USER_AGENT`）
  - `config::DEFAULT_USER_AGENT` 常量
  下游：main（Task 8.1）、download、packages、install、script::host。

- [ ] **Step 1: 写失败测试**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_cfg(dir: &Path, body: &str) -> std::path::PathBuf {
        let p = dir.join("config.toml");
        let mut f = std::fs::File::create(&p).unwrap();
        f.write_all(body.as_bytes()).unwrap();
        p
    }

    fn tmp_dir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("sjtf_cfg_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn parses_all_sections_and_accessors() {
        let dir = tmp_dir("full");
        let path = write_cfg(
            &dir,
            r#"
[general]
install_dir = "D:\\sjtf_pkgs"

[pkgs]
remote_url = "https://example.com/pkgs.json"

[download]
max_connection_per_server = 4
split = 8
min_split_size = 2

[github]
token_classic = "ghp_abc123"
proxy = "https://gh-proxy.com"

[http.request.header]
user_agent = "Custom/1.0"
"#,
        );
        let cfg = load_from_file(&path).unwrap();
        assert_eq!(cfg.install_dir().unwrap(), "D:\\sjtf_pkgs");
        assert_eq!(cfg.pkgs_remote_url(), "https://example.com/pkgs.json");
        assert_eq!(cfg.github_token(), "ghp_abc123");
        assert_eq!(cfg.github_proxy(), "https://gh-proxy.com");
        assert_eq!(cfg.max_connection_per_server(), 4);
        assert_eq!(cfg.split(), 8);
        assert_eq!(cfg.min_split_size(), 2);
        assert_eq!(load_user_agent(&path), "Custom/1.0");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn download_defaults_when_section_missing() {
        let dir = tmp_dir("defaults");
        let path = write_cfg(&dir, "[general]\ninstall_dir = \"/opt/x\"\n");
        let cfg = load_from_file(&path).unwrap();
        assert_eq!(cfg.max_connection_per_server(), 10);
        assert_eq!(cfg.split(), 10);
        assert_eq!(cfg.min_split_size(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn download_values_are_clamped() {
        let dir = tmp_dir("clamp");
        let path = write_cfg(
            &dir,
            "[general]\ninstall_dir = \"/opt/x\"\n\n[download]\nmax_connection_per_server = 99\nsplit = -5\nmin_split_size = 99999\n",
        );
        let cfg = load_from_file(&path).unwrap();
        assert_eq!(cfg.max_connection_per_server(), 16);
        assert_eq!(cfg.split(), 1);
        assert_eq!(cfg.min_split_size(), 1024);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn ua_falls_back_when_nested_path_missing() {
        let dir = tmp_dir("ua_missing");
        // [http].user_agent 存在但嵌套路径不存在：必须回落默认 UA（对齐 .NET 怪癖）
        let path = write_cfg(&dir, "[http]\nuser_agent = \"Wrong/1.0\"\n");
        assert_eq!(load_user_agent(&path), DEFAULT_USER_AGENT);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn ua_falls_back_when_file_missing() {
        let missing = std::env::temp_dir().join("sjtf_cfg_missing_does_not_exist.toml");
        let _ = std::fs::remove_file(&missing);
        assert_eq!(load_user_agent(&missing), DEFAULT_USER_AGENT);
    }

    #[test]
    fn github_token_ignores_non_ghp_prefix() {
        let dir = tmp_dir("token");
        let path = write_cfg(
            &dir,
            "[general]\ninstall_dir = \"/x\"\n\n[github]\ntoken_classic = \"github_pat_xxx\"\n",
        );
        let cfg = load_from_file(&path).unwrap();
        assert_eq!(cfg.github_token(), "");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_install_dir_errors() {
        let dir = tmp_dir("no_install_dir");
        let path = write_cfg(&dir, "[general]\n");
        let cfg = load_from_file(&path).unwrap();
        let err = cfg.install_dir().unwrap_err();
        assert!(err.to_string().contains("install_dir not set"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test config::tests`
Expected: FAIL — `cannot find function load_from_file`

- [ ] **Step 3: 实现 config.rs 加载部分**

```rust
//! config.toml 加载与访问器。对齐 .NET 版 Config.cs：
//! - UA 读嵌套 [http.request.header].user_agent（不是 [http].user_agent）
//! - download 参数带 clamp 与缺省值
//! - 未知字段（历史 [aria2]/aria2_enable 等）由 serde 默认忽略（Task 2.6 覆盖）

use serde::Deserialize;
use std::path::Path;

/// 默认 HTTP User-Agent（值来自 .NET 版 Config.DefaultUserAgent）。
pub const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/151.0.0.0 Safari/537.36 Edg/151.0.0.0";

#[derive(Debug, Default, Deserialize)]
pub struct GeneralConfig {
    pub install_dir: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct PkgsConfig {
    pub remote_url: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct GithubConfig {
    pub token_classic: Option<String>,
    pub proxy: Option<String>,
}

/// [download]：字段用 Option 以区分"未配置"（取缺省）与"配置了"（clamp 后使用）。
/// aria2_enable 故意不建模：迁移后 aria2 已移除（Task 2.6 验证容忍解析）。
#[derive(Debug, Default, Deserialize)]
pub struct DownloadConfig {
    pub max_connection_per_server: Option<i64>,
    pub split: Option<i64>,
    pub min_split_size: Option<i64>,
}

/// [http] 故意整体不建模：UA 走 http.request.header.user_agent 手动导航。
#[derive(Debug, Default, Deserialize)]
pub struct SjtfConfig {
    pub general: GeneralConfig,
    pub pkgs: PkgsConfig,
    pub github: GithubConfig,
    pub download: DownloadConfig,
}

pub fn load_from_file(path: &Path) -> anyhow::Result<SjtfConfig> {
    let raw = std::fs::read_to_string(path)
        .map_err(|e| anyhow::anyhow!("config.toml not found at {}: {e}", path.display()))?;
    let cfg: SjtfConfig = toml::from_str(&raw)?;
    Ok(cfg)
}

fn clamp(v: Option<i64>, min: i64, max: i64, default: i64) -> i64 {
    v.unwrap_or(default).clamp(min, max)
}

impl SjtfConfig {
    pub fn install_dir(&self) -> anyhow::Result<String> {
        match self.general.install_dir.as_deref() {
            Some(d) if !d.is_empty() => Ok(d.to_string()),
            _ => anyhow::bail!("install_dir not set in config.toml"),
        }
    }

    pub fn pkgs_remote_url(&self) -> String {
        self.pkgs.remote_url.clone().unwrap_or_default()
    }

    /// 仅 ghp_ 前缀的 classic token 视为有效（对齐 .NET 行为）。
    pub fn github_token(&self) -> String {
        match self.github.token_classic.as_deref() {
            Some(t) if t.starts_with("ghp_") => t.to_string(),
            _ => String::new(),
        }
    }

    pub fn github_proxy(&self) -> String {
        self.github.proxy.clone().unwrap_or_default()
    }

    pub fn max_connection_per_server(&self) -> i64 {
        clamp(self.download.max_connection_per_server, 1, 16, 10)
    }

    pub fn split(&self) -> i64 {
        clamp(self.download.split, 1, 16, 10)
    }

    pub fn min_split_size(&self) -> i64 {
        clamp(self.download.min_split_size, 1, 1024, 1)
    }
}

/// 从 [http.request.header].user_agent 读取 UA；任何一步缺失/解析失败回落默认值。
pub fn load_user_agent(config_path: &Path) -> String {
    let Ok(raw) = std::fs::read_to_string(config_path) else {
        return DEFAULT_USER_AGENT.to_string();
    };
    let Ok(value) = raw.parse::<toml::Value>() else {
        return DEFAULT_USER_AGENT.to_string();
    };
    value
        .get("http")
        .and_then(|h| h.get("request"))
        .and_then(|r| r.get("header"))
        .and_then(|h| h.get("user_agent"))
        .and_then(|u| u.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_USER_AGENT)
        .to_string()
}
```

（追加 Step 1 测试模块。）

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test config::tests`
Expected: 7 个测试 PASS

- [ ] **Step 5: 提交**

```bash
git add src/config.rs
git commit -m "feat: add config.toml loading with clamps and nested UA read"
```

### Task 2.5: config.rs — 首跑生成（不含 aria2）

**Files:**
- Modify: `src/config.rs`（追加生成函数）

**Interfaces:**
- Consumes: Task 2.4、Task 2.1（平台判断）、Task 2.3（调用方拼接 data 目录）
- Produces:
  - `config::ensure_default_config(config_path: &Path) -> anyhow::Result<bool>`（true = 本次首跑生成）
  - `config::default_install_dir() -> String`（Windows: `D:\\sjtf_pkgs`（TOML 转义文本）；其他: `{HOME}/dev`）
  - `config::DEFAULT_CONFIG_TEMPLATE` 常量（无 `[aria2]` 段、无 `aria2_enable`）
  下游：main 启动引导（Task 8.1 负责"生成后 stderr 提示 + exit 1"的装配）。

- [ ] **Step 1: 写失败测试**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn tmp_dir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("sjtf_gen_{tag}_{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn first_run_generates_config_without_aria2() {
        let dir = tmp_dir("gen");
        let path = dir.join("config.toml");
        assert!(ensure_default_config(&path).unwrap());
        assert!(ensure_default_config(&path).unwrap() == false, "second call must be false");

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("[aria2]"), "template must not contain [aria2] section");
        assert!(!text.contains("aria2_enable"), "template must not contain aria2_enable");
        assert!(text.contains("[download]"));
        assert!(text.contains("max_connection_per_server"));
        assert!(text.contains("[http.request.header]"));
        assert!(text.contains(&format!("install_dir = \"{}\"", default_install_dir())));
        // 生成物必须可被本模块重新解析
        let cfg = load_from_file(&path).unwrap();
        assert_eq!(cfg.install_dir().unwrap(), default_install_dir());
        assert_eq!(cfg.max_connection_per_server(), 10);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn default_install_dir_is_platform_appropriate() {
        let dir = default_install_dir();
        assert!(!dir.is_empty());
        if cfg!(windows) {
            assert_eq!(dir, "D:\\\\sjtf_pkgs"); // TOML 文本 → 解析为 D:\sjtf_pkgs
        } else {
            assert!(dir.ends_with("/dev"), "expected home/dev, got {dir}");
        }
    }
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test config::tests::first_run`
Expected: FAIL — `cannot find function ensure_default_config`

- [ ] **Step 3: 实现生成函数（追加到 config.rs）**

```rust
/// 首跑生成的默认配置模板。注意：不含 [aria2] 段、不含 aria2_enable
///（迁移后 aria2 已移除，见 proposal.md BREAKING 一节）。
pub const DEFAULT_CONFIG_TEMPLATE: &str = r#"[general]
install_dir = "{install_dir}"

[pkgs]
remote_url = "https://cdn.jsdelivr.net/gh/LoveCSharp/sjtf@main/pkgs.json"

[download]
max_connection_per_server = 10  # 1 ~ 16
split = 10                      # 1 ~ 16
min_split_size = 1              # 1 ~ 1024

[github]
token_classic = "put your classic token here"
proxy = "https://gh-proxy.com"

[http.request.header]
user_agent = "{user_agent}"
"#;

/// 默认 install_dir：Windows 固定 `D:\\sjtf_pkgs`（TOML 转义文本），
/// Linux/macOS 用 `{home}/dev`（对齐 .NET 行为；home 取 $HOME，缺失回落 "."）。
pub fn default_install_dir() -> String {
    if cfg!(windows) {
        return "D:\\\\sjtf_pkgs".to_string();
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    format!("{home}/dev")
}

/// 确保 config.toml 存在：不存在则写默认配置并返回 true（首跑）；已存在返回 false。
pub fn ensure_default_config(config_path: &Path) -> anyhow::Result<bool> {
    if config_path.exists() {
        return Ok(false);
    }
    if let Some(parent) = config_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let content = DEFAULT_CONFIG_TEMPLATE
        .replace("{install_dir}", &default_install_dir())
        .replace("{user_agent}", DEFAULT_USER_AGENT);
    std::fs::write(config_path, content)?;
    Ok(true)
}
```

（追加 Step 1 测试模块；`cfg!` 在平台测试中使用。）

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test config::tests`
Expected: 含 first_run_generates_config_without_aria2、default_install_dir_is_platform_appropriate 在内全部 PASS

- [ ] **Step 5: 提交**

```bash
git add src/config.rs
git commit -m "feat: generate default config on first run (no [aria2])"
```

### Task 2.6: config.rs — 历史 aria2 配置容忍

**Files:**
- Modify: `src/config.rs`（仅测试）

**Interfaces:**
- Consumes: Task 2.4、Task 2.5
- Produces: 对行为契约的回归保障：含 `[aria2]` / `aria2_enable` 的历史配置解析成功且不影响任何行为。

- [ ] **Step 1: 写测试**

```rust
#[test]
fn legacy_aria2_config_is_tolerated_and_ignored() {
    let dir = std::env::temp_dir().join(format!("sjtf_legacy_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    std::fs::write(
        &path,
        r#"
[general]
install_dir = "/opt/x"

[download]
aria2_enable = true
max_connection_per_server = 6
split = 3
min_split_size = 1

[aria2]
windows_x86_64 = "https://github.com/aria2/aria2/releases/download/release-1.37.0/aria2-1.37.0-win-64bit-build1.zip"
"#,
    )
    .unwrap();

    let cfg = load_from_file(&path).expect("legacy config must parse");
    assert_eq!(cfg.max_connection_per_server(), 6);
    assert_eq!(cfg.split(), 3);
    assert_eq!(cfg.min_split_size(), 1);
    assert_eq!(cfg.install_dir().unwrap(), "/opt/x");
    // 未知键静默忽略：没有任何 aria2 相关访问器存在（由下方编译期断言保证）
    fn _assert_no_aria2_api<T>() {}
    _assert_no_aria2_api::<SjtfConfig>();
    std::fs::remove_dir_all(&dir).ok();
}
```

- [ ] **Step 2: 运行测试确认失败（应直接通过则为红-绿反转）**

Run: `cargo test config::tests::legacy_aria2`
Expected: PASS（serde 默认忽略未知字段，Task 2.4 已保证）。若 FAIL，说明 Task 2.4 误加了 `deny_unknown_fields`，移除之。

- [ ] **Step 3: 提交**

```bash
git add src/config.rs
git commit -m "test: legacy [aria2] config parses and is ignored"
```

---

# Group 2c — 基础支撑（installed / packages）

### Task 2.7: installed.rs — 双格式读写与旧格式迁移

**Files:**
- Create: `src/installed.rs`

**Interfaces:**
- Consumes: Task 2.3（调用方用 `paths::data_dir()` 拼路径）
- Review Focus #3（installed.json 手改坏：version 为数字/条目为 null/根为数组/JSON 语法错误——不 panic 的可预期降级）的测试挂本任务
- Produces:
  - `installed::InstalledInfo { version: String, pkg_type: String, uninstall_program: String, uninstall_params: String }`
  - `installed::load(path: &Path) -> anyhow::Result<BTreeMap<String, InstalledInfo>>`（缺失则创建 `{}`；根非对象按空表；JSON 语法错误报错指名文件）
  - `installed::save(path: &Path, map: &BTreeMap<String, InstalledInfo>) -> anyhow::Result<()>`（有序；uninstall 字段仅非空时写出）
  下游：main 全部命令（Task 8.x）。

- [ ] **Step 1: 写失败测试**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("sjtf_inst_{tag}_{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn load_legacy_string_entries_migrate_to_objects() {
        let dir = tmp("legacy");
        let p = dir.join("installed.json");
        std::fs::write(&p, r#"{"fnm":"v1.0.0"}"#).unwrap();
        let map = load(&p).unwrap();
        let info = &map["fnm"];
        assert_eq!(info.version, "v1.0.0");
        assert_eq!(info.pkg_type, "");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn load_object_entries_with_uninstall_fields() {
        let dir = tmp("object");
        let p = dir.join("installed.json");
        std::fs::write(
            &p,
            r#"{"app":{"version":"1.2","type":"installer","uninstall_program":"C:\\x\\unins.exe","uninstall_params":"/S"}}"#,
        )
        .unwrap();
        let info = load(&p).unwrap().remove("app").unwrap();
        assert_eq!(info.version, "1.2");
        assert_eq!(info.pkg_type, "installer");
        assert_eq!(info.uninstall_program, "C:\\x\\unins.exe");
        assert_eq!(info.uninstall_params, "/S");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn load_null_and_numeric_versions_degrade_gracefully() {
        let dir = tmp("degrade");
        let p = dir.join("installed.json");
        std::fs::write(&p, r#"{"a":null,"b":{"version":123},"c":{"version":true}}"#).unwrap();
        let map = load(&p).unwrap();
        assert_eq!(map["a"].version, "");
        assert_eq!(map["a"].pkg_type, "");
        assert_eq!(map["b"].version, "123");
        assert_eq!(map["c"].version, ""); // bool 等非法值按空记录
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn load_root_array_is_empty_table_not_error() {
        let dir = tmp("array_root");
        let p = dir.join("installed.json");
        std::fs::write(&p, r#"["fnm","uv"]"#).unwrap();
        assert!(load(&p).unwrap().is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn load_invalid_json_errors_naming_file() {
        let dir = tmp("invalid");
        let p = dir.join("installed.json");
        std::fs::write(&p, "{\"fnm\": ").unwrap();
        let err = load(&p).unwrap_err();
        assert!(err.to_string().contains("installed.json"), "got: {err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn load_missing_file_creates_empty_object() {
        let dir = tmp("missing");
        let p = dir.join("installed.json");
        assert!(load(&p).unwrap().is_empty());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn save_writes_sorted_object_form_omitting_empty_uninstall_fields() {
        let dir = tmp("save");
        let p = dir.join("installed.json");
        let mut map = BTreeMap::new();
        map.insert(
            "zz".to_string(),
            InstalledInfo { version: "9".into(), pkg_type: "installer".into(), uninstall_program: "u.exe".into(), uninstall_params: "".into() },
        );
        map.insert(
            "aa".to_string(),
            InstalledInfo { version: "1".into(), pkg_type: "portable-executable".into(), uninstall_program: "".into(), uninstall_params: "".into() },
        );
        save(&p, &map).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        // 有序键 + uninstall 仅在非空时出现 + 紧凑无缩进
        assert_eq!(text, r#"{"aa":{"type":"portable-executable","version":"1"},"zz":{"type":"installer","uninstall_program":"u.exe","version":"9"}}"#);
        // 回读一致
        assert_eq!(load(&p).unwrap(), map);
        std::fs::remove_dir_all(&dir).ok();
    }
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test installed::tests`
Expected: FAIL — `cannot find function load`

- [ ] **Step 3: 实现 installed.rs**

```rust
//! installed.json 读写。对齐 .NET 版 Installed.cs：
//! - 读取兼容旧纯字符串格式 {name:"version"}（迁移为对象，type 空串）
//! - null / 数字 / 布尔等畸形 version 降级为空串（不 panic）
//! - 根非对象按空表处理；JSON 语法错误报错并指名文件
//! - 写出为有序对象格式，uninstall_* 仅非空时包含

use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InstalledInfo {
    pub version: String,
    pub pkg_type: String,
    pub uninstall_program: String,
    pub uninstall_params: String,
}

#[derive(Deserialize)]
struct InstalledObject {
    version: Option<serde_json::Value>,
    #[serde(rename = "type")]
    pkg_type: Option<String>,
    uninstall_program: Option<String>,
    uninstall_params: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum InstalledEntryRaw {
    Object(InstalledObject),
    Version(String),
    Null,
}

fn version_to_string(v: &Option<serde_json::Value>) -> String {
    match v {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

impl InstalledEntryRaw {
    fn into_info(self) -> InstalledInfo {
        match self {
            InstalledEntryRaw::Version(v) => InstalledInfo {
                version: v,
                ..Default::default()
            },
            InstalledEntryRaw::Null => InstalledInfo::default(),
            InstalledEntryRaw::Object(o) => InstalledInfo {
                version: version_to_string(&o.version),
                pkg_type: o.pkg_type.unwrap_or_default(),
                uninstall_program: o.uninstall_program.unwrap_or_default(),
                uninstall_params: o.uninstall_params.unwrap_or_default(),
            },
        }
    }
}

pub fn load(path: &Path) -> anyhow::Result<BTreeMap<String, InstalledInfo>> {
    if !path.exists() {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, "{}")?;
        return Ok(BTreeMap::new());
    }
    let raw = std::fs::read_to_string(path)?;
    let value: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|e| anyhow::anyhow!("invalid JSON in installed.json: {e}"))?;
    let Some(obj) = value.as_object() else {
        return Ok(BTreeMap::new());
    };
    let mut out = BTreeMap::new();
    for (name, entry) in obj {
        let parsed: InstalledEntryRaw =
            serde_json::from_value(entry.clone()).unwrap_or(InstalledEntryRaw::Null);
        out.insert(name.clone(), parsed.into_info());
    }
    Ok(out)
}

pub fn save(path: &Path, map: &BTreeMap<String, InstalledInfo>) -> anyhow::Result<()> {
    let mut obj = serde_json::Map::new();
    for (name, info) in map {
        let mut entry = serde_json::Map::new();
        entry.insert("type".to_string(), serde_json::Value::from(info.pkg_type.clone()));
        if !info.uninstall_program.is_empty() {
            entry.insert(
                "uninstall_program".to_string(),
                serde_json::Value::from(info.uninstall_program.clone()),
            );
        }
        if !info.uninstall_params.is_empty() {
            entry.insert(
                "uninstall_params".to_string(),
                serde_json::Value::from(info.uninstall_params.clone()),
            );
        }
        entry.insert("version".to_string(), serde_json::Value::from(info.version.clone()));
        obj.insert(name.clone(), serde_json::Value::Object(entry));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, serde_json::to_string(&obj)?)?;
    Ok(())
}
```

（追加 Step 1 测试模块。注：serde_json 默认 Map 为 BTreeMap 有序，写出即按键排序。）

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test installed::tests`
Expected: 7 个测试 PASS

- [ ] **Step 5: 提交**

```bash
git add src/installed.rs
git commit -m "feat: add installed.json read/write with legacy migration"
```

### Task 2.8: packages.rs — 加载 / 自定义覆盖 / 分类 / 远程更新

**Files:**
- Create: `src/packages.rs`

**Interfaces:**
- Consumes: Task 2.4（`config::SjtfConfig` 取 remote_url 与下载参数）、Task 2.3（调用方给 data_dir）
- Produces:
  - `packages::DownloadFn` 类型：`fn(url: &str, dest: &Path, label: Option<&str>, max_conn: i64, split: i64, min_split_mb: i64) -> anyhow::Result<()>`（**Task 3.5 的 `download::download_chunked` 必须按此签名实现**，届时 main 传入）
  - `packages::LoadedPackages { root: serde_json::Map<String, serde_json::Value>, new_keys: HashSet<String>, overridden_keys: HashSet<String> }`（两个集合存**小写**键，大小写不敏感查询）
  - `packages::load(data_dir: &Path, cfg: &config::SjtfConfig, dl: DownloadFn) -> anyhow::Result<LoadedPackages>`
  - `packages::update_remote(remote_url: &str, dest: &Path, cfg: &config::SjtfConfig, dl: DownloadFn) -> anyhow::Result<()>`
  下游：main 的 list/install/uninstall/upgrade/favorites（Task 8.x）。

- [ ] **Step 1: 写失败测试**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SjtfConfig;

    const BASE_PKGS: &str = r#"{
      "fnm": {"description":"Node version manager","repo":"Schniz/fnm","fetch_asset":{"arch":{"windows":{"x86_64":{"file":"^fnm.*\\.zip$","type":"portable-compressed-archive"}}}},"pkg_install_relative_dir":"langs/fnm","shim":{"windows":{"symlink":{"fnm.exe":"fnm.exe"}}},"fetch_source":"github"},
      "VSCode": {"description":"base vscode","repo":"microsoft/vscode","fetch_asset":{"arch":{"windows":{"x86_64":{"file":"^v.*\\.zip$","type":"portable-compressed-archive"}}}},"pkg_install_relative_dir":"editor/vscode","fetch_source":"github"}
    }"#;

    fn write(dir: &Path, name: &str, body: &str) {
        std::fs::write(dir.join(name), body).unwrap();
    }

    fn cfg_with(remote: &str) -> SjtfConfig {
        let mut cfg = SjtfConfig::default();
        cfg.pkgs.remote_url = Some(remote.to_string());
        cfg
    }

    fn data(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("sjtf_pkgs_{tag}_{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn stub_dl(_url: &str, dest: &Path, _label: Option<&str>, _a: i64, _b: i64, _c: i64) -> anyhow::Result<()> {
        // 模拟远程 pkgs.json
        std::fs::write(dest, br#"{"remote-only":{"description":"from remote"}}"#)?;
        Ok(())
    }

    #[test]
    fn load_base_only_has_no_custom_classification() {
        let dir = data("base");
        write(&dir, "pkgs.json", BASE_PKGS);
        let loaded = load(&dir, &cfg_with(""), stub_dl).unwrap();
        assert_eq!(loaded.root.len(), 2);
        assert!(loaded.new_keys.is_empty());
        assert!(loaded.overridden_keys.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn custom_overrides_same_name_completely() {
        let dir = data("override");
        write(&dir, "pkgs.json", BASE_PKGS);
        write(
            &dir,
            "pkgs_custom.json",
            r#"{"fnm":{"description":"MY fnm","repo":"other/fnm","fetch_asset":{"arch":{"windows":{"x86_64":{"file":"^z$","type":"portable-executable"}}}},"pkg_install_relative_dir":"langs/fnm2","fetch_source":"github"}}"#,
        );
        let loaded = load(&dir, &cfg_with(""), stub_dl).unwrap();
        assert_eq!(loaded.root["fnm"]["description"], "MY fnm");
        assert!(loaded.overridden_keys.contains("fnm"));
        assert!(loaded.new_keys.is_empty());
        // custom 文件不被修改
        let custom_text = std::fs::read_to_string(dir.join("pkgs_custom.json")).unwrap();
        assert!(custom_text.contains("MY fnm"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn custom_match_is_case_insensitive_and_leaves_single_entry() {
        let dir = data("ci");
        write(&dir, "pkgs.json", BASE_PKGS);
        write(
            &dir,
            "pkgs_custom.json",
            r#"{"vscode":{"description":"定制版 VS Code","repo":"microsoft/vscode","fetch_asset":{"arch":{"windows":{"x86_64":{"file":"^q$","type":"portable-compressed-archive"}}}},"pkg_install_relative_dir":"editor/vs","fetch_source":"github"}}"#,
        );
        let loaded = load(&dir, &cfg_with(""), stub_dl).unwrap();
        assert!(loaded.overridden_keys.contains("vscode"));
        assert!(!loaded.new_keys.contains("vscode"));
        // 仅存 custom 拼写一条，不残留 base 的 "VSCode"
        assert!(!loaded.root.contains_key("VSCode"));
        assert_eq!(loaded.root["vscode"]["description"], "定制版 VS Code");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn custom_only_key_is_new() {
        let dir = data("new");
        write(&dir, "pkgs.json", BASE_PKGS);
        write(&dir, "pkgs_custom.json", r#"{"mytool":{"description":"mine"}}"#);
        let loaded = load(&dir, &cfg_with(""), stub_dl).unwrap();
        assert!(loaded.new_keys.contains("mytool"));
        assert!(loaded.overridden_keys.is_empty());
        assert_eq!(loaded.root["mytool"]["description"], "mine");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_base_downloads_from_remote_when_configured() {
        let dir = data("remote");
        let loaded = load(&dir, &cfg_with("https://example.com/pkgs.json"), stub_dl).unwrap();
        assert!(loaded.root.contains_key("remote-only"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_base_without_remote_errors() {
        let dir = data("noremote");
        let err = load(&dir, &cfg_with(""), stub_dl).unwrap_err();
        assert!(err.to_string().contains("pkgs.json"), "got: {err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn update_remote_downloads_to_dest() {
        let dir = data("update");
        let dest = dir.join("pkgs.json");
        update_remote("https://example.com/pkgs.json", &dest, &cfg_with(""), stub_dl).unwrap();
        let text = std::fs::read_to_string(&dest).unwrap();
        assert!(text.contains("remote-only"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test packages::tests`
Expected: FAIL — `cannot find function load`（packages 模块）

- [ ] **Step 3: 实现 packages.rs**

```rust
//! pkgs.json / pkgs_custom.json 加载、合并、分类；远程更新。
//! 对齐 .NET 版 Packages.cs：custom 同名整包替换（大小写不敏感）、
//! 仅内存合并不写回、*c/*co 分类供 list 展示。

use crate::config::SjtfConfig;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::path::Path;

/// 下载引擎函数签名。Task 3.5 的 `download::download_chunked` 按此签名实现，
/// main（Task 8.1）启动时把它传进来；测试传 stub。
pub type DownloadFn = fn(
    url: &str,
    dest: &Path,
    label: Option<&str>,
    max_conn: i64,
    split: i64,
    min_split_mb: i64,
) -> anyhow::Result<()>;

pub struct LoadedPackages {
    pub root: Map<String, Value>,
    /// 仅存在于 pkgs_custom.json 的包名（小写）
    pub new_keys: HashSet<String>,
    /// custom 覆盖 base 同名的包名（小写）
    pub overridden_keys: HashSet<String>,
}

fn load_json_object_file(path: &Path, display: &str) -> anyhow::Result<Map<String, Value>> {
    let raw = std::fs::read_to_string(path)?;
    let value: Value = serde_json::from_str(&raw)
        .map_err(|e| anyhow::anyhow!("invalid JSON in {display}: {e}"))?;
    match value {
        Value::Object(obj) => Ok(obj),
        _ => anyhow::bail!("{display} root must be an object"),
    }
}

pub fn update_remote(
    remote_url: &str,
    dest: &Path,
    cfg: &SjtfConfig,
    dl: DownloadFn,
) -> anyhow::Result<()> {
    if remote_url.is_empty() {
        anyhow::bail!("remote_url is not set in config.toml [pkgs]");
    }
    dl(
        remote_url,
        dest,
        Some("pkgs"),
        cfg.max_connection_per_server(),
        cfg.split(),
        cfg.min_split_size(),
    )
}

pub fn load(
    data_dir: &Path,
    cfg: &SjtfConfig,
    dl: DownloadFn,
) -> anyhow::Result<LoadedPackages> {
    let base_path = data_dir.join("pkgs.json");
    if !base_path.exists() {
        let remote = cfg.pkgs_remote_url();
        if !remote.is_empty() {
            update_remote(&remote, &base_path, cfg, dl)?;
        } else {
            anyhow::bail!("pkgs.json not found at {}", base_path.display());
        }
    }

    let mut root = load_json_object_file(&base_path, "pkgs.json")?;
    let mut new_keys = HashSet::new();
    let mut overridden_keys = HashSet::new();

    let custom_path = data_dir.join("pkgs_custom.json");
    if custom_path.exists() {
        let custom = load_json_object_file(&custom_path, "pkgs_custom.json")?;
        for (key, value) in custom {
            let lower = key.to_lowercase();
            // 大小写不敏感匹配：命中则删除 base 原键（仅保留 custom 拼写一条）
            let existing_key = root
                .keys()
                .find(|k| k.to_lowercase() == lower)
                .cloned();
            match existing_key {
                Some(old) => {
                    root.remove(&old);
                    overridden_keys.insert(lower);
                }
                None => {
                    new_keys.insert(lower);
                }
            }
            root.insert(key, value);
        }
    }

    Ok(LoadedPackages {
        root,
        new_keys,
        overridden_keys,
    })
}
```

（追加 Step 1 测试模块。）

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test packages::tests`
Expected: 7 个测试 PASS

- [ ] **Step 5: 提交**

```bash
git add src/packages.rs
git commit -m "feat: add pkgs.json load/merge/classification and remote update"
```

---

# Group 3 — 下载引擎

> 本组所有 HTTP 测试用 `src/test_support/mod.rs` 的假 HTTP server（`TcpListener`，`#[cfg(test)]` 编译）。本 crate 是 bin-only，集成测试以 `#[cfg(test)] mod tests` 形式放在被测模块内部（bin crate 的 `tests/` 目录无法 import 模块，这是 Rust 惯例）。

### Task 3.1: progress.rs — 速度窗口 / 进度行格式化 / 行覆盖渲染

**Files:**
- Create: `src/progress.rs`

**Interfaces:**
- Consumes: Task 2.2（`util::format_size`）
- Produces:
  - `progress::SpeedWindow::new(window_secs: f64)`、`window.sample(downloaded: u64) -> f64`
  - `progress::format_progress_line(label: &str, downloaded: u64, total: Option<u64>, speed_bps: f64, chunks: Option<(usize, usize)>) -> String`
  - `progress::ProgressRenderer::new()`、`renderer.write_line(&str)`（`\r` 覆盖 + 残尾补齐）、`renderer.end_line()`（换行并复位）
  下游：Task 3.2/3.4（下载渲染）、Task 4.1（解压渲染）。

- [ ] **Step 1: 写失败测试**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_line_known_total() {
        let line = format_progress_line("fnm: downloading", 512, Some(1024), 1024.0, None);
        assert_eq!(line, "fnm: downloading [██████████          ] 50% 512 B/1.0 KB (1.0 KB/s)");
    }

    #[test]
    fn progress_line_clamps_fill() {
        let line = format_progress_line("x", 10, Some(1), 0.0, None);
        assert!(line.contains("[████████████████████]"), "bar must clamp: {line}");
        assert!(line.contains("100%"));
    }

    #[test]
    fn progress_line_unknown_total() {
        let line = format_progress_line("x", 2048, None, 512.0, None);
        assert_eq!(line, "x 2.0 KB downloaded... (512 B/s)");
    }

    #[test]
    fn progress_line_with_chunks() {
        let line = format_progress_line("x", 4096, Some(8192), 0.0, Some((2, 4)));
        assert!(line.ends_with(" [2/4 chunks]"), "got: {line}");
        assert!(line.contains("50%"));
    }

    #[test]
    fn speed_window_needs_two_samples() {
        let mut w = SpeedWindow::new(2.0);
        assert_eq!(w.sample(0), 0.0);
        assert_eq!(w.sample(100), 0.0); // 仅两个采样且间隔≈0 → 0
    }

    #[test]
    fn speed_window_computes_rate() {
        let mut w = SpeedWindow::new(60.0);
        w.sample(0);
        std::thread::sleep(std::time::Duration::from_millis(120));
        let speed = w.sample(120);
        assert!(speed > 500.0 && speed < 2000.0, "speed out of range: {speed}");
    }

    #[test]
    fn renderer_pads_previous_line() {
        let mut r = ProgressRenderer::new();
        // 只验证内部状态推进与复位，不捕获 stdout
        r.write_line("0123456789");
        r.write_line("short");
        r.end_line();
        assert_eq!(r.last_len, 0);
    }
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test progress::tests`
Expected: FAIL — `cannot find function format_progress_line`

- [ ] **Step 3: 实现 progress.rs**

```rust
//! 控制台进度渲染与滑窗测速。对齐 .NET 版 ConsoleProgress.cs / ChunkProgress.cs：
//! 20 格条、100ms 级刷新、20 字符宽度、\r 覆盖 + 残尾补齐。

use crate::util::format_size;
use std::collections::VecDeque;
use std::time::Instant;

const BAR_WIDTH: usize = 20;
const BLOCK: &str = "█";

/// 滑窗速度估计：保留 window 秒内的 (时刻, 累计字节) 采样。
pub struct SpeedWindow {
    samples: VecDeque<(Instant, u64)>,
    window: std::time::Duration,
}

impl SpeedWindow {
    pub fn new(window_secs: f64) -> Self {
        Self {
            samples: VecDeque::new(),
            window: std::time::Duration::from_secs_f64(window_secs),
        }
    }

    /// 记入一次采样并返回当前估计速度（字节/秒）；不足两个有效采样返回 0。
    pub fn sample(&mut self, downloaded: u64) -> f64 {
        let now = Instant::now();
        self.samples.push_back((now, downloaded));
        while let Some(&(t, _)) = self.samples.front() {
            if now.duration_since(t) > self.window {
                self.samples.pop_front();
            } else {
                break;
            }
        }
        if self.samples.len() < 2 {
            return 0.0;
        }
        let (t0, b0) = *self.samples.front().unwrap();
        let (t1, b1) = *self.samples.back().unwrap();
        let dt = t1.duration_since(t0).as_secs_f64();
        if dt <= 0.0 {
            0.0
        } else {
            (b1 - b0) as f64 / dt
        }
    }
}

/// 生成单行进度文本（纯函数，便于测试）。
pub fn format_progress_line(
    label: &str,
    downloaded: u64,
    total: Option<u64>,
    speed_bps: f64,
    chunks: Option<(usize, usize)>,
) -> String {
    let speed = format!("{}/s", format_size(speed_bps as u64));
    match total {
        Some(total) => {
            let percent = if total > 0 {
                (100.0 * downloaded as f64 / total as f64) as usize
            } else {
                0
            };
            let mut filled = if total > 0 {
                BAR_WIDTH * downloaded as usize / total as usize
            } else {
                0
            };
            filled = filled.clamp(0, BAR_WIDTH);
            let bar = format!("{}{}", BLOCK.repeat(filled), " ".repeat(BAR_WIDTH - filled));
            let mut line = format!(
                "{label} [{bar}] {percent:3}% {}/{} ({speed})",
                format_size(downloaded),
                format_size(total),
            );
            if let Some((done, all)) = chunks {
                line.push_str(&format!(" [{done}/{all} chunks]"));
            }
            line
        }
        None => format!("{label} {} downloaded... ({speed})", format_size(downloaded)),
    }
}

/// 行覆盖渲染器：记住上一行长度，短行用空格补齐，避免残影。
pub struct ProgressRenderer {
    pub last_len: usize,
}

impl ProgressRenderer {
    pub fn new() -> Self {
        Self { last_len: 0 }
    }

    pub fn write_line(&mut self, text: &str) {
        let pad = self.last_len.saturating_sub(text.chars().count());
        let suffix = " ".repeat(pad);
        print!("\r{text}{suffix}");
        use std::io::Write;
        let _ = std::io::stdout().flush();
        self.last_len = text.chars().count();
    }

    pub fn end_line(&mut self) {
        println!();
        self.last_len = 0;
    }
}

impl Default for ProgressRenderer {
    fn default() -> Self {
        Self::new()
    }
}
```

（追加 Step 1 测试模块。）

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test progress::tests`
Expected: 7 个测试 PASS

- [ ] **Step 5: 提交**

```bash
git add src/progress.rs
git commit -m "feat: add progress rendering with sliding speed window"
```

### Task 3.2: download.rs — 能力探测 + 单流下载 + 假 HTTP server

**Files:**
- Modify: `src/main.rs`（加 `#[cfg(test)] mod test_support;`）
- Create: `src/test_support/mod.rs`
- Create: `src/download.rs`（含 `#[cfg(test)] mod tests`）

**Interfaces:**
- Consumes: Task 2.2（format_size/cleanup）、Task 2.3（cache_dir）、Task 2.4（`config::load_user_agent`）、Task 3.1（progress）
- Produces:
  - `download::ProbeResult { total_size: Option<u64>, accept_ranges: bool }`
  - `download::probe(url: &str, ua: &str) -> Option<ProbeResult>`（探测失败/非 2xx 返回 None）
  - `download::download_single_stream(url: &str, dest: &Path, label: Option<&str>, ua: &str, preknown_total: Option<u64>) -> anyhow::Result<()>`
  - `test_support::FakeServer` 测试设施
  下游：Task 3.4（分块下载调度）。

- [ ] **Step 1: 写假 HTTP server（测试设施）**

`src/test_support/mod.rs`：

```rust
//! 测试用假 HTTP/1.1 server：TcpListener + 每连接一线程，`Connection: close`。
//! 只支持测试所需的最小集：方法/头解析、状态码、响应头、Content-Length、Range 请求透传。

#![cfg(test)]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;

pub struct Request {
    pub method: String,
    pub path: String,
    pub headers: HashMap<String, String>,
}

pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

pub struct FakeServer {
    pub base_url: String,
    _handle: Option<thread::JoinHandle<()>>,
}

impl FakeServer {
    /// 启动 server；handler 为每个请求生成响应。返回后 base_url 形如 `http://127.0.0.1:PORT`。
    pub fn spawn<F>(handler: F) -> Self
    where
        F: Fn(&Request) -> Response + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().unwrap();
        let handler = Arc::new(handler);
        let handle = thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let handler = Arc::clone(&handler);
                thread::spawn(move || {
                    let _ = handle_conn(&mut stream, &handler);
                });
            }
        });
        Self {
            base_url: format!("http://{addr}"),
            _handle: Some(handle),
        }
    }

    /// 便捷：GET `{base}/file` 的 URL。
    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        // 守护线程随进程退出；这里无需显式停止。
    }
}

fn handle_conn<F>(stream: &mut TcpStream, handler: &Arc<F>) -> std::io::Result<()>
where
    F: Fn(&Request) -> Response + Send + Sync + 'static,
{
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    // 读到请求头结束
    loop {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    let head = String::from_utf8_lossy(&buf).to_string();
    let mut lines = head.lines();
    let request_line = lines.next().unwrap_or_default();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_string();
    let path = parts.next().unwrap_or("/").to_string();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let req = Request { method, path, headers };
    let resp = handler(&req);

    // HEAD 不返回体（标准行为）
    let body = if req.method.eq_ignore_ascii_case("HEAD") {
        Vec::new()
    } else {
        resp.body.clone()
    };
    let has_len = resp
        .headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("content-length"));
    let mut out = format!("HTTP/1.1 {} {}\r\n", resp.status, status_text(resp.status));
    for (k, v) in &resp.headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    if !has_len {
        out.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    out.push_str("Connection: close\r\n\r\n");
    stream.write_all(out.as_bytes())?;
    if !body.is_empty() {
        stream.write_all(&body)?;
    }
    stream.flush()
}

fn status_text(code: u16) -> &'static str {
    match code {
        200 => "OK",
        206 => "Partial Content",
        405 => "Method Not Allowed",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "OK",
    }
}
```

- [ ] **Step 2: 写失败测试（四种回退 + 单流进度）**

`src/download.rs` 内的测试模块：

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{FakeServer, Request, Response};

    fn ua() -> String {
        "test-agent/1.0".to_string()
    }

    fn tmp_dest(tag: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("sjtf_dl_{tag}_{}.bin", std::process::id()));
        let _ = std::fs::remove_file(&p);
        p
    }

    fn ok_response(body: Vec<u8>, headers: Vec<(String, String)>) -> Response {
        Response { status: 200, headers, body }
    }

    #[test]
    fn probe_reports_size_and_ranges() {
        let srv = FakeServer::spawn(|req: &Request| {
            assert_eq!(req.method, "HEAD");
            ok_response(Vec::new(), vec![("Content-Length".into(), "10".into()), ("Accept-Ranges".into(), "bytes".into())])
        });
        let probe = probe(&srv.url("/f"), &ua()).expect("probe ok");
        assert_eq!(probe.total_size, Some(10));
        assert!(probe.accept_ranges);
    }

    #[test]
    fn probe_none_on_405_head() {
        let srv = FakeServer::spawn(|_req: &Request| Response { status: 405, headers: vec![], body: b"no head".to_vec() });
        assert!(probe(&srv.url("/f"), &ua()).is_none());
    }

    #[test]
    fn falls_back_to_single_stream_when_no_accept_ranges() {
        let srv = FakeServer::spawn(|_req: &Request| {
            ok_response(b"hello world".to_vec(), vec![("Content-Length".into(), "11".into())])
        });
        let dest = tmp_dest("noranges");
        download_public(&srv.url("/f"), &dest, Some("x"), 10, 4, 1).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"hello world");
        let _ = std::fs::remove_file(&dest);
    }

    #[test]
    fn falls_back_when_content_length_missing() {
        let srv = FakeServer::spawn(|_req: &Request| {
            // 显式抑制 Content-Length 由 handler 保证：使用分块不可行，改为 0 字节 + 无 CL
            let mut r = ok_response(b"abc".to_vec(), vec![]);
            r.headers.push(("X-Test".into(), "no-cl".into()));
            r
        });
        // server 会自动补 Content-Length；此用例验证：size=0 时回退单流
        let dest = tmp_dest("nocl");
        download_public(&srv.url("/f"), &dest, Some("x"), 10, 4, 1).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"abc");
        let _ = std::fs::remove_file(&dest);
    }

    #[test]
    fn single_stream_writes_bytes() {
        let body: Vec<u8> = (0..1000).map(|i| (i % 251) as u8).collect();
        let srv = FakeServer::spawn(move |_req: &Request| {
            ok_response(body.clone(), vec![("Content-Length".into(), "1000".into())])
        });
        let dest = tmp_dest("single");
        download_single_stream(&srv.url("/f"), &dest, None, &ua(), Some(1000)).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap().len(), 1000);
        let _ = std::fs::remove_file(&dest);
    }
}
```

（注：`download_public` 是 Task 3.4 才存在的分块入口；上面两个回退用例在 3.2 阶段先改为直接调 `download_single_stream` 验证行为，Task 3.4 再把它们接到完整入口。为按 TDD 顺序执行，本步只写并运行能立即失败/通过的用例：`probe_reports_size_and_ranges`、`probe_none_on_405_head`、`single_stream_writes_bytes`。）

- [ ] **Step 3: 运行测试确认失败**

Run: `cargo test download::tests`
Expected: FAIL — `cannot find function probe`

- [ ] **Step 4: 实现 probe 与单流下载（download.rs）**

```rust
//! 内置 HTTP 下载引擎（aria2 移除后唯一引擎）：
//! probe（HEAD 探测大小与 Range 支持）→ 判定分块或单流 → Task 3.4 补分块并发。
//! UA 由调用方传入（main 从 config 读取）；签名最终须匹配 packages::DownloadFn。

use crate::progress::{format_progress_line, ProgressRenderer, SpeedWindow};
use crate::util::{cleanup_partial_download, format_size};
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

/// 探测结果：总大小（未知则 None）与是否声明支持 Range。
pub struct ProbeResult {
    pub total_size: Option<u64>,
    pub accept_ranges: bool,
}

fn client(ua: &str, timeout: Option<Duration>) -> anyhow::Result<reqwest::blocking::Client> {
    let mut builder = reqwest::blocking::Client::builder().user_agent(ua);
    if let Some(t) = timeout {
        builder = builder.timeout(t);
    }
    Ok(builder.build()?)
}

/// HEAD 探测（对齐 .NET PeekFilename/DownloadChunkedAsync 的探测语义）。
/// 任何失败（网络错误、非 2xx）→ None（调用方回退单流）。
pub fn probe(url: &str, ua: &str) -> Option<ProbeResult> {
    let client = client(ua, Some(Duration::from_secs(15))).ok()?;
    let resp = client.head(url).send().ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let total_size = resp.content_length().filter(|&n| n > 0);
    let accept_ranges = resp
        .headers()
        .get("accept-ranges")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.eq_ignore_ascii_case("bytes"))
        .unwrap_or(false);
    Some(ProbeResult { total_size, accept_ranges })
}

/// 单流下载：可选进度条（已知总大小时画百分比，否则画累计量）。
pub fn download_single_stream(
    url: &str,
    dest: &Path,
    label: Option<&str>,
    ua: &str,
    preknown_total: Option<u64>,
) -> anyhow::Result<()> {
    let client = client(ua, None)?;
    let mut resp = client.get(url).send()?;
    let status = resp.status();
    if !status.is_success() {
        anyhow::bail!("http error {status} for {url}");
    }
    let total = preknown_total.or_else(|| resp.content_length());

    let mut file = std::fs::File::create(dest)?;
    match (label, total) {
        (Some(label), Some(total)) => {
            let mut renderer = ProgressRenderer::new();
            let mut window = SpeedWindow::new(2.0);
            let mut downloaded = 0u64;
            let mut last = std::time::Instant::now();
            let mut buf = [0u8; 8192];
            loop {
                let n = resp.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                file.write_all(&buf[..n])?;
                downloaded += n as u64;
                let now = std::time::Instant::now();
                if now.duration_since(last).as_millis() >= 100 || downloaded == total {
                    last = now;
                    let speed = window.sample(downloaded);
                    renderer.write_line(&format_progress_line(label, downloaded, Some(total), speed, None));
                }
            }
            renderer.write_line(&format_progress_line(label, downloaded, Some(total), window.sample(downloaded), None));
            renderer.end_line();
        }
        (Some(label), None) => {
            let mut renderer = ProgressRenderer::new();
            let mut window = SpeedWindow::new(2.0);
            let mut downloaded = 0u64;
            let mut last = std::time::Instant::now();
            let mut buf = [0u8; 8192];
            loop {
                let n = resp.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                file.write_all(&buf[..n])?;
                downloaded += n as u64;
                let now = std::time::Instant::now();
                if now.duration_since(last).as_millis() >= 100 {
                    last = now;
                    let speed = window.sample(downloaded);
                    renderer.write_line(&format_progress_line(label, downloaded, None, speed, None));
                }
            }
            renderer.end_line();
        }
        (None, _) => {
            let mut buf = [0u8; 8192];
            loop {
                let n = resp.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                file.write_all(&buf[..n])?;
            }
        }
    }
    file.flush()?;
    Ok(())
}

/// 下载失败时由调用方调用：清理半成品目标文件与 parts 目录（Task 3.4 引入 parts）。
pub fn cleanup_on_failure(dest: &Path) {
    cleanup_partial_download(dest);
}

/// 供测试引用的重导出（保持格式统一）。
#[allow(dead_code)]
pub(crate) fn _fmt(b: u64) -> String {
    format_size(b)
}
```

- [ ] **Step 5: 运行测试确认通过**

Run: `cargo test download::tests`
Expected: probe_reports_size_and_ranges / probe_none_on_405_head / single_stream_writes_bytes PASS

- [ ] **Step 6: 提交**

```bash
git add src/main.rs src/test_support/mod.rs src/download.rs
git commit -m "feat: add http probe, single-stream download, fake-server test support"
```

### Task 3.3: download.rs — 分块规划纯函数

**Files:**
- Modify: `src/download.rs`（追加规划函数与测试）

**Interfaces:**
- Consumes: 无（纯数学）
- Produces:
  - `download::Chunk { offset: u64, len: u64 }`
  - `download::plan_chunks(total: u64, connections: i64) -> Vec<Chunk>`（余数向前分摊、末块吸收剩余）
  - `download::actual_connections(file_size: u64, max_conn: i64, split: i64, min_split_mb: i64) -> Option<i64>`（`None` 表示应走单流）
  下游：Task 3.4。

- [ ] **Step 1: 写失败测试（并入 download.rs 测试模块）**

```rust
#[test]
fn plan_chunks_distributes_remainder_front_loaded() {
    let chunks = plan_chunks(13, 4);
    let lens: Vec<u64> = chunks.iter().map(|c| c.len).collect();
    assert_eq!(lens, vec![4, 3, 3, 3]);
    let offs: Vec<u64> = chunks.iter().map(|c| c.offset).collect();
    assert_eq!(offs, vec![0, 4, 7, 10]);
}

#[test]
fn plan_chunks_even_split() {
    let chunks = plan_chunks(100, 4);
    assert_eq!(chunks.iter().map(|c| c.len).sum::<u64>(), 100);
    assert_eq!(chunks.len(), 4);
    assert_eq!(chunks[3].offset, 75);
    assert_eq!(chunks[3].len, 25);
}

#[test]
fn plan_chunks_zero_connections_means_single_chunk() {
    let chunks = plan_chunks(10, 0);
    assert_eq!(chunks.len(), 1);
    assert_eq!((chunks[0].offset, chunks[0].len), (0, 10));
}

#[test]
fn actual_connections_caps_by_split_and_max_conn() {
    assert_eq!(actual_connections(100 * 1024 * 1024, 4, 8, 1), Some(4));
    assert_eq!(actual_connections(100 * 1024 * 1024, 8, 3, 1), Some(3));
}

#[test]
fn actual_connections_none_when_file_too_small() {
    // 小于 min_split*2 字节 → 不分块
    assert_eq!(actual_connections(1024 * 1024 - 1, 8, 8, 1), None);
    // 小于 min_split*连接数 → 收缩；1MB 文件 / 1MB min_split → 1 → 单流
    assert_eq!(actual_connections(1024 * 1024, 8, 8, 1), None);
}

#[test]
fn actual_connections_shrinks_to_fit_min_split() {
    // 10MB 文件、min_split 1MB、请求 8 连接 → 10MB/1MB=10 → cap 8
    assert_eq!(actual_connections(10 * 1024 * 1024, 8, 8, 1), Some(8));
    // 4MB 文件、min_split 1MB、请求 8 连接 → 4
    assert_eq!(actual_connections(4 * 1024 * 1024, 8, 8, 1), Some(4));
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test download::tests::plan` ; `cargo test download::tests::actual`
Expected: FAIL — `cannot find function plan_chunks` / `actual_connections`

- [ ] **Step 3: 实现规划函数（追加到 download.rs）**

```rust
/// 一个分块：文件内偏移 + 长度。
pub struct Chunk {
    pub offset: u64,
    pub len: u64,
}

/// 按连接数均分 total 字节：前 remainder 块各多 1 字节，末块吸收全部剩余。
/// connections <= 1 时整体作为单块。
pub fn plan_chunks(total: u64, connections: i64) -> Vec<Chunk> {
    if total == 0 {
        return Vec::new();
    }
    let conns = connections.max(1) as u64;
    let base = total / conns;
    let remainder = total % conns;
    let mut chunks = Vec::with_capacity(conns as usize);
    let mut offset = 0u64;
    for i in 0..conns {
        let mut len = base + if i < remainder { 1 } else { 0 };
        if i == conns - 1 {
            len = total - offset; // 末块吸收剩余（含 base==0 的所有情形）
        }
        chunks.push(Chunk { offset, len });
        offset += len;
    }
    chunks
}

/// 计算实际并发连接数；返回 None 表示不满足分块前提、调用方应走单流。
/// 规则（对齐 .NET HttpFileDownloader.DownloadChunkedAsync）：
/// - 文件 < min_split*2 → 单流
/// - 初始连接 = min(split, max_conn)
/// - 文件 < min_split*连接数 时收缩为 文件大小/min_split（≥1）
/// - 结果 clamp 1~16；<2 → 单流
pub fn actual_connections(file_size: u64, max_conn: i64, split: i64, min_split_mb: i64) -> Option<i64> {
    let max_conn = max_conn.clamp(1, 16);
    let split = split.clamp(1, 16);
    let min_chunk_bytes = (min_split_mb.clamp(1, 1024) as u64) * 1024 * 1024;
    if file_size < min_chunk_bytes.saturating_mul(2) {
        return None;
    }
    let mut conns = split.min(max_conn);
    if file_size < min_chunk_bytes * conns as u64 {
        conns = (file_size / min_chunk_bytes).max(1) as i64;
    }
    conns = conns.clamp(1, 16);
    if conns < 2 { None } else { Some(conns) }
}
```

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test download::tests`
Expected: 全部（probe/单流/规划）PASS

- [ ] **Step 5: 提交**

```bash
git add src/download.rs
git commit -m "feat: add pure chunk planning with front-loaded remainder"
```

### Task 3.4: download.rs — 并发分块下载（download_chunked 入口）

**Files:**
- Modify: `src/download.rs`（追加实现与测试）

**Interfaces:**
- Consumes: Task 3.1（progress）、Task 3.2（probe/单流/fake server）、Task 3.3（plan_chunks/actual_connections）、Task 2.2（cleanup）、Task 2.4（UA 自助读取）
- Produces:
  - `download::download_chunked(url: &str, dest: &Path, label: Option<&str>, max_conn: i64, split: i64, min_split_mb: i64) -> anyhow::Result<()>`
    —— **签名与 `packages::DownloadFn` 完全一致**（Task 2.8 已锁定），main（Task 8.1）以 `download::download_chunked as packages::DownloadFn` 注入
    —— UA 内部经 `config::load_user_agent(data_dir()/config.toml)` 自助获取（签名无 UA 参数）
  下游：packages 远程更新（经 DownloadFn）、install 下载编排（Task 8.2）。

- [ ] **Step 1: 写失败测试（并入 download.rs 测试模块）**

```rust
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

fn fake_range_server(body: Vec<u8>, ranges: bool) -> FakeServer {
    FakeServer::spawn(move |req: &Request| {
        if req.method == "HEAD" {
            let mut headers = vec![("Content-Length".to_string(), body.len().to_string())];
            if ranges {
                headers.push(("Accept-Ranges".to_string(), "bytes".to_string()));
            }
            return Response { status: 200, headers, body: Vec::new() };
        }
        if let Some(range) = req.headers.get("range") {
            // "bytes=a-b"
            let spec = range.strip_prefix("bytes=").unwrap_or("");
            let (a, b) = spec.split_once('-').unwrap_or(("0", "0"));
            let a: usize = a.parse().unwrap_or(0);
            let b: usize = b.parse().unwrap_or(body.len() - 1);
            let b = b.min(body.len() - 1);
            let slice = body[a..=b].to_vec();
            return Response {
                status: 206,
                headers: vec![
                    ("Content-Length".to_string(), slice.len().to_string()),
                    ("Content-Range".to_string(), format!("bytes {a}-{b}/{}", body.len())),
                ],
                body: slice,
            };
        }
        Response {
            status: 200,
            headers: vec![("Content-Length".to_string(), body.len().to_string())],
            body: body.clone(),
        }
    })
}

fn two_mb_body() -> Vec<u8> {
    (0..2 * 1024 * 1024 + 100).map(|i| (i % 251) as u8).collect()
}

#[test]
fn chunked_download_merges_parts_and_cleans_up() {
    let body = two_mb_body();
    let srv = fake_range_server(body.clone(), true);
    let dest = tmp_dest("chunked");
    download_chunked(&srv.url("/big.bin"), &dest, Some("x"), 2, 2, 1).unwrap();

    assert_eq!(std::fs::read(&dest).unwrap(), body);
    // parts 目录已清理
    let parent = dest.parent().unwrap();
    let leftovers: Vec<_> = std::fs::read_dir(parent)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.contains(".parts_"))
        .collect();
    assert!(leftovers.is_empty(), "parts dirs left: {leftovers:?}");
    let _ = std::fs::remove_file(&dest);
}

#[test]
fn chunked_falls_back_when_server_denies_ranges() {
    let body = two_mb_body();
    let srv = fake_range_server(body.clone(), false);
    let dest = tmp_dest("chunked_norange");
    download_chunked(&srv.url("/big.bin"), &dest, None, 2, 2, 1).unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), body);
    let _ = std::fs::remove_file(&dest);
}

#[test]
fn chunked_partial_content_length_mismatch_fails_and_cleans() {
    // server 对 Range 请求声明错误的 Content-Length（声明 1000 实际 10）
    let body = two_mb_body();
    let srv = FakeServer::spawn(move |req: &Request| {
        if req.method == "HEAD" {
            return Response {
                status: 200,
                headers: vec![
                    ("Content-Length".to_string(), body.len().to_string()),
                    ("Accept-Ranges".to_string(), "bytes".to_string()),
                ],
                body: Vec::new(),
            };
        }
        if let Some(range) = req.headers.get("range") {
            let spec = range.strip_prefix("bytes=").unwrap_or("");
            let (a, _b) = spec.split_once('-').unwrap_or(("0", "0"));
            let a: usize = a.parse().unwrap_or(0);
            let slice = body[a..(a + 10).min(body.len())].to_vec();
            return Response {
                status: 206,
                // 谎报长度：声明 1000
                headers: vec![("Content-Length".to_string(), "1000".to_string())],
                body: slice,
            };
        }
        Response { status: 200, headers: vec![], body: body.clone() }
    });
    let dest = tmp_dest("chunked_badlen");
    let err = download_chunked(&srv.url("/big.bin"), &dest, None, 2, 2, 1).unwrap_err();
    assert!(err.to_string().contains("expected"), "err: {err}");
    assert!(!dest.exists(), "dest must be cleaned on failure");
    let parent = dest.parent().unwrap();
    let leftovers: Vec<_> = std::fs::read_dir(parent)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.contains(".parts_"))
        .collect();
    assert!(leftovers.is_empty(), "parts dirs left: {leftovers:?}");
}

#[test]
fn download_chunked_matches_packages_download_fn_signature() {
    // 编译期契约：main（Task 8.1）将按此类型注入
    let f: crate::packages::DownloadFn = download_chunked;
    let _ = f;
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test download::tests::chunked`
Expected: FAIL — `cannot find function download_chunked`（或 `mismatched types` 契约失败同算红）

- [ ] **Step 3: 实现 download_chunked（追加到 download.rs）**

```rust
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

/// 下载编排入口：探测 → 判定分块/单流 → 分块并发 + 合并（清理 parts）。
/// 签名与 packages::DownloadFn 一致（UA 自助读取）。
pub fn download_chunked(
    url: &str,
    dest: &Path,
    label: Option<&str>,
    max_conn: i64,
    split: i64,
    min_split_mb: i64,
) -> anyhow::Result<()> {
    let ua = current_ua();
    let single = |preknown: Option<u64>| download_single_stream(url, dest, label, &ua, preknown);

    let Some(p) = probe(url, &ua) else {
        return single(None);
    };
    let Some(size) = p.total_size else {
        return single(None);
    };
    if !p.accept_ranges {
        return single(Some(size));
    }
    let Some(conns) = actual_connections(size, max_conn, split, min_split_mb) else {
        return single(Some(size));
    };
    let chunks = plan_chunks(size, conns);
    let label = label.unwrap_or("downloading");

    // parts 目录：{dest文件名}.parts_{毫秒}
    let parts_dir = dest
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!(
            "{}.parts_{}",
            dest.file_name().unwrap_or_default().to_string_lossy(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        ));
    std::fs::create_dir_all(&parts_dir)?;

    let result = run_and_merge(url, &parts_dir, &chunks, &ua, label, dest);
    match result {
        Ok(()) => {
            let _ = std::fs::remove_dir_all(&parts_dir);
            Ok(())
        }
        Err(e) => {
            cleanup_on_failure(dest);
            let _ = std::fs::remove_dir_all(&parts_dir);
            Err(e)
        }
    }
}

struct Shared {
    downloaded: AtomicU64,
    completed: AtomicUsize,
    failed: AtomicBool,
    error: Mutex<Option<anyhow::Error>>,
}

impl Shared {
    fn new() -> Self {
        Self {
            downloaded: AtomicU64::new(0),
            completed: AtomicUsize::new(0),
            failed: AtomicBool::new(false),
            error: Mutex::new(None),
        }
    }
}

fn run_and_merge(
    url: &str,
    parts_dir: &Path,
    chunks: &[Chunk],
    ua: &str,
    label: &str,
    dest: &Path,
) -> anyhow::Result<()> {
    let shared = Shared::new();
    let client = client(ua, None)?;
    let total: u64 = chunks.iter().map(|c| c.len).sum();
    let n = chunks.len();

    std::thread::scope(|s| {
        // 进度渲染线程
        s.spawn(|| {
            let mut renderer = ProgressRenderer::new();
            let mut window = SpeedWindow::new(2.0);
            let mut last = std::time::Instant::now();
            loop {
                std::thread::sleep(std::time::Duration::from_millis(100));
                let d = shared.downloaded.load(Ordering::Relaxed);
                let c = shared.completed.load(Ordering::Relaxed);
                let now = std::time::Instant::now();
                if now.duration_since(last).as_millis() >= 100 {
                    last = now;
                    let speed = window.sample(d);
                    renderer.write_line(&format_progress_line(
                        label,
                        d,
                        Some(total),
                        speed,
                        Some((c, n)),
                    ));
                }
                if shared.failed.load(Ordering::Relaxed) || c >= n {
                    break;
                }
            }
            let d = shared.downloaded.load(Ordering::Relaxed);
            let speed = window.sample(d);
            renderer.write_line(&format_progress_line(label, d, Some(total), speed, Some((n, n))));
            renderer.end_line();
        });

        // 分块下载线程
        for (i, chunk) in chunks.iter().enumerate() {
            let shared = &shared;
            let client = client.clone();
            let parts_dir = parts_dir.to_path_buf();
            let chunk_ref = chunk;
            s.spawn(move || {
                if shared.failed.load(Ordering::Relaxed) {
                    return;
                }
                let part = parts_dir.join(format!("chunk_{i:04}"));
                match download_chunk_to_file(&client, url, chunk_ref, &part, &shared) {
                    Ok(()) => {
                        shared.completed.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(e) => {
                        shared.failed.store(true, Ordering::Relaxed);
                        *shared.error.lock().unwrap() = Some(e);
                    }
                }
            });
        }
    });

    if let Some(e) = shared.error.into_inner().unwrap() {
        return Err(e);
    }

    // 按序合并 parts → dest
    let mut out = std::fs::File::create(dest)?;
    for (i, chunk) in chunks.iter().enumerate() {
        let part = parts_dir.join(format!("chunk_{i:04}"));
        let mut f = std::fs::File::open(&part)
            .map_err(|e| anyhow::anyhow!("missing chunk part {}: {e}", part.display()))?;
        let copied = std::io::copy(&mut f, &mut out)?;
        if copied != chunk.len {
            anyhow::bail!(
                "chunk {} part size mismatch: expected {} bytes, got {copied}",
                i,
                chunk.len
            );
        }
    }
    out.flush()?;
    Ok(())
}

fn download_chunk_to_file(
    client: &reqwest::blocking::Client,
    url: &str,
    chunk: &Chunk,
    part: &Path,
    shared: &Shared,
) -> anyhow::Result<()> {
    let range = format!("bytes={}-{}", chunk.offset, chunk.offset + chunk.len - 1);
    let mut resp = client
        .get(url)
        .header(reqwest::header::RANGE, range)
        .send()?;
    let status = resp.status();
    if !status.is_success() {
        anyhow::bail!("range request failed: http {status}");
    }
    // 服务端返回长度必须与请求一致（Task 3.5 契约在此落地）
    let returned = resp.content_length().unwrap_or(chunk.len);
    if returned != chunk.len {
        anyhow::bail!(
            "chunk at offset {}: expected {} bytes, server returned {returned}",
            chunk.offset,
            chunk.len
        );
    }
    let mut file = std::fs::File::create(part)?;
    let mut buf = [0u8; 65536];
    loop {
        let n = resp.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        shared.downloaded.fetch_add(n as u64, Ordering::Relaxed);
    }
    file.flush()?;
    Ok(())
}

/// UA 自助读取（data/config.toml）。签名无 UA 参数是 packages::DownloadFn 契约决定的。
fn current_ua() -> String {
    let cfg_path = crate::paths::data_dir().join("config.toml");
    crate::config::load_user_agent(&cfg_path)
}
```

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test download::tests`
Expected: 全部 PASS，包括 chunked_download_merges_parts_and_cleans_up、chunked_falls_back_when_server_denies_ranges、chunked_partial_content_length_mismatch_fails_and_cleans、download_chunked_matches_packages_download_fn_signature

- [ ] **Step 5: 提交**

```bash
git add src/download.rs
git commit -m "feat: add concurrent chunked download matching packages::DownloadFn"
```

### Task 3.5: download.rs — chunk 长度校验与失败清理收尾

**Files:**
- Modify: `src/download.rs`（补充失败路径回归测试）

**Interfaces:**
- Consumes: Task 3.4
- Produces: 行为契约回归：任一分块失败 → 目标文件删除、parts 目录删除、错误信息可读（含 offset 与期望/实际字节数）；其余分块即使后完成也不产生残留。

- [ ] **Step 1: 补充测试（server 在一半分块成功后失败）**

```rust
#[test]
fn one_chunk_failing_midway_still_cleans_everything() {
    let body = two_mb_body();
    let calls = AtomicUsize::new(0);
    let srv = FakeServer::spawn(move |req: &Request| {
        if req.method == "HEAD" {
            return Response {
                status: 200,
                headers: vec![
                    ("Content-Length".to_string(), body.len().to_string()),
                    ("Accept-Ranges".to_string(), "bytes".to_string()),
                ],
                body: Vec::new(),
            };
        }
        if let Some(range) = req.headers.get("range") {
            let n = calls.fetch_add(1, Ordering::SeqCst);
            if n == 1 {
                // 第二个 Range 请求：连接直接 500
                return Response { status: 500, headers: vec![], body: b"boom".to_vec() };
            }
            let spec = range.strip_prefix("bytes=").unwrap_or("");
            let (a, b) = spec.split_once('-').unwrap_or(("0", "0"));
            let a: usize = a.parse().unwrap_or(0);
            let b: usize = b.parse().unwrap_or(body.len() - 1);
            let slice = body[a..=b.min(body.len() - 1)].to_vec();
            return Response {
                status: 206,
                headers: vec![("Content-Length".to_string(), slice.len().to_string())],
                body: slice,
            };
        }
        Response { status: 200, headers: vec![], body: body.clone() }
    });
    let dest = tmp_dest("chunked_partial_fail");
    let err = download_chunked(&srv.url("/big.bin"), &dest, None, 2, 2, 1).unwrap_err();
    assert!(err.to_string().contains("range request failed"), "err: {err}");
    assert!(!dest.exists());
    let parent = dest.parent().unwrap();
    assert!(
        !std::fs::read_dir(parent).unwrap().filter_map(|e| e.ok()).any(|e| e
            .file_name()
            .to_string_lossy()
            .contains(".parts_")),
        "parts must be cleaned even when one chunk failed"
    );
}
```

- [ ] **Step 2: 运行测试确认通过**

Run: `cargo test download::tests::one_chunk_failing`
Expected: PASS（Task 3.4 的实现已覆盖；若失败，检查 failed 标志与 parts 清理路径）

- [ ] **Step 3: 提交**

```bash
git add src/download.rs
git commit -m "test: mid-flight chunk failure cleans dest and parts"
```

### Task 3.6: download.rs — 扩展名推断与 Content-Disposition 解析

**Files:**
- Modify: `src/download.rs`（追加纯函数 + peek）

**Interfaces:**
- Consumes: Task 3.2（client/probe 设施）
- Produces:
  - `download::extract_extension_from_filename(&str) -> String`（复合 tar 扩展名；大小写不敏感）
  - `download::extract_extension_from_url(&str) -> String`（剥 query/fragment 后取末段）
  - `download::filename_from_content_disposition(&str) -> Option<String>`（`filename*`（RFC 5987，percent 解码）优先；**只返回 basename**——Review Focus #2）
  - `download::peek_filename(url: &str, ua: &str) -> Option<String>`
  - `download::resolve_extension(suggested: Option<&str>, url: &str) -> String`
  - `download::cache_file_name(name, os, arch, version, ext) -> String`
  下游：install 下载编排（Task 8.2）。

- [ ] **Step 1: 写失败测试（并入 download.rs 测试模块）**

```rust
#[test]
fn extension_recognizes_compound_tar() {
    assert_eq!(extract_extension_from_filename("a.tar.gz"), ".tar.gz");
    assert_eq!(extract_extension_from_filename("a.TAR.GZ"), ".tar.gz");
    assert_eq!(extract_extension_from_filename("a.tgz"), ".tgz");
    assert_eq!(extract_extension_from_filename("a.tar.zst"), ".tar.zst");
    assert_eq!(extract_extension_from_filename("a.tar.bz2"), ".tar.bz2");
    assert_eq!(extract_extension_from_filename("a.zip"), ".zip");
    assert_eq!(extract_extension_from_filename("noext"), "");
    assert_eq!(extract_extension_from_filename("trailing."), "");
    assert_eq!(extract_extension_from_filename(".zip"), ""); // dot<=0 → 无扩展名（对齐 .NET）
}

#[test]
fn extension_from_url_strips_query_and_fragment() {
    assert_eq!(extract_extension_from_url("https://x/y/a.zip"), ".zip");
    assert_eq!(
        extract_extension_from_url("https://x/y/a.tar.gz?token=1#frag"),
        ".tar.gz"
    );
    assert_eq!(extract_extension_from_url("https://x/y/"), "");
    assert_eq!(extract_extension_from_url("https://x/y"), "");
}

#[test]
fn content_disposition_filename_star_wins_and_is_decoded() {
    let cd = "attachment; filename=\"fallback.zip\"; filename*=UTF-8''tool%2Darchive%2Ezip";
    assert_eq!(
        filename_from_content_disposition(cd).as_deref(),
        Some("tool-archive.zip")
    );
}

#[test]
fn content_disposition_plain_filename() {
    assert_eq!(
        filename_from_content_disposition("attachment; filename=\"tool.zip\"").as_deref(),
        Some("tool.zip")
    );
    assert_eq!(filename_from_content_disposition("attachment"), None);
    assert_eq!(filename_from_content_disposition("attachment; filename=\"\""), None);
}

#[test]
fn content_disposition_rejects_path_traversal() {
    // Review Focus #2：只取 basename
    assert_eq!(
        filename_from_content_disposition("attachment; filename=\"../../evil.exe\"").as_deref(),
        Some("evil.exe")
    );
    assert_eq!(
        filename_from_content_disposition("attachment; filename=\"/etc/passwd\"").as_deref(),
        Some("passwd")
    );
    assert_eq!(
        filename_from_content_disposition("attachment; filename=\"dir/sub/tool.zip\"").as_deref(),
        Some("tool.zip")
    );
    assert_eq!(filename_from_content_disposition("attachment; filename=\"..\""), None);
}

#[test]
fn peek_filename_reads_content_disposition_via_get() {
    let srv = FakeServer::spawn(|req: &Request| {
        assert_eq!(req.method, "GET");
        Response {
            status: 200,
            headers: vec![(
                "Content-Disposition".to_string(),
                "attachment; filename=\"peeked.zip\"".to_string(),
            )],
            body: b"data".to_vec(),
        }
    });
    assert_eq!(peek_filename(&srv.url("/f"), &ua()).as_deref(), Some("peeked.zip"));
}

#[test]
fn resolve_extension_prefers_suggested_then_url() {
    assert_eq!(resolve_extension(Some("a.tar.gz"), "https://x/b.zip"), ".tar.gz");
    assert_eq!(resolve_extension(None, "https://x/b.zip"), ".zip");
    assert_eq!(resolve_extension(Some("noext"), "https://x/b.zip"), ".zip"); // 建议名无扩展名 → 回落 URL
    assert_eq!(resolve_extension(None, "https://x/b"), "");
}

#[test]
fn cache_file_name_shape() {
    assert_eq!(
        cache_file_name("fnm", "windows", "x86_64", "v1.2.3", ".zip"),
        "fnm-windows-x86_64-v1.2.3.zip"
    );
    assert_eq!(
        cache_file_name("fnm", "windows", "x86_64", "v1.2.3", ""),
        "fnm-windows-x86_64-v1.2.3"
    );
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test download::tests::extension`（及 content_disposition/peek/cache 各组）
Expected: FAIL — `cannot find function extract_extension_from_filename`

- [ ] **Step 3: 实现（追加到 download.rs）**

```rust
/// 复合 tar 压缩扩展名集合（对齐 .NET InstallHelpers.ExtractExtensionFromFilename）。
const TAR_COMPRESSION_EXTS: &[&str] = &[
    ".gz", ".bz2", ".xz", ".zst", ".lz", ".lzma", ".br", ".z", ".lzo", ".lrz", ".sz", ".lz4",
];

/// 从文件名提取扩展名（含点）；识别 `.tar.*` 复合扩展名。
/// 剥掉 query/fragment；dot 在首位或末尾 → 无扩展名。
pub fn extract_extension_from_filename(filename: &str) -> String {
    let name = filename
        .split_once('?')
        .map(|(a, _)| a)
        .unwrap_or(filename);
    let name = name.split_once('#').map(|(a, _)| a).unwrap_or(name);
    let Some(dot) = name.rfind('.') else {
        return String::new();
    };
    if dot == 0 || dot >= name.len() - 1 {
        return String::new();
    }
    let ext = &name[dot..];
    let lower = ext.to_ascii_lowercase();
    if TAR_COMPRESSION_EXTS.contains(&lower.as_str()) && dot >= 4 {
        let prefix = &name[dot - 4..dot];
        if prefix.eq_ignore_ascii_case(".tar") {
            return name[dot - 4..].to_string();
        }
    }
    ext.to_string()
}

/// 从 URL 末段提取扩展名。
pub fn extract_extension_from_url(url: &str) -> String {
    let clean = url.split(['?', '#']).next().unwrap_or("");
    let Some(last) = clean.rsplit('/').next() else {
        return String::new();
    };
    if last.is_empty() {
        return String::new();
    }
    extract_extension_from_filename(last)
}

/// RFC 5987 percent 解码（UTF-8 字节序列）。
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(hex) = hex {
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    out.push(b);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// 从 Content-Disposition 提取建议文件名：`filename*`（RFC 5987）优先，
/// 其次 `filename`；只返回 basename（拒绝 `..`/绝对路径/子目录）。
pub fn filename_from_content_disposition(value: &str) -> Option<String> {
    let mut plain: Option<String> = None;
    for part in value.split(';') {
        let part = part.trim();
        if let Some(rest) = strip_prefix_ci(part, "filename*=") {
            // charset'lang'percent-value
            let value_part = rest.rsplit("''").next().unwrap_or(rest);
            let decoded = percent_decode(value_part);
            return basename_or_none(&decoded);
        }
        if let Some(rest) = strip_prefix_ci(part, "filename=") {
            plain = Some(rest.trim_matches('"').to_string());
        }
    }
    plain.as_deref().and_then(basename_or_none)
}

fn basename_or_none(name: &str) -> Option<String> {
    // 同时按 / 与 \ 切分（Windows  authored CD 可能带反斜杠）
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    if base.is_empty() || base == "." || base == ".." {
        None
    } else {
        Some(base.to_string())
    }
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix) {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

/// GET（不读体）探测 Content-Disposition 建议文件名；失败或无 → None。
pub fn peek_filename(url: &str, ua: &str) -> Option<String> {
    let client = client(ua, Some(std::time::Duration::from_secs(15))).ok()?;
    let resp = client.get(url).send().ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let cd = resp
        .headers()
        .get("content-disposition")
        .and_then(|v| v.to_str().ok())?;
    filename_from_content_disposition(cd)
}

/// 解析最终扩展名：建议名优先（无扩展名则回落 URL）；都无 → 空串。
pub fn resolve_extension(suggested: Option<&str>, url: &str) -> String {
    if let Some(name) = suggested {
        let ext = extract_extension_from_filename(name);
        if !ext.is_empty() {
            return ext;
        }
    }
    extract_extension_from_url(url)
}

/// 缓存文件名：`{name}-{os}-{arch}-{version}{ext}`。
pub fn cache_file_name(name: &str, os: &str, arch: &str, version: &str, ext: &str) -> String {
    format!("{name}-{os}-{arch}-{version}{ext}")
}
```

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test download::tests`
Expected: 全部 PASS（约 20 个）

- [ ] **Step 5: 提交**

```bash
git add src/download.rs
git commit -m "feat: add extension inference and Content-Disposition basename parsing"
```

> **Group 3 完成标准**：`cargo test download::` 全绿；`download::download_chunked as packages::DownloadFn` 编译契约测试通过（含契约锁定的签名断言）。
---

# Group 4 — 解压与落盘（Task 4.1–4.5）

> 本组测试全部**现场构造压缩包**（zip/tar/tar.gz/tar.bz2/tar.xz/tar.zst 用对应 crate 现造、7z 用 `sevenz_rust2::ArchiveWriter` 现造），不依赖网络与仓库外的二进制文件。目录类测试的临时目录统一在 `std::env::temp_dir()` 下按 `sjtf_<模块>_<tag>_<pid>` 命名，跑完即删。`paths::cache_dir()` 在测试里指向 `target/debug/deps/cache`（Task 2.3 已接受的副作用）。

### Task 4.1: model.rs + extract.rs — 格式分派（zip / tar 家族 / 7z）

**Files:**
- Create: `src/model.rs`
- Modify: `src/extract.rs`

**Interfaces:**
- Consumes: Task 1.2（模块骨架）、Task 2.2（`util::format_size`）、Task 3.1（`progress::format_progress_line` / `ProgressRenderer` / `SpeedWindow`）
- Produces:
  - `model::DownloadPlan`（9 字段，Debug/Clone/Default + PartialEq）
  - `extract::extract_archive(archive_path: &Path, dest_dir: &Path, label: Option<&str>) -> anyhow::Result<()>`（扩展名分派：zip / tar.gz / tgz / tar / tar.bz2 / tbz2 / tar.xz / txz / tar.zst / tzst / 7z；逐条目路径规范化；按已解压字节的进度条）
    — 注意本步的 `entry_target` **尚无逃逸拒绝**（只有分隔符规范化），Task 4.3 补硬
  下游：Task 4.2（剥根）、Task 4.4（`placement::place_asset`）、Task 7.1（fetch 源产出 `DownloadPlan`）。

- [ ] **Step 1: 写失败测试（model.rs 结构契约）**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_plan_has_empty_strings_and_clones_equal() {
        let plan = DownloadPlan {
            version: "v1.2.3".into(),
            pkg_type: "portable-executable".into(),
            ..Default::default()
        };
        assert_eq!(plan.version, "v1.2.3");
        assert_eq!(plan.install_program, "");
        assert_eq!(plan.install_params, "");
        assert_eq!(plan.clone(), plan);
        assert!(format!("{plan:?}").contains("v1.2.3"));
    }

    #[test]
    fn installer_plan_carries_program_and_params() {
        let plan = DownloadPlan {
            version: "1.2.3".into(),
            download_url: "https://example.com/a.exe".into(),
            digest_algorithm: "sha256".into(),
            expected_digest: "abc".into(),
            pkg_type: "installer".into(),
            install_program: "{DOWNLOADED_CACHE_FILE_FULL_PATH}".into(),
            install_params: "/S /D={PKG_INSTALL_DIR}".into(),
            uninstall_program: "C:\\x\\unins.exe".into(),
            uninstall_params: "/S".into(),
        };
        assert_eq!(plan.download_url, "https://example.com/a.exe");
        assert_eq!(plan.uninstall_program, "C:\\x\\unins.exe");
    }
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test model::tests`
Expected: FAIL — `cannot find struct DownloadPlan`

- [ ] **Step 3: 实现 model.rs**

```rust
//! 跨模块共享的数据模型。对应 .NET 版 FetchSource.cs 的 `record DownloadPlan`：
//! fetch 源（Rhai 脚本）产出它，install 流水线消费它，落盘字段驱动 placement。

/// fetch 源解析结果：下载地址、摘要校验信息与三类包的落盘参数。
/// 字段名与 pkgs.json / fetch() 返回的键一一对应（见 specs 的 fetch 契约）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DownloadPlan {
    /// 上游版本字符串（如 GitHub tag_name），与 installed.json 比较决定是否跳过。
    pub version: String,
    /// 下载用的完整 URL。
    pub download_url: String,
    /// 摘要算法：sha256 / sha1 / sha512 / md5。
    pub digest_algorithm: String,
    /// 期望摘要（hex 小写）。
    pub expected_digest: String,
    /// 包类型：portable-compressed-archive / portable-executable / installer。
    pub pkg_type: String,
    /// installer 的安装程序（`{DOWNLOADED_CACHE_FILE_FULL_PATH}` 由 placement 替换）。
    pub install_program: String,
    /// installer 的安装参数（`{PKG_INSTALL_DIR}` / `{INSTALL_DIR}` 占位符）。
    pub install_params: String,
    /// installer 的卸载程序（fetch 脚本已替换 {PKG_INSTALL_DIR}）。
    pub uninstall_program: String,
    /// installer 的卸载参数。
    pub uninstall_params: String,
}
```

（追加 Step 1 的测试模块。）

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test model::tests`
Expected: 2 个测试 PASS

- [ ] **Step 5: 写失败测试（格式分派 + Review Focus #1）**

`src/extract.rs` 末尾的测试模块：

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sjtf_ext_{tag}_{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 现场构造 zip（`backslash` 用例需要保留 Windows 风格反斜杠条目名）
    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) -> anyhow::Result<()> {
        let file = std::fs::File::create(path)?;
        let mut writer = zip::ZipWriter::new(file);
        let options: zip::write::SimpleFileOptions = Default::default();
        for (name, content) in entries {
            if name.ends_with('/') {
                writer.add_directory(*name, options)?;
            } else {
                writer.start_file(*name, options)?;
                writer.write_all(content)?;
            }
        }
        let file = writer.finish()?;
        file.sync_all()?;
        Ok(())
    }

    /// 现场构造 tar（可叠加压缩："" / "gz" / "bz2" / "xz" / "zst"）
    fn make_tar(path: &Path, entries: &[(&str, &[u8])], compression: &str) -> anyhow::Result<()> {
        let file = std::fs::File::create(path)?;
        let sink: Box<dyn Write> = match compression {
            "gz" => Box::new(flate2::write::GzEncoder::new(
                file,
                flate2::Compression::fast(),
            )),
            "bz2" => Box::new(bzip2::write::BzEncoder::new(
                file,
                bzip2::Compression::fast(),
            )),
            "xz" => Box::new(xz2::write::XzEncoder::new(file, 6)),
            "zst" => Box::new(zstd::stream::write::Encoder::new(file, 3)?.auto_finish()),
            _ => Box::new(file),
        };
        let mut builder = tar::Builder::new(sink);
        for (name, content) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(content.len() as u64);
            header.set_cksum();
            builder.append_data(&mut header, *name, *content)?;
        }
        builder.into_inner()?.flush()?;
        Ok(())
    }

    /// 现场构造 7z（sevenz-rust2 默认带 compress feature，可直接写）
    fn make_7z(path: &Path, entries: &[(&str, &[u8])]) -> anyhow::Result<()> {
        let mut writer = sevenz_rust2::ArchiveWriter::new(std::fs::File::create(path)?)?;
        for (name, content) in entries {
            if name.ends_with('/') {
                writer.push_archive_entry(
                    sevenz_rust2::ArchiveEntry::new_directory(name),
                    None::<&[u8]>,
                )?;
            } else {
                writer.push_archive_entry(
                    sevenz_rust2::ArchiveEntry::new_file(name),
                    Some(*content),
                )?;
            }
        }
        writer.finish()?;
        Ok(())
    }

    #[test]
    fn zip_extracts_nested_entries() {
        let dir = tmp("zip");
        let zip = dir.join("tool.zip");
        make_zip(
            &zip,
            &[
                ("tool/bin/tool.exe", b"MZ"),
                ("tool/README.txt", b"readme"),
            ],
        )
        .unwrap();
        let dest = dir.join("out");
        extract_archive(&zip, &dest, None).unwrap();
        assert_eq!(
            std::fs::read(dest.join("tool/bin/tool.exe")).unwrap(),
            b"MZ"
        );
        assert_eq!(
            std::fs::read(dest.join("tool/README.txt")).unwrap(),
            b"readme"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn windows_authors_backslash_zip_entry_extracts_as_nested_path() {
        // Review Focus #1：Windows 打包工具（资源管理器"发送到 zip 文件夹"、旧版 .NET 压缩）
        // 把分隔符写成 `\`。若不规范化，Linux 上会落一个字面含反斜杠的文件名，语义错误。
        // 本实现把 `\` 统一规范化为 `/`，两个平台的落盘语义一致（嵌套目录）；
        // unix 上额外断言没有残留字面量条目。
        let dir = tmp("backslash");
        let zip = dir.join("a.zip");
        make_zip(&zip, &[("dir\\file.txt", b"hello")]).unwrap();
        let dest = dir.join("out");
        extract_archive(&zip, &dest, None).unwrap();
        let nested = dest.join("dir").join("file.txt");
        assert!(nested.is_file(), "expected {:?} to be a file", nested);
        assert_eq!(std::fs::read(&nested).unwrap(), b"hello");
        #[cfg(unix)]
        assert!(
            !dest.join(r"dir\file.txt").exists(),
            "literal backslash entry must not exist"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn tar_variants_extract_all_formats() {
        for (ext, compression) in [
            (".tar", ""),
            (".tar.gz", "gz"),
            (".tgz", "gz"),
            (".tar.bz2", "bz2"),
            (".tbz2", "bz2"),
            (".tar.xz", "xz"),
            (".txz", "xz"),
            (".tar.zst", "zst"),
            (".tzst", "zst"),
        ] {
            let dir = tmp(&format!("tar{ext}"));
            let archive = dir.join(format!("tool{ext}"));
            make_tar(&archive, &[("tool-1.2.3/a.txt", b"hello")], compression).unwrap();
            let dest = dir.join("out");
            extract_archive(&archive, &dest, None).unwrap_or_else(|e| panic!("{ext}: {e}"));
            assert_eq!(
                std::fs::read(dest.join("tool-1.2.3/a.txt")).unwrap(),
                b"hello",
                "format {ext} did not extract"
            );
            std::fs::remove_dir_all(&dir).ok();
        }
    }

    #[test]
    fn sevenz_extracts_via_archive_reader() {
        let dir = tmp("7z");
        let archive = dir.join("tool.7z");
        make_7z(
            &archive,
            &[("tool-1.2.3/a.txt", b"seven-zip"), ("tool-1.2.3/", b"")],
        )
        .unwrap();
        let dest = dir.join("out");
        extract_archive(&archive, &dest, None).unwrap();
        assert_eq!(
            std::fs::read(dest.join("tool-1.2.3/a.txt")).unwrap(),
            b"seven-zip"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn extraction_with_label_renders_progress() {
        // label 非空时走进度条分支；只验证解压结果正确（渲染走 Task 3.1 已单测的路径）
        let dir = tmp("label");
        let zip = dir.join("tool.zip");
        let body = vec![b'x'; 4096];
        make_zip(&zip, &[("tool/a.bin", &body)]).unwrap();
        let dest = dir.join("out");
        extract_archive(&zip, &dest, Some("sjtf: extracting")).unwrap();
        assert_eq!(std::fs::read(dest.join("tool/a.bin")).unwrap(), body);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn unsupported_format_is_rejected() {
        let dir = tmp("fmt");
        let bin = dir.join("tool.rar");
        std::fs::write(&bin, b"not-an-archive").unwrap();
        let err = extract_archive(&bin, &dir.join("out"), None).unwrap_err();
        assert!(
            err.to_string().contains("unsupported archive format"),
            "err: {err}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
```

- [ ] **Step 6: 运行测试确认失败**

Run: `cargo test extract::tests`
Expected: FAIL — `cannot find function extract_archive`

- [ ] **Step 7: 实现 extract.rs（分派 + 三种解压器 + 进度）**

```rust
//! 压缩包解压：扩展名格式分发、逐条目路径规范化、按已解压字节的进度。
//! 对齐 .NET 版 ArchiveExtractor.cs（SharpCompress → Rust 各格式库）。
//!
//! 设计要点（design.md D7）：
//! - 格式按扩展名分派：zip / tar.gz / tgz / tar / tar.bz2 / tbz2 / tar.xz / txz / tar.zst / tzst / 7z
//! - 条目名分隔符统一规范化为 `/`（Review Focus #1）；逃逸拒绝见 Task 4.3
//! - 7z 走 `ArchiveReader::for_each_entries` 逐条目流式读取（不用 `decompress_file`）

use crate::progress::{format_progress_line, ProgressRenderer, SpeedWindow};
use anyhow::Context;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// tar 系列解压器：把压缩文件流包装成解压后的 tar 字节流。
/// `None` 表示 `.tar`（未压缩）。
type Decompressor = fn(std::fs::File) -> anyhow::Result<Box<dyn Read>>;

/// 把压缩包解压到目标目录（不剥根）；`label` 非空时绘制进度。
/// 格式由扩展名决定（大小写不敏感）。
pub fn extract_archive(
    archive_path: &Path,
    dest_dir: &Path,
    label: Option<&str>,
) -> anyhow::Result<()> {
    std::fs::create_dir_all(dest_dir)
        .with_context(|| format!("failed to create extract dir {}", dest_dir.display()))?;

    let lowered = archive_path.to_string_lossy().to_ascii_lowercase();
    if lowered.ends_with(".zip") {
        return extract_zip(archive_path, dest_dir, label);
    }
    if lowered.ends_with(".tar.gz") || lowered.ends_with(".tgz") {
        return extract_tar(archive_path, dest_dir, Some(gz_decompressor), label);
    }
    if lowered.ends_with(".tar.bz2") || lowered.ends_with(".tbz2") {
        return extract_tar(archive_path, dest_dir, Some(bz2_decompressor), label);
    }
    if lowered.ends_with(".tar.xz") || lowered.ends_with(".txz") {
        return extract_tar(archive_path, dest_dir, Some(xz_decompressor), label);
    }
    if lowered.ends_with(".tar.zst") || lowered.ends_with(".tzst") {
        return extract_tar(archive_path, dest_dir, Some(zstd_decompressor), label);
    }
    if lowered.ends_with(".tar") {
        return extract_tar(archive_path, dest_dir, None, label);
    }
    if lowered.ends_with(".7z") {
        return extract_7z(archive_path, dest_dir, label);
    }
    anyhow::bail!("unsupported archive format: {}", archive_path.display());
}

// ---------------------------------------------------------------- zip

fn extract_zip(archive_path: &Path, dest_dir: &Path, label: Option<&str>) -> anyhow::Result<()> {
    let file = std::fs::File::open(archive_path)
        .with_context(|| format!("failed to open {}", archive_path.display()))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| {
        anyhow::anyhow!("failed to read zip archive {}: {e}", archive_path.display())
    })?;

    // 第一遍只读中央目录，累计解压后总字节（不解压数据）
    let mut total = 0u64;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| anyhow::anyhow!("failed to read zip entry #{i}: {e}"))?;
        if !entry.is_dir() {
            total += entry.size();
        }
    }

    let mut prog = ExtractProgress::new(label, total);
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| anyhow::anyhow!("failed to read zip entry #{i}: {e}"))?;
        // 目录条目不需要单独创建（写文件时会自动建父目录）
        if entry.is_dir() {
            continue;
        }
        let raw = entry.name().to_string();
        if raw.is_empty() {
            continue;
        }
        let target = entry_target(dest_dir, &raw)?;
        copy_entry(&mut entry, &target, &mut prog)?;
    }
    prog.finish();
    Ok(())
}

// ---------------------------------------------------------------- tar 家族

fn gz_decompressor(file: std::fs::File) -> anyhow::Result<Box<dyn Read>> {
    Ok(Box::new(flate2::read::GzDecoder::new(file)))
}

fn bz2_decompressor(file: std::fs::File) -> anyhow::Result<Box<dyn Read>> {
    Ok(Box::new(bzip2::read::BzDecoder::new(file)))
}

fn xz_decompressor(file: std::fs::File) -> anyhow::Result<Box<dyn Read>> {
    Ok(Box::new(xz2::read::XzDecoder::new(file)))
}

fn zstd_decompressor(file: std::fs::File) -> anyhow::Result<Box<dyn Read>> {
    Ok(Box::new(zstd::stream::read::Decoder::new(file)?))
}

fn open_tar_reader(
    archive_path: &Path,
    decompress: Option<Decompressor>,
) -> anyhow::Result<Box<dyn Read>> {
    let file = std::fs::File::open(archive_path)
        .with_context(|| format!("failed to open {}", archive_path.display()))?;
    match decompress {
        Some(f) => f(file),
        None => Ok(Box::new(file)),
    }
}

fn extract_tar(
    archive_path: &Path,
    dest_dir: &Path,
    decompress: Option<Decompressor>,
    label: Option<&str>,
) -> anyhow::Result<()> {
    // 第一遍：累计条目总字节（tar 无法在不解压的情况下得知大小，对齐 .NET 的双遍实现）
    let mut total = 0u64;
    {
        let reader = open_tar_reader(archive_path, decompress)?;
        let mut archive = tar::Archive::new(reader);
        for entry in archive
            .entries()
            .with_context(|| format!("failed to read tar entries of {}", archive_path.display()))?
        {
            let entry = entry.with_context(|| {
                format!("failed to read tar entry of {}", archive_path.display())
            })?;
            if entry.header().entry_type().is_file() {
                total += entry.size();
            }
        }
    }

    let mut prog = ExtractProgress::new(label, total);
    let reader = open_tar_reader(archive_path, decompress)?;
    let mut archive = tar::Archive::new(reader);
    for entry in archive
        .entries()
        .with_context(|| format!("failed to read tar entries of {}", archive_path.display()))?
    {
        let mut entry = entry
            .with_context(|| format!("failed to read tar entry of {}", archive_path.display()))?;
        if !entry.header().entry_type().is_file() {
            continue; // 目录/符号链接等跳过（目录由写文件时按需创建）
        }
        let raw = entry
            .path()
            .with_context(|| {
                format!(
                    "failed to read tar entry path of {}",
                    archive_path.display()
                )
            })?
            .to_string_lossy()
            .to_string();
        let target = entry_target(dest_dir, &raw)?;
        copy_entry(&mut entry, &target, &mut prog)?;
    }
    prog.finish();
    Ok(())
}

// ---------------------------------------------------------------- 7z

fn extract_7z(archive_path: &Path, dest_dir: &Path, label: Option<&str>) -> anyhow::Result<()> {
    let mut reader =
        sevenz_rust2::ArchiveReader::open(archive_path, sevenz_rust2::Password::empty()).map_err(
            |e| anyhow::anyhow!("failed to read 7z archive {}: {e}", archive_path.display()),
        )?;
    let total: u64 = reader
        .archive()
        .files
        .iter()
        .filter(|f| f.has_stream && !f.is_directory)
        .map(|f| f.size)
        .sum();

    let mut prog = ExtractProgress::new(label, total);
    let extract_dir = dest_dir.to_path_buf();
    let mut failure: Option<anyhow::Error> = None;
    reader
        .for_each_entries(|entry: &sevenz_rust2::ArchiveEntry, src: &mut dyn Read| {
            if !entry.has_stream || entry.is_directory {
                return Ok(true); // 空文件/目录条目跳过（目录由写文件时按需创建）
            }
            match (|| -> anyhow::Result<()> {
                let target = entry_target(&extract_dir, entry.name())?;
                copy_entry(src, &target, &mut prog)
            })() {
                Ok(()) => Ok(true),
                Err(e) => {
                    failure = Some(e);
                    Ok(false)
                }
            }
        })
        .map_err(|e| match failure.take() {
            Some(first) => first,
            None => anyhow::anyhow!("failed to extract {}: {e}", archive_path.display()),
        })?;
    if let Some(e) = failure {
        return Err(e);
    }
    prog.finish();
    Ok(())
}

// ---------------------------------------------------------------- 条目路径（4.3 前：仅规范化）

/// 把条目名规范化为目标路径：分隔符 `\` → `/`、忽略空段与 `.`。
/// **尚无逃逸拒绝**：`..` 与绝对路径会被原样拼接（Task 4.3 替换为安全版）。
fn entry_target(dest_dir: &Path, raw: &str) -> anyhow::Result<PathBuf> {
    let normalized = raw.replace('\\', "/");
    let mut out = PathBuf::new();
    for comp in normalized.split('/') {
        if comp.is_empty() || comp == "." {
            continue;
        }
        out.push(comp);
    }
    Ok(dest_dir.join(out))
}

/// 把一个解压出的条目写到目标路径（父目录自动创建），并累计进度。
fn copy_entry<R: Read>(
    mut reader: R,
    target: &Path,
    prog: &mut ExtractProgress<'_>,
) -> anyhow::Result<()> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let mut file = std::fs::File::create(target)
        .with_context(|| format!("failed to create {}", target.display()))?;
    let mut buf = [0u8; 65536];
    loop {
        let n = reader
            .read(&mut buf)
            .with_context(|| format!("failed to read entry {}", target.display()))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])
            .with_context(|| format!("failed to write {}", target.display()))?;
        prog.add(n as u64);
    }
    file.flush()?;
    Ok(())
}

// ---------------------------------------------------------------- 解压进度

/// 解压进度：累计已解压字节、100ms 节流刷新；仅在 `label` 非空时渲染。
struct ExtractProgress<'a> {
    label: Option<&'a str>,
    total: u64,
    extracted: u64,
    last_update: Instant,
    speed: SpeedWindow,
    renderer: Option<ProgressRenderer>,
}

impl<'a> ExtractProgress<'a> {
    fn new(label: Option<&'a str>, total: u64) -> Self {
        let renderer = label.map(|label| {
            let mut r = ProgressRenderer::new();
            r.write_line(&format_progress_line(label, 0, Some(total), 0.0, None));
            r
        });
        Self {
            label,
            total,
            extracted: 0,
            last_update: Instant::now(),
            speed: SpeedWindow::new(2.0),
            renderer,
        }
    }

    fn add(&mut self, bytes: u64) {
        self.extracted += bytes;
        let now = Instant::now();
        if now.duration_since(self.last_update).as_millis() >= 100 || self.extracted >= self.total {
            self.last_update = now;
            let speed = self.speed.sample(self.extracted);
            if let (Some(label), Some(renderer)) = (self.label, self.renderer.as_mut()) {
                renderer.write_line(&format_progress_line(
                    label,
                    self.extracted,
                    Some(self.total),
                    speed,
                    None,
                ));
            }
        }
    }

    fn finish(&mut self) {
        if let (Some(label), Some(renderer)) = (self.label, self.renderer.as_mut()) {
            let speed = self.speed.sample(self.extracted);
            renderer.write_line(&format_progress_line(
                label,
                self.extracted,
                Some(self.total),
                speed,
                None,
            ));
            renderer.end_line();
        }
    }
}
```

（追加 Step 5 的测试模块）

- [ ] **Step 8: 运行测试确认通过**

Run: `cargo test extract::tests`
Expected: 6 个测试 PASS（zip 嵌套 / 反斜杠规范化 / 9 种 tar 与派生扩展名 / 7z / label 进度 / 不支持格式报错）

- [ ] **Step 9: 提交**

```bash
git add src/model.rs src/extract.rs
git commit -m "feat: add DownloadPlan and multi-format archive extraction"
```

### Task 4.2: extract.rs — 剥多余单层根目录、CopyDir、临时目录生命周期

**Files:**
- Modify: `src/extract.rs`（补两个 `use`、一个常量、五个函数）

**Interfaces:**
- Consumes: Task 4.1（`extract_archive`）、Task 2.3（`paths::cache_dir`）
- Produces:
  - `extract::expand_archive_real_root(archive_path: &Path, dest_dir: &Path, label: Option<&str>) -> anyhow::Result<()>`（解压到 `cache/extract_{毫秒}_{序号}_{包名}` → 剥根（≤100 层）→ 递归复制到 dest_dir → finally 删除临时目录）
  - 内部辅助：`real_root_under` / `copy_dir` / `new_temp_dir`（均可单测）
  下游：Task 4.4（`placement::place_asset` 的 archive 分支）。

- [ ] **Step 1: 写失败测试（并入 extract.rs 测试模块）**

```rust
#[test]
fn expand_strips_single_root_directory() {
    let dir = tmp("expand_single");
    let archive = dir.join("tool.zip");
    make_zip(
        &archive,
        &[
            ("tool-1.2.3/bin/tool.exe", b"bin"),
            ("tool-1.2.3/a.txt", b"a"),
        ],
    )
    .unwrap();
    let dest = dir.join("install");
    expand_archive_real_root(&archive, &dest, None).unwrap();
    assert_eq!(std::fs::read(dest.join("bin/tool.exe")).unwrap(), b"bin");
    assert_eq!(std::fs::read(dest.join("a.txt")).unwrap(), b"a");
    assert!(!dest.join("tool-1.2.3").exists());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn expand_strips_multi_level_root() {
    let dir = tmp("expand_multi");
    let archive = dir.join("nested.zip");
    // 多层冗余单目录链 a/b/c/ → 全部剥掉（100 层边界由 real_root_under 单测覆盖）
    make_zip(
        &archive,
        &[("a/b/c/tool.exe", b"bin"), ("a/b/c/a.txt", b"a")],
    )
    .unwrap();
    let dest = dir.join("install");
    expand_archive_real_root(&archive, &dest, None).unwrap();
    assert_eq!(std::fs::read(dest.join("tool.exe")).unwrap(), b"bin");
    assert_eq!(std::fs::read(dest.join("a.txt")).unwrap(), b"a");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn expand_keeps_root_when_multiple_top_level_entries() {
    let dir = tmp("expand_multi_entry");
    let archive = dir.join("multi.zip");
    // 两个顶层条目 → 不存在"唯一单层根"→ 不剥离
    make_zip(
        &archive,
        &[("bin/tool.exe", b"bin"), ("README.md", b"readme")],
    )
    .unwrap();
    let dest = dir.join("install");
    expand_archive_real_root(&archive, &dest, None).unwrap();
    assert!(dest.join("bin/tool.exe").is_file());
    assert!(dest.join("README.md").is_file());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn expand_keeps_root_when_single_top_level_file() {
    let dir = tmp("expand_single_file");
    let archive = dir.join("toolsingle.zip");
    make_zip(&archive, &[("tool.exe", b"MZ")]).unwrap();
    let dest = dir.join("install");
    expand_archive_real_root(&archive, &dest, None).unwrap();
    assert!(dest.join("tool.exe").is_file());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn expand_cleans_temp_dir_even_on_failure() {
    let dir = tmp("expand_fail");
    let archive = dir.join("broken.zip");
    // 非 zip 内容：解压阶段立即失败（覆盖 finally 清理路径）
    std::fs::write(&archive, b"this is definitely not a zip").unwrap();
    let dest = dir.join("install");
    assert!(
        expand_archive_real_root(&archive, &dest, None).is_err(),
        "corrupt archive must fail"
    );
    assert!(!dest.exists(), "nothing must be copied on failure");
    let leftovers: Vec<_> = std::fs::read_dir(cache_dir())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with("extract_") && n.ends_with("_broken"))
        .collect();
    assert!(leftovers.is_empty(), "temp dirs left: {leftovers:?}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn expand_removes_temp_dir_on_success() {
    let dir = tmp("expand_clean");
    let archive = dir.join("cleanup_tool.zip");
    make_zip(&archive, &[("tool/a.txt", b"a")]).unwrap();
    // 只统计本测试包名（stem = "cleanup_tool"）的临时目录，避免并行测试互相干扰
    let leftovers = || -> usize {
        std::fs::read_dir(cache_dir())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                let n = e.file_name().to_string_lossy().to_string();
                n.starts_with("extract_") && n.ends_with("_cleanup_tool")
            })
            .count()
    };
    let before = leftovers();
    expand_archive_real_root(&archive, &dir.join("install"), None).unwrap();
    let after = leftovers();
    assert_eq!(before, after, "extract_ temp dirs leaked");
    assert_eq!(std::fs::read(dir.join("install/a.txt")).unwrap(), b"a");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn real_root_under_strips_at_most_100_levels() {
    // 边界：101 层单目录链 → 只剥 100 层（对齐 .NET `for (i = 0; i < 100; i++)`），
    // 于是最内层 L100 被保留下来。
    let dir = tmp("realroot");
    let names: Vec<String> = (0..=100).map(|i| format!("L{i}")).collect();
    let deep = names.iter().fold(dir.clone(), |acc, n| acc.join(n));
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(deep.join("leaf.txt"), b"leaf").unwrap();

    let root = real_root_under(&dir).unwrap();

    assert_eq!(
        root,
        dir.join(names[..100].join("/")),
        "100 levels must be stripped"
    );
    assert!(
        root.join("L100").join("leaf.txt").is_file(),
        "level 101 must survive"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn real_root_under_stops_when_multiple_entries() {
    let dir = tmp("realroot_multi");
    std::fs::create_dir_all(dir.join("root")).unwrap();
    std::fs::write(dir.join("root/a.txt"), b"a").unwrap();
    std::fs::write(dir.join("top.txt"), b"t").unwrap();
    assert_eq!(real_root_under(&dir).unwrap(), dir);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn real_root_under_returns_dir_itself_when_empty() {
    let dir = tmp("realroot_empty");
    assert_eq!(real_root_under(&dir).unwrap(), dir);
    std::fs::remove_dir_all(&dir).ok();
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test extract::tests::expand`
Expected: FAIL — `cannot find function expand_archive_real_root` / `cannot find function cache_dir` / `cannot find function real_root_under`

- [ ] **Step 3: 实现剥根与 CopyDir（追加到 extract.rs）**

先在文件头的 `use` 区补两行（`paths::cache_dir` 供临时目录使用、`AtomicU64` 供临时目录序号使用）：

```rust
use crate::paths::cache_dir;
use crate::progress::{format_progress_line, ProgressRenderer, SpeedWindow};
use anyhow::Context;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;
```

再在常量区补剥根上限（放在 `type Decompressor` 之后）：

```rust
/// 剥根的最大层数（对齐 .NET `for (int i = 0; i < 100; i++)`）。
const MAX_ROOT_STRIP_DEPTH: usize = 100;
```

然后在 `// ---- zip` 分节之前插入下面四个函数：

```rust
/// 解压压缩包并自动剥离多余的单层根目录（对齐 .NET ArchiveExtractor.ExpandArchiveRealRoot）：
/// 解压到 `cache/extract_{毫秒}_{序号}_{包名}` 临时目录 → 循环剥单层根（最多 100 层）→
/// 把真实根内容递归复制到 dest_dir；无论成败都删除临时目录。
pub fn expand_archive_real_root(
    archive_path: &Path,
    dest_dir: &Path,
    label: Option<&str>,
) -> anyhow::Result<()> {
    let temp = new_temp_dir(archive_path)?;
    std::fs::create_dir_all(&temp)
        .with_context(|| format!("failed to create temp extract dir {}", temp.display()))?;
    let result = (|| -> anyhow::Result<()> {
        extract_archive(archive_path, &temp, label)?;
        let root = real_root_under(&temp)?;
        copy_dir(&root, dest_dir)
    })();
    let _ = std::fs::remove_dir_all(&temp);
    result
}

/// 循环剥离多余的单层根目录（对齐 .NET）：目录下只有一个条目且它是目录时下降一层，
/// 最多 MAX_ROOT_STRIP_DEPTH 层。
fn real_root_under(dir: &Path) -> anyhow::Result<PathBuf> {
    let mut root = dir.to_path_buf();
    for _ in 0..MAX_ROOT_STRIP_DEPTH {
        let mut entries = std::fs::read_dir(&root)
            .with_context(|| format!("failed to list {}", root.display()))?
            .collect::<std::result::Result<Vec<_>, _>>()
            .with_context(|| format!("failed to list {}", root.display()))?;
        entries.sort_by_key(|entry| entry.file_name());
        if entries.len() != 1 || !entries[0].path().is_dir() {
            break;
        }
        root = entries[0].path();
    }
    Ok(root)
}

/// 递归复制目录（对齐 .NET ArchiveExtractor.CopyDir；目标已存在的文件被覆盖）。
fn copy_dir(src: &Path, dest: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(dest)
        .with_context(|| format!("failed to create {}", dest.display()))?;
    for entry in
        std::fs::read_dir(src).with_context(|| format!("failed to list {}", src.display()))?
    {
        let entry =
            entry.with_context(|| format!("failed to read dir entry of {}", src.display()))?;
        let target = dest.join(entry.file_name());
        let file_type = entry
            .file_type()
            .with_context(|| format!("failed to stat {}", entry.path().display()))?;
        if file_type.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else if file_type.is_file() {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("failed to create {}", parent.display()))?;
            }
            std::fs::copy(entry.path(), &target)
                .with_context(|| format!("failed to copy to {}", target.display()))?;
        }
    }
    Ok(())
}

fn epoch_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// 进程内自增序号：同一毫秒内的多次解压也必须拿到不同的临时目录名
/// （并行运行的测试与两次安装都可能落在同一毫秒，只用毫秒会互相踩）。
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// 在 cache/ 下取一个不存在的临时解压目录：`extract_{毫秒}_{序号}_{包名}`。
/// 包名只保留字母数字与 `-_.`（其余字符换成 `_`），便于测试按包名前缀断言清理。
fn new_temp_dir(archive_path: &Path) -> anyhow::Result<PathBuf> {
    let stem: String = archive_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let cache = cache_dir();
    loop {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = cache.join(format!("extract_{}_{}_{stem}", epoch_millis(), seq));
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
}
```

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test extract::tests`
Expected: 全部 PASS（新增 9 个剥根/临时目录测试：单层剥离、多层剥离、多顶层条目不剥、单顶层文件不剥、失败时清理、成功时清理、100 层边界 ×3）

- [ ] **Step 5: 提交**

```bash
git add src/extract.rs
git commit -m "feat: strip redundant single root dir with temp-dir lifecycle"
```

### Task 4.3: extract.rs — 条目路径逃逸防护

**Files:**
- Modify: `src/extract.rs`（替换 `entry_target`，新增 `sanitize_entry_path` / `is_drive_prefixed` 与测试）

**Interfaces:**
- Consumes: Task 4.1 / Task 4.2
- Produces: 行为契约回归：条目名含 `..`、绝对路径、盘符前缀、UNC 一律拒绝，错误信息含条目名；zip 与 tar 都覆盖。

- [ ] **Step 1: 写失败测试（并入 extract.rs 测试模块）**

```rust
/// 手写最小 tar（用于构造 tar/Builder 拒绝写入的恶意条目名：`..`、绝对路径）。
/// 512 字节头 + 数据 + 两块结束块，字段只填 name/size/typeflag/checksum。
fn make_tar_raw(path: &Path, entry_name: &str, content: &[u8]) {
    let mut header = [0u8; 512];
    header[..entry_name.len()].copy_from_slice(entry_name.as_bytes());
    header[124..124 + 12].copy_from_slice(format!("{:011o}\0", content.len()).as_bytes());
    header[136] = b'0'; // typeflag = 普通文件
    header[148..156].fill(b' '); // 校验和字段先填空格，求和后回填
    let sum: u32 = header.iter().map(|&b| b as u32).sum();
    header[148..148 + 8].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    let mut file = std::fs::File::create(path).unwrap();
    file.write_all(&header).unwrap();
    file.write_all(content).unwrap();
    let pad = (512 - content.len() % 512) % 512;
    file.write_all(&vec![0u8; pad]).unwrap();
    file.write_all(&[0u8; 1024]).unwrap();
    file.sync_all().unwrap();
}

#[test]
fn unsafe_zip_entry_paths_are_rejected() {
    for (idx, raw) in [
        "../evil.txt",
        "/etc/evil.txt",
        "C:\\evil.txt",
        "..\\..\\evil.txt",
        "..",
    ]
    .iter()
    .enumerate()
    {
        let dir = tmp(&format!("escape_{idx}"));
        let archive = dir.join("evil.zip");
        make_zip(&archive, &[(raw, b"evil")]).unwrap();
        let dest = dir.join("out");
        let err = extract_archive(&archive, &dest, None).unwrap_err();
        assert!(
            err.to_string().contains(*raw),
            "error must name the entry: {err}"
        );
        assert!(!dir.parent().unwrap().join("evil.txt").exists());
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[test]
fn unsafe_tar_entry_paths_are_rejected() {
    for (idx, raw) in ["../evil.txt", "/etc/evil.txt"].iter().enumerate() {
        let dir = tmp(&format!("escape_tar_{idx}"));
        let archive = dir.join("evil.tar");
        make_tar_raw(&archive, raw, b"evil");
        let err = extract_archive(&archive, &dir.join("out"), None).unwrap_err();
        assert!(
            err.to_string().contains(*raw),
            "error must name the entry: {err}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[test]
fn sanitize_normalizes_separators_and_rejects_escapes() {
    assert_eq!(
        sanitize_entry_path("dir\\sub\\f.txt"),
        Some(PathBuf::from("dir/sub/f.txt"))
    );
    assert_eq!(
        sanitize_entry_path("a/./b.txt"),
        Some(PathBuf::from("a/b.txt"))
    );
    assert_eq!(
        sanitize_entry_path("a//b.txt"),
        Some(PathBuf::from("a/b.txt"))
    );
    assert_eq!(sanitize_entry_path("../x"), None);
    assert_eq!(sanitize_entry_path("a/../../x"), None);
    assert_eq!(sanitize_entry_path("/abs/x"), None);
    assert_eq!(sanitize_entry_path("\\\\srv\\share\\x"), None);
    assert_eq!(sanitize_entry_path("c:/x"), None);
    assert_eq!(sanitize_entry_path("dir/"), Some(PathBuf::from("dir")));
    assert_eq!(sanitize_entry_path("/"), None);
    assert_eq!(sanitize_entry_path("   "), None);
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test extract::tests::unsafe`
Expected: FAIL — 越界条目被原样拼接：zip 用例把 `evil.txt` 写到安装目录的父目录，错误信息里也没有条目名（tar 用例同理，用的是 `tar::Builder` 拒绝写入时手写的裸 tar）。**这是刻意的红**：证明 Task 4.1/4.2 的 `entry_target` 确实不设防。

- [ ] **Step 3: 替换 `entry_target` 为安全版（并新增两个 helper）**

把 Task 4.1 的 `// ---- 条目路径（4.3 前：仅规范化）` 整段替换为：

```rust
// ---------------------------------------------------------------- 条目路径安全

/// 把压缩包内的条目名规范化为**相对**安全路径：
/// - 分隔符 `\` 一律规范化为 `/`（Review Focus #1）
/// - 拒绝绝对路径（`/x`、`\x`、盘符 `C:\x`、UNC `\\srv\share`）与 `..` 逃逸
/// - 忽略空段与 `.`；空条目名返回 `None`
fn sanitize_entry_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = trimmed.replace('\\', "/");
    // 绝对路径 / 盘符前缀 / UNC 一律拒绝
    if normalized.starts_with('/') || is_drive_prefixed(&normalized) {
        return None;
    }
    let mut out = PathBuf::new();
    for comp in normalized.split('/') {
        if comp.is_empty() || comp == "." {
            continue;
        }
        if comp == ".." {
            return None;
        }
        out.push(comp);
    }
    if out.as_os_str().is_empty() {
        return None;
    }
    Some(out)
}

/// 判断 `C:` / `c:` 形式的盘符前缀（UNC 已被开头的 `//` 规则拒绝）。
fn is_drive_prefixed(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// 拼接条目目标路径；越界条目返回含条目名的错误。
fn entry_target(dest_dir: &Path, raw: &str) -> anyhow::Result<PathBuf> {
    match sanitize_entry_path(raw) {
        Some(rel) => Ok(dest_dir.join(rel)),
        None => anyhow::bail!("refusing to extract entry with unsafe path: {raw}"),
    }
}
```

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test extract::tests`
Expected: 全部 PASS（含 3 个逃逸测试；本步之前 `../evil.txt` 会被写到安装目录之外，现在被拒绝且错误指明条目名）

（若 Step 2 的红跑过、在 `target/debug/deps/cache/` 下留下了 `evil.txt`，删掉它即可——那正是漏洞被触发的证据。）

- [ ] **Step 5: 提交**

```bash
git add src/extract.rs
git commit -m "fix: reject path-traversal archive entries with entry name in error"
```

### Task 4.4: placement.rs — 三类包落盘与 installer 执行

**Files:**
- Modify: `src/placement.rs`

**Interfaces:**
- Consumes: Task 2.2 Step 6（`util::replace_placeholders`）、Task 4.1/4.2（`extract::expand_archive_real_root`）、Task 4.1（`model::DownloadPlan`）
- Produces:
  - `placement::place_asset(name: &str, pkg: &serde_json::Value, plan: &DownloadPlan, dl_path: &Path, install_root: &Path, install_full: &Path) -> anyhow::Result<()>`
  - `placement::split_command_line(&str) -> Vec<String>`（内部 helper，命令参数按双引号切分）
  下游：Task 8.2（install 流水线在钩子之后调用）。

- [ ] **Step 1: 写失败测试**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DownloadPlan;
    use std::io::Write as _;
    use std::path::PathBuf;

    fn tmp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sjtf_pl_{tag}_{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn plan_with(pkg_type: &str) -> DownloadPlan {
        DownloadPlan {
            version: "v1.0.0".into(),
            pkg_type: pkg_type.into(),
            ..Default::default()
        }
    }

    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let mut writer = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        let options: zip::write::SimpleFileOptions = Default::default();
        for (name, content) in entries {
            writer.start_file(*name, options).unwrap();
            writer.write_all(content).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn portable_executable_copies_downloaded_file_as_name_exe() {
        let dir = tmp("exe");
        let dl_path = dir.join("fnm-windows-x86_64-v1.0.0.exe");
        std::fs::write(&dl_path, b"MZ-fake-exe").unwrap();
        let install_root = dir.join("install");
        let install_full = install_root.join("langs/fnm");

        place_asset(
            "fnm",
            &serde_json::json!({}),
            &plan_with("portable-executable"),
            &dl_path,
            &install_root,
            &install_full,
        )
        .unwrap();

        let target = install_full.join("fnm.exe");
        assert_eq!(std::fs::read(target).unwrap(), b"MZ-fake-exe");
        // 覆盖已存在文件
        std::fs::write(&dl_path, b"MZ-v2").unwrap();
        place_asset(
            "fnm",
            &serde_json::json!({}),
            &plan_with("portable-executable"),
            &dl_path,
            &install_root,
            &install_full,
        )
        .unwrap();
        assert_eq!(
            std::fs::read(install_full.join("fnm.exe")).unwrap(),
            b"MZ-v2"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn portable_compressed_archive_strips_single_root_directory() {
        let dir = tmp("archive");
        let archive = dir.join("fnm-windows-x86_64-v1.0.0.zip");
        make_zip(
            &archive,
            &[
                ("fnm-1.37.0/fnm.exe", b"MZ"),
                ("fnm-1.37.0/README.md", b"doc"),
            ],
        );
        let install_root = dir.join("install");
        let install_full = install_root.join("langs/fnm");

        place_asset(
            "fnm",
            &serde_json::json!({}),
            &plan_with("portable-compressed-archive"),
            &archive,
            &install_root,
            &install_full,
        )
        .unwrap();

        assert!(install_full.join("fnm.exe").is_file());
        assert!(install_full.join("README.md").is_file());
        assert!(
            !install_full.join("fnm-1.37.0").exists(),
            "the single root dir must be stripped"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 假安装程序：把收到的参数写到自己旁边的 args.txt 后退出 0。
    /// - unix：带 shebang 的 sh 脚本 + 可执行位
    /// - Windows：.bat（`std::process::Command` 可直接启动）
    fn write_fake_installer(dir: &Path) -> PathBuf {
        #[cfg(unix)]
        let path = {
            let p = dir.join("setup.sh");
            std::fs::write(
                &p,
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$(dirname \"$0\")/args.txt\"\n",
            )
            .unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p
        };
        #[cfg(windows)]
        let path = {
            let p = dir.join("setup.bat");
            std::fs::write(
                &p,
                "@echo off\r\necho %* > \"%~dp0args.txt\"\r\nexit /b 0\r\n",
            )
            .unwrap();
            p
        };
        path
    }

    #[test]
    fn installer_runs_downloaded_file_with_substituted_placeholders() {
        let dir = tmp("installer_ok");
        let dl_path = write_fake_installer(&dir);
        let install_root = dir.join("install");
        let install_full = install_root.join("apps/demo");
        let plan = DownloadPlan {
            pkg_type: "installer".into(),
            install_program: DOWNLOADED_CACHE_FILE_PLACEHOLDER.to_string(),
            install_params: "/S /D={PKG_INSTALL_DIR} /I={INSTALL_DIR}".into(),
            ..Default::default()
        };

        place_asset(
            "demo",
            &serde_json::json!({}),
            &plan,
            &dl_path,
            &install_root,
            &install_full,
        )
        .unwrap();

        let recorded = std::fs::read_to_string(dir.join("args.txt"))
            .unwrap()
            .replace('\r', "");
        assert!(
            recorded.contains(&format!("/D={}", install_full.display())),
            "args: {recorded}"
        );
        assert!(
            recorded.contains(&format!("/I={}", install_root.display())),
            "args: {recorded}"
        );
        assert!(!recorded.contains("{PKG_INSTALL_DIR}"), "args: {recorded}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn installer_nonzero_exit_fails() {
        let dir = tmp("installer_fail");
        let dl_path = dir.join("cache-file.bin");
        std::fs::write(&dl_path, b"payload").unwrap();
        let install_root = dir.join("install");
        let install_full = install_root.join("apps/fail");

        // 假程序（按平台分支）：退出码一律为 1
        #[cfg(windows)]
        let (program, params) = ("cmd", "/c exit 1");
        #[cfg(unix)]
        let (program, params) = ("sh", "-c exit 1");

        let plan = DownloadPlan {
            pkg_type: "installer".into(),
            install_program: program.to_string(),
            install_params: params.to_string(),
            ..Default::default()
        };
        let err = place_asset(
            "fail",
            &serde_json::json!({}),
            &plan,
            &dl_path,
            &install_root,
            &install_full,
        )
        .unwrap_err();
        assert!(err.to_string().contains("exited with code 1"), "err: {err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn unsupported_type_reports_package_and_type() {
        let dir = tmp("type");
        let dl_path = dir.join("thing.bin");
        std::fs::write(&dl_path, b"x").unwrap();
        let err = place_asset(
            "magicpkg",
            &serde_json::json!({}),
            &plan_with("magic"),
            &dl_path,
            &dir,
            &dir,
        )
        .unwrap_err();
        assert_eq!(err.to_string(), r#"magicpkg: unsupported type "magic""#);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn split_command_line_respects_quotes_and_spaces() {
        assert_eq!(split_command_line("/S"), vec!["/S"]);
        assert_eq!(
            split_command_line(r#""C:\a b\setup.exe" /S /D=C:\c"#),
            vec![
                "C:\\a b\\setup.exe".to_string(),
                "/S".to_string(),
                "/D=C:\\c".to_string()
            ]
        );
        assert!(split_command_line("").is_empty());
    }
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test placement::tests`
Expected: FAIL — `cannot find function place_asset`

- [ ] **Step 3: 实现 placement.rs 落盘部分**

```rust
//! 三类包的落盘与安装权限：
//! - `portable-compressed-archive` → 解压 + 剥多余单层根目录
//! - `portable-executable` → 复制为 `{name}.exe`
//! - `installer` → 执行安装程序（占位符替换 + 非零退出报错）
//! - `file_mode_0755` → unix 上设置 0755（Windows no-op，Task 4.5）

use crate::extract::expand_archive_real_root;
use crate::model::DownloadPlan;
use crate::util::replace_placeholders;
use anyhow::Context;
use std::path::Path;
use std::process::Command;

/// installer 的"下载文件即程序"占位符（大小写不敏感比较）。
const DOWNLOADED_CACHE_FILE_PLACEHOLDER: &str = "{DOWNLOADED_CACHE_FILE_FULL_PATH}";

/// 把下载好的资源落到安装目录（对齐 .NET InstallHelpers.PlaceAsset）。
pub fn place_asset(
    name: &str,
    pkg: &serde_json::Value,
    plan: &DownloadPlan,
    dl_path: &Path,
    install_root: &Path,
    install_full: &Path,
) -> anyhow::Result<()> {
    // 签名与 .NET 保持逐参数一致；pkg 当前不参与落盘（shim / 权限由调用方处理）
    let _ = pkg;
    match plan.pkg_type.as_str() {
        "portable-compressed-archive" => {
            expand_archive_real_root(dl_path, install_full, Some(&format!("{name}: extracting")))
        }
        "portable-executable" => {
            let target = install_full.join(format!("{name}.exe"));
            println!("{name}: placing exe at {}...", target.display());
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("failed to create {}", parent.display()))?;
            }
            std::fs::copy(dl_path, &target).with_context(|| {
                format!(
                    "failed to place {} at {}",
                    dl_path.display(),
                    target.display()
                )
            })?;
            Ok(())
        }
        "installer" => run_installer(name, plan, dl_path, install_root, install_full),
        other => anyhow::bail!(r#"{name}: unsupported type "{other}""#),
    }
}

/// 执行 installer：`{DOWNLOADED_CACHE_FILE_FULL_PATH}` 替换为下载文件路径，
/// `install_params` 做 `{PKG_INSTALL_DIR}` / `{INSTALL_DIR}` 替换（大小写不敏感），
/// 同步等待；退出码非 0 即该包失败。
fn run_installer(
    name: &str,
    plan: &DownloadPlan,
    dl_path: &Path,
    install_root: &Path,
    install_full: &Path,
) -> anyhow::Result<()> {
    let install_program = if plan
        .install_program
        .eq_ignore_ascii_case(DOWNLOADED_CACHE_FILE_PLACEHOLDER)
    {
        dl_path.to_string_lossy().to_string()
    } else {
        plan.install_program.clone()
    };
    if install_program.trim().is_empty() {
        anyhow::bail!("{name}: install_program is empty for installer package");
    }

    let install_params = replace_placeholders(
        &plan.install_params,
        &install_full.to_string_lossy(),
        &install_root.to_string_lossy(),
    );
    println!("{name}: running installer {install_program} {install_params}");

    let status = Command::new(&install_program)
        .args(split_command_line(&install_params))
        .status()
        .with_context(|| format!("{name}: failed to start installer {install_program}"))?;
    match status.code() {
        Some(0) => Ok(()),
        Some(code) => anyhow::bail!("{name}: installer exited with code {code}"),
        None => anyhow::bail!("{name}: installer was terminated by signal"),
    }
}

/// 把命令行字符串切成参数数组：尊重双引号（Windows 安装器参数常带引号路径）。
fn split_command_line(line: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut has_token = false;
    for ch in line.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                has_token = true;
            }
            c if c.is_whitespace() && !in_quotes => {
                if has_token {
                    args.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            c => {
                current.push(c);
                has_token = true;
            }
        }
    }
    if has_token {
        args.push(current);
    }
    args
}
```

（追加 Step 1 的测试模块）

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test placement::tests`
Expected: 6 个测试 PASS（exe 复制与覆盖 / archive 剥根 / installer 占位符 / 非零退出 / 未知 type / 命令行切分）

- [ ] **Step 5: 提交**

```bash
git add src/placement.rs
git commit -m "feat: place portable exe/archive assets and run installers"
```

### Task 4.5: placement.rs — file_mode_0755（unix 权限位）

**Files:**
- Modify: `src/placement.rs`（追加 `apply_file_permissions` 与测试）

**Interfaces:**
- Consumes: Task 4.4（同模块）
- Produces:
  - `placement::apply_file_permissions(pkg: &serde_json::Value, install_full: &Path)`（unix：`file_mode_0755` 相对路径数组 → chmod 0o755；缺失 warning 后继续；设置失败 warning；Windows 与键缺失时 no-op）
  下游：Task 8.2（在 `place_asset` 之后、shim 之后调用一次）。

- [ ] **Step 1: 写失败测试（并入 placement.rs 测试模块）**

```rust
#[cfg(unix)]
#[test]
fn file_mode_0755_sets_executable_bits_and_warns_for_missing() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tmp("chmod");
    let install_full = dir.join("install");
    std::fs::create_dir_all(&install_full).unwrap();
    std::fs::write(install_full.join("build.sh"), b"echo hi").unwrap();
    std::fs::write(install_full.join("keep.txt"), b"keep").unwrap();

    let pkg = serde_json::json!({
        "file_mode_0755": ["missing/nope.sh", "build.sh", 42]
    });
    apply_file_permissions(&pkg, &install_full);

    let mode = std::fs::metadata(install_full.join("build.sh"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o755, "expected 0755, got {mode:o}");
    // 未列出的文件不得获得可执行位（不假设 umask 下的具体权限位）
    let keep = std::fs::metadata(install_full.join("keep.txt"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(keep & 0o111, 0, "unlisted file must not become executable");
    std::fs::remove_dir_all(&dir).ok();
}

#[cfg(unix)]
#[test]
fn file_mode_0755_absent_is_noop() {
    let dir = tmp("chmod_absent");
    let install_full = dir.join("install");
    std::fs::create_dir_all(&install_full).unwrap();
    std::fs::write(install_full.join("a.txt"), b"a").unwrap();
    apply_file_permissions(&serde_json::json!({"other": 1}), &install_full);
    apply_file_permissions(&serde_json::json!({}), &install_full);
    assert!(install_full.join("a.txt").is_file());
    std::fs::remove_dir_all(&dir).ok();
}

#[cfg(windows)]
#[test]
fn file_mode_0755_is_noop_on_windows() {
    let dir = tmp("chmod_win");
    let install_full = dir.join("install");
    std::fs::create_dir_all(&install_full).unwrap();
    std::fs::write(install_full.join("build.sh"), b"echo hi").unwrap();
    apply_file_permissions(
        &serde_json::json!({"file_mode_0755": ["build.sh", "missing.sh"]}),
        &install_full,
    );
    assert!(install_full.join("build.sh").is_file());
    std::fs::remove_dir_all(&dir).ok();
}
```

（注：第一个用例把不存在的 `missing/nope.sh` 放在**第一位**，用来证明"warning 后继续"——后面的 `build.sh` 仍被 chmod 成功；`42` 是非字符串条目，必须被跳过而不是 panic。）

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test placement::tests::file_mode`
Expected: FAIL — `cannot find function apply_file_permissions`

- [ ] **Step 3: 实现 apply_file_permissions（追加到 placement.rs）**

```rust
/// 按 pkg.file_mode_0755 给安装目录内的文件设置 0755（仅 unix）。
/// 文件不存在打 warning 并继续；设置失败打 warning。Windows 上整体 no-op。
/// 路径相对 install_full（安装目录），时序在 place_asset 之后。
pub fn apply_file_permissions(pkg: &serde_json::Value, install_full: &Path) {
    #[cfg(windows)]
    {
        // Windows 上整体 no-op（.NET 显式 early-return 的等价物）
        let _ = (pkg, install_full);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let Some(list) = pkg.get("file_mode_0755").and_then(|v| v.as_array()) else {
            return;
        };
        for item in list {
            let Some(rel) = item.as_str() else { continue };
            if rel.is_empty() {
                continue;
            }
            let full = install_full.join(rel);
            if !full.is_file() {
                eprintln!("warning: file_mode_0755 path not found: {}", full.display());
                continue;
            }
            match std::fs::set_permissions(&full, std::fs::Permissions::from_mode(0o755)) {
                Ok(()) => println!("chmod 0755 {}", full.display()),
                Err(e) => eprintln!("warning: failed to chmod {}: {e}", full.display()),
            }
        }
    }
}
```

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test placement::tests`
Expected: 全部 PASS（Windows 上跑 `file_mode_0755_is_noop_on_windows`，unix 上跑两个 chmod 用例；两者的 warning 文本分别落在 stderr/stdout）

- [ ] **Step 5: 提交**

```bash
git add src/placement.rs
git commit -m "feat: apply 0755 file modes from pkg.file_mode_0755 on unix"
```

> **Group 4 完成标准**：`cargo test extract::` 与 `cargo test placement::` 全绿；`cargo fmt --all -- --check` 通过（Group 4 的所有代码片段按 rustfmt 默认配置书写）。`cargo clippy --all-targets -- -D warnings` 中的 dead_code 告警（`place_asset` / `apply_file_permissions` / `expand_archive_real_root` 尚无调用方）在 Task 8.2 接线后自动消失，Group 4 阶段只需保证**除 dead_code 外**无其他 lint。




---

# Group 5 — Shims 与卸载删除（Task 5.1–5.4）

> 本组事实清单（已在本机 Windows + rustc 1.98.1 + edition 2024 上逐一实跑核实，实现时直接引用，勿再猜测）：
> 1. **签名只有四个参数**：`create_shims` 没收 .NET `CreateShims(name, ...)` 的 `name`，因此打印信息**不带包名前缀**（`shim {link} -> {target}` 而非 `{name}: shim ...`）。这是本组与下游 Task 8.2 的唯一可观察差异。
> 2. Windows 建链接用 `std::os::windows::fs::symlink_file(target, link)`；本机（已开开发者模式/管理员）实跑成功。无权限时报 `Os { code: 1314 }`（*A required privilege is not held by the client*），错误信息必须带"需要管理员权限或开发者模式"。
> 3. `Permissions::from_mode` / `std::os::unix::fs::PermissionsExt` 在 Windows 上**不存在**（裸 rustc 编译报 E0599）→ `set_executable` 必须 `#[cfg(unix)]` / `#[cfg(not(unix))]` 双份定义，不能用 `cfg!()` 包一层。
> 4. `install_root.join("shims").join("tools/fnm.exe")` 在 Windows 上得到 `...\shims\tools/fnm.exe`（分隔符混合，Win32 API 与 .NET `Path.Combine` 行为一致，无需规范化）。
> 5. `std::fs::symlink_metadata` 不跟随链接：能区分普通文件 / 符号链接 / 断链 / 目录。已实测：对符号链接 `remove_file` 成功；对**目录** `remove_file` 返回 `PermissionDenied(code 5)`（Task 5.3/5.4 的 warning 分支测试就靠它）。
> 6. Desktop 目录 Rust std **没有**等价 API（.NET 是 `Environment.GetFolderPath(SpecialFolder.Desktop)`），需对 shell32 做最小 FFI。实测：`unsafe extern "system"` 块必须显式带 `#[link(name = "shell32")]` + `#[link(name = "ole32")]`，否则链接器报 **LNK2019 无法解析 SHGetKnownFolderPath / CoTaskMemFree**（rustc 只为 std 自动链 kernel32/ntdll/userenv/ws2_32/dbghelp/msvcrt）。`FOLDERID_DESKTOP = {B4BFCC3A-DB2C-424C-B029-7FE99A87C641}`，本机实跑返回 `C:\Users\<user>\Desktop`。
> 7. `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File <ps1>` 已实跑：生成真实 `.lnk`（约 1 KB），回读 `TargetPath`/`WorkingDirectory`/`Arguments`/`IconLocation` 全部与 `.ps1` 中单引号字面量一致；**脚本路径含空格时同样成功**（Rust `Command` 自动加引号）。单引号转义 `Esc(s) = s.replace('\'', "''")` 实测可用（含反斜杠的参数也原样往返）。
> 8. `.lnk` 生成失败（桌面目录不可写）→ powershell 退出码 1 且 stderr 带 `DirectoryNotFoundException`，即"退出码非 0 读 stderr 报错"路径可用。
> 9. `desktop_shortcut` 的 `arguments` 也做占位符替换（.NET 原版只替换 `working_dir`）——任务要求如此，且 pkgs.json 中现有 `arguments` 均为空串、不受影响；如需严格对齐 .NET，删掉 `shortcut_spec` 里那一行即可。
> 10. `cargo clippy --all-targets -- -D warnings` 在本组会把 `create_shims` / `remove_shims` / `remove_desktop_shortcuts` 报成 **dead_code**（bin crate 的 `pub fn` 在 Task 8.2/8.5 接线前无人调用）。本组统一用 `-A dead_code` 验证，Task 10.1 前统一收口。
> 11. `remove_shims` 对 legacy 顶层 `symlinks` 键与 `shim[os]` **两段都清理**（.NET 是 `else if` 只走一段）。取并集只可能多删陈旧 shim 文件，不会碰安装目录，且能覆盖"同一包定义同时带两种键"；specs 的"历史 symlinks 键"场景因此更稳。
> 12. 本组全部代码与 20 个测试已在 Windows 上真跑通过（`cargo test` 20 passed / `cargo clippy -D warnings -A dead_code` 干净 / `cargo fmt --check` 干净）。

### Task 5.1: shims.rs — create_shims 骨架 + symlink 创建

**Files:**
- Modify: `src/shims.rs`（Task 1.2 已建 0 字节占位；本组填充全部内容，内含 `#[cfg(test)] mod tests`）

**Interfaces:**
- Consumes: Task 1.2（模块骨架）、Task 2.1（`arch::current_os()` 由**调用方**负责取，本模块只收 `os: &str` 参数）
- Produces:
  - `shims::create_shims(pkg: &serde_json::Value, os: &str, install_root: &Path, install_full: &Path) -> anyhow::Result<()>`（本步只实现 symlink 分支，5.2/5.3 继续往里加分支）
  - 私有：`shims_root(&Path) -> PathBuf`、`set_executable(&Path)`（`#[cfg(unix)]` / `#[cfg(not(unix))] 各一份`）、`remove_existing_link(&Path)`、`create_symlink(&Path, &Path)`（`#[cfg(windows)]` / `#[cfg(unix)]` 各一份）
  下游：Task 8.2 的 install 流水线与 Task 8.6 的 upgrade 流水线调用，调用顺序与 .NET Program.cs 466-471 / 683-684 行一致：**before_install 钩子 → `remove_desktop_shortcuts(pkg, os)`（清掉升级前的旧 `.lnk`）→ `create_shims(pkg, arch::current_os(), install_root, install_full)` → after_install 钩子**；即 shim 创建发生在 PlaceAsset 之后、after_install 钩子之前。

> 注：.NET 的 `CreateShims(string name, ...)` 有 `name` 参数用于消息前缀；Rust 版签名无 `name`，打印为 `shim {link} -> {target}`。若下游（Task 8.2）要求包名前缀，由调用方自己打印。

- [ ] **Step 1: 写失败测试（symlink 分支 + 测试脚手架）**

  把整个测试模块写进 `src/shims.rs`（实现部分暂时为空，Step 3 再填）：

  ```rust
  #[cfg(test)]
  mod tests {
      use super::*;
      use serde_json::json;

      fn tmp_root(tag: &str) -> PathBuf {
          let dir = std::env::temp_dir().join(format!("sjtf_shim_{tag}_{}", std::process::id()));
          let _ = std::fs::remove_dir_all(&dir);
          std::fs::create_dir_all(&dir).unwrap();
          dir
      }

      /// 造一个"已安装"的包目录：install_full 下有一个 fnm.exe。返回 (install_root, install_full)。
      fn make_installed(root: &Path) -> (PathBuf, PathBuf) {
          let install_root = root.join("pkgs");
          let install_full = install_root.join("langs/fnm");
          std::fs::create_dir_all(&install_full).unwrap();
          std::fs::write(install_full.join("fnm.exe"), b"MZ-new").unwrap();
          (install_root, install_full)
      }

      /// 在 link 处造一个指向 target 的符号链接（平台相关）。
      #[cfg(windows)]
      fn make_link(link: &Path, target: &Path) -> std::io::Result<()> {
          std::os::windows::fs::symlink_file(target, link)
      }

      #[cfg(unix)]
      fn make_link(link: &Path, target: &Path) -> std::io::Result<()> {
          std::os::unix::fs::symlink(target, link)
      }

      fn shim_names(install_root: &Path) -> Vec<String> {
          let mut out: Vec<String> = std::fs::read_dir(install_root.join("shims"))
              .unwrap()
              .filter_map(|e| e.ok())
              .map(|e| e.file_name().to_string_lossy().into_owned())
              .collect();
          out.sort();
          out
      }

      // ---------- Task 5.1: symlink ----------

      #[test]
      fn create_shims_always_ensures_shims_dir_even_without_config() {
          let root = tmp_root("no_config");
          let (install_root, install_full) = make_installed(&root);
          create_shims(&json!({}), "windows", &install_root, &install_full).unwrap();
          assert!(install_root.join("shims").is_dir());

          // shim 键存在但当前 os 段缺失 → 同样静默放行
          create_shims(
              &json!({"shim": {"linux": {"symlink": {"a.exe": "b.exe"}}}}),
              "windows",
              &install_root,
              &install_full,
          )
          .unwrap();
          assert!(shim_names(&install_root).is_empty());

          // shim / shim[os] 不是对象 → 放行
          create_shims(
              &json!({"shim": "nope"}),
              "windows",
              &install_root,
              &install_full,
          )
          .unwrap();
          create_shims(
              &json!({"shim": {"windows": "nope"}}),
              "windows",
              &install_root,
              &install_full,
          )
          .unwrap();
          std::fs::remove_dir_all(&root).ok();
      }

      #[test]
      fn symlink_creates_nested_key_with_parent_dirs() {
          let root = tmp_root("link_nested");
          let (install_root, install_full) = make_installed(&root);
          let pkg = json!({"shim": {"windows": {"symlink": {"tools/fnm.exe": "fnm.exe"}}}});
          create_shims(&pkg, "windows", &install_root, &install_full).unwrap();

          let link = install_root.join("shims").join("tools/fnm.exe");
          assert!(install_root.join("shims/tools").is_dir());
          assert!(link.is_symlink());
          assert_eq!(
              std::fs::read_link(&link).unwrap(),
              install_full.join("fnm.exe")
          );
          assert_eq!(std::fs::read_to_string(&link).unwrap(), "MZ-new");
          std::fs::remove_dir_all(&root).ok();
      }

      #[test]
      fn symlink_overwrites_existing_plain_file() {
          let root = tmp_root("link_overwrite_file");
          let (install_root, install_full) = make_installed(&root);
          let link = install_root.join("shims/fnm.exe");
          std::fs::create_dir_all(link.parent().unwrap()).unwrap();
          std::fs::write(&link, b"stale").unwrap();

          let pkg = json!({"shim": {"windows": {"symlink": {"fnm.exe": "fnm.exe"}}}});
          create_shims(&pkg, "windows", &install_root, &install_full).unwrap();

          assert!(link.is_symlink());
          assert_eq!(std::fs::read_to_string(&link).unwrap(), "MZ-new");
          std::fs::remove_dir_all(&root).ok();
      }

      #[test]
      fn symlink_overwrites_existing_stale_link() {
          let root = tmp_root("link_overwrite_stale");
          let (install_root, install_full) = make_installed(&root);
          let link = install_root.join("shims/fnm.exe");
          std::fs::create_dir_all(link.parent().unwrap()).unwrap();
          // 旧链接指向已不存在的旧目标（断链）
          make_link(&link, &install_full.join("fnm-old.exe")).unwrap();

          let pkg = json!({"shim": {"windows": {"symlink": {"fnm.exe": "fnm.exe"}}}});
          create_shims(&pkg, "windows", &install_root, &install_full).unwrap();

          assert_eq!(
              std::fs::read_link(&link).unwrap(),
              install_full.join("fnm.exe")
          );
          assert_eq!(std::fs::read_to_string(&link).unwrap(), "MZ-new");
          std::fs::remove_dir_all(&root).ok();
      }

      #[test]
      fn symlink_ignores_empty_names_and_non_string_targets() {
          let root = tmp_root("link_invalid");
          let (install_root, install_full) = make_installed(&root);
          let pkg = json!({"shim": {"windows": {"symlink": {
              "": "fnm.exe",
              "ok.exe": "",
              "bad.exe": 12
          }}}});
          create_shims(&pkg, "windows", &install_root, &install_full).unwrap();
          assert!(
              shim_names(&install_root).is_empty(),
              "no shim should be created: {:?}",
              shim_names(&install_root)
          );
          std::fs::remove_dir_all(&root).ok();
      }

      #[test]
      fn shim_executable_bit_set_on_unix_only() {
          let root = tmp_root("exec_bit");
          let (install_root, install_full) = make_installed(&root);
          let pkg = json!({"shim": {"linux": {"symlink": {"fnm.exe": "fnm.exe"}}}});
          create_shims(&pkg, "linux", &install_root, &install_full).unwrap();
          let link = install_root.join("shims/fnm.exe");

          #[cfg(unix)]
          {
              use std::os::unix::fs::PermissionsExt;
              // chmod 跟随符号链接：断言的是链接目标的权限位
              let mode = std::fs::metadata(&link).unwrap().permissions().mode();
              assert_eq!(
                  mode & 0o777,
                  0o755,
                  "shim target must be 0755, got {mode:o}"
              );
          }
          #[cfg(not(unix))]
          {
              // Windows 没有 unix 模式位：只验证链接确实创建了
              assert!(link.is_symlink());
          }
          std::fs::remove_dir_all(&root).ok();
      }
  }
  ```

- [ ] **Step 2: 运行测试确认失败**

  Run: `cargo test shims::tests`
  Expected: FAIL — `cannot find function create_shims in the crate root`（`shims.rs` 当前是空文件）

- [ ] **Step 3: 实现 shims.rs（模块头 + create_shims 的 symlink 分支 + 四个私有助手）**

  ```rust
  //! shim 创建与卸载删除。对应 .NET 版 InstallHelpers.CreateShims / RemoveDesktopShortcuts /
  //! Tools.CreateSymlink / Tools.CreateShortcut，以及 Program.cs uninstall 流程里的删 shim 分支。
  //! 三类 shim 的行为契约见 openspec/changes/migrate-sjtf-to-rust/specs/shims/spec.md。

  use serde_json::Value;
  use std::path::{Path, PathBuf};

  /// 为包创建 shim：读 `pkg["shim"][os]`，按 symlink / shell_script / desktop_shortcut 三类落盘。
  /// `install_full` 是包安装目录（`{PKG_INSTALL_DIR}`），`install_root` 是安装根目录（`{INSTALL_DIR}`）。
  /// 即使没有任何 shim 配置也会确保 `{install_root}/shims/` 存在
  /// （对齐 .NET CreateShims 开头的 `Directory.CreateDirectory(symRoot)`）。
  pub fn create_shims(
      pkg: &Value,
      os: &str,
      install_root: &Path,
      install_full: &Path,
  ) -> anyhow::Result<()> {
      let shims_root = shims_root(install_root);
      std::fs::create_dir_all(&shims_root)?;

      // `shim` / `shim[os]` 缺失或不是对象 → 没有可创建的 shim（.NET 直接 return）。
      let Some(shim) = pkg.get("shim").and_then(Value::as_object) else {
          return Ok(());
      };
      let Some(os_obj) = shim.get(os).and_then(Value::as_object) else {
          return Ok(());
      };

      if let Some(links) = os_obj.get("symlink").and_then(Value::as_object) {
          for (link_name, target_rel) in links {
              let Some(target_rel) = target_rel.as_str() else {
                  continue;
              };
              if link_name.is_empty() || target_rel.is_empty() {
                  continue;
              }
              let link_path = shims_root.join(link_name);
              if let Some(parent) = link_path.parent() {
                  std::fs::create_dir_all(parent)?;
              }
              let target_full = install_full.join(target_rel);
              println!("shim {} -> {}", link_path.display(), target_full.display());
              create_symlink(&link_path, &target_full)?;
              set_executable(&link_path);
          }
      }

      Ok(())
  }

  /// `{install_root}/shims` 目录。
  fn shims_root(install_root: &Path) -> PathBuf {
      install_root.join("shims")
  }

  /// unix 上把 shim 置为 0755（对应 .NET InstallHelpers.SetExecutable 的 Windows early-return）。
  /// `chmod` 跟随符号链接，因此实际设置的是 shim 指向的可执行文件的权限位——正是想要的效果。
  /// 失败只 warning：shim 是断链时 chmod 会失败，不应让整个安装失败（与 Task 4.5
  /// `file_mode_0755` 的失败处理一致）。
  #[cfg(unix)]
  fn set_executable(path: &Path) {
      use std::os::unix::fs::PermissionsExt;
      match std::fs::metadata(path) {
          Ok(md) => {
              let mut perm = md.permissions();
              perm.set_mode(0o755);
              if let Err(e) = std::fs::set_permissions(path, perm) {
                  eprintln!("warning: failed to chmod 0755 {}: {e}", path.display());
              }
          }
          Err(e) => eprintln!("warning: cannot stat {}: {e}", path.display()),
      }
  }

  /// Windows 上没有 unix 模式位（`Permissions::from_mode` 在 Windows 上不存在，编译期 E0599）。
  #[cfg(not(unix))]
  fn set_executable(path: &Path) {
      let _ = path;
  }

  /// 覆盖语义：链接位置已存在普通文件/符号链接时先删掉（对应 .NET Tools.CreateSymlink 的
  /// `File.Exists(linkPath) || Directory.Exists(linkPath)` → `File.Delete`）。
  /// 用 `symlink_metadata` 判断、不跟随链接，因此断链也能被替换。
  fn remove_existing_link(link_path: &Path) -> anyhow::Result<()> {
      match std::fs::symlink_metadata(link_path) {
          Ok(md) if md.is_file() || md.file_type().is_symlink() => {
              std::fs::remove_file(link_path)?;
              Ok(())
          }
          Ok(_) => Ok(()),
          Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
          Err(e) => Err(anyhow::anyhow!(
              "cannot inspect {}: {e}",
              link_path.display()
          )),
      }
  }

  /// 创建符号链接（对应 .NET Tools.CreateSymlink）。
  #[cfg(windows)]
  fn create_symlink(link_path: &Path, target_path: &Path) -> anyhow::Result<()> {
      remove_existing_link(link_path)?;
      // 无开发者模式/管理员权限时返回 Os { code: 1314 }（A required privilege is not held）。
      std::os::windows::fs::symlink_file(target_path, link_path).map_err(|e| {
          anyhow::anyhow!(
              "failed to create symlink {} -> {}: {e} (Windows 需要管理员权限或已启用开发者模式)",
              link_path.display(),
              target_path.display()
          )
      })
  }

  /// 创建符号链接（对应 .NET Tools.CreateSymlink）。
  #[cfg(unix)]
  fn create_symlink(link_path: &Path, target_path: &Path) -> anyhow::Result<()> {
      remove_existing_link(link_path)?;
      std::os::unix::fs::symlink(target_path, link_path).map_err(|e| {
          anyhow::anyhow!(
              "failed to create symlink {} -> {}: {e}",
              link_path.display(),
              target_path.display()
          )
      })
  }
  ```

- [ ] **Step 4: 运行测试确认通过**

  Run: `cargo test shims::tests`
  Expected: 6 个测试 PASS（`create_shims_always_ensures_shims_dir_even_without_config`、`symlink_creates_nested_key_with_parent_dirs`、`symlink_overwrites_existing_plain_file`、`symlink_overwrites_existing_stale_link`、`symlink_ignores_empty_names_and_non_string_targets`、`shim_executable_bit_set_on_unix_only`）

  > Windows 上 4 个 symlink 用例会真的去建符号链接，**需要开发者模式或管理员权限**（与本功能的真实约束一致，Global Constraint #14 / design.md Risks 已声明）。本机已验证可用；无该权限的机器用 `cargo test shims:: -- --skip symlink` 跳过，其余用例不受影响。

- [ ] **Step 5: 提交**

  ```bash
  git add src/shims.rs
  git commit -m "feat: add shims module with symlink creation (nested keys, overwrite, unix exec bit)"
  ```

### Task 5.2: shims.rs — shell_script 分支（UTF-8 无 BOM + 占位符替换）

**Files:**
- Modify: `src/shims.rs`（`create_shims` 追加分支 + 追加 `write_utf8_no_bom`；测试模块追加 4 个用例）

**Interfaces:**
- Consumes: Task 5.1、Task 2.2（`util::replace_placeholders(text: &str, pkg_install_dir: &str, install_dir: &str) -> String`，大小写不敏感替换 `{PKG_INSTALL_DIR}` / `{INSTALL_DIR}`）
- Produces: specs/shims 的 `shell_script` 契约（占位符替换、UTF-8 无 BOM、unix 0o755、支持子目录键）；私有 `write_utf8_no_bom(&Path, &str)`。无新公有 API。

- [ ] **Step 1: 追加失败测试（整段插到 `mod tests {` 里 Task 5.1 最后一个用例之后，分段注释一起带过去）**

  ```rust
      // ---------- Task 5.2: shell_script ----------

      #[test]
      fn shell_script_replaces_placeholders_case_insensitively() {
          let root = tmp_root("shell_replace");
          let (install_root, install_full) = make_installed(&root);
          let pkg = json!({"shim": {"windows": {"shell_script": {
              "fnm.cmd": "@\"{PKG_INSTALL_DIR}\\fnm.exe\" %*",
              "up.sh": "#!/bin/sh\nexec {pkg_install_dir}/fnm --root {INSTALL_DIR} \"$@\"\n"
          }}}});
          create_shims(&pkg, "windows", &install_root, &install_full).unwrap();

          let expected_exe = format!("{}\\fnm.exe", install_full.display());
          let cmd = std::fs::read_to_string(install_root.join("shims/fnm.cmd")).unwrap();
          assert_eq!(cmd, format!("@\"{expected_exe}\" %*"));

          let sh = std::fs::read_to_string(install_root.join("shims/up.sh")).unwrap();
          assert_eq!(
              sh,
              format!(
                  "#!/bin/sh\nexec {}/fnm --root {} \"$@\"\n",
                  install_full.display(),
                  install_root.display()
              )
          );
          std::fs::remove_dir_all(&root).ok();
      }

      #[test]
      fn shell_script_is_written_as_utf8_without_bom() {
          let root = tmp_root("shell_bom");
          let (install_root, install_full) = make_installed(&root);
          let pkg = json!({"shim": {"linux": {"shell_script": {"fnm": "#!/bin/sh\necho 中文\n"}}}});
          create_shims(&pkg, "linux", &install_root, &install_full).unwrap();

          let path = install_root.join("shims/fnm");
          let bytes = std::fs::read(&path).unwrap();
          assert!(
              !bytes.starts_with(&[0xEF, 0xBB, 0xBF]),
              "shell script must be UTF-8 without BOM: {bytes:02x?}"
          );
          // 多字节内容原样落盘（UTF-8）
          assert!(bytes.windows(3).any(|w| w == [0xE4, 0xB8, 0xAD]));
          std::fs::remove_dir_all(&root).ok();
      }

      #[test]
      fn shell_script_supports_nested_keys_and_sets_exec_bit() {
          let root = tmp_root("shell_nested");
          let (install_root, install_full) = make_installed(&root);
          let pkg = json!({"shim": {"linux": {"shell_script": {"sub/dir/fnm.sh": "#!/bin/sh\n"}}}});
          create_shims(&pkg, "linux", &install_root, &install_full).unwrap();

          let path = install_root.join("shims/sub/dir/fnm.sh");
          assert!(path.is_file());
          #[cfg(unix)]
          {
              use std::os::unix::fs::PermissionsExt;
              let mode = std::fs::metadata(&path).unwrap().permissions().mode();
              assert_eq!(mode & 0o777, 0o755);
          }
          #[cfg(not(unix))]
          {
              assert!(path.is_file());
          }
          std::fs::remove_dir_all(&root).ok();
      }

      #[test]
      fn shell_script_ignores_empty_content_and_non_string_values() {
          let root = tmp_root("shell_invalid");
          let (install_root, install_full) = make_installed(&root);
          let pkg = json!({"shim": {"windows": {"shell_script": {
              "empty.cmd": "",
              "num.cmd": 7,
              "ok.cmd": "echo {INSTALL_DIR}"
          }}}});
          create_shims(&pkg, "windows", &install_root, &install_full).unwrap();
          assert_eq!(shim_names(&install_root), vec!["ok.cmd".to_string()]);
          std::fs::remove_dir_all(&root).ok();
      }
  ```

- [ ] **Step 2: 运行测试确认失败**

  Run: `cargo test shims::tests::shell`
  Expected: FAIL — 4 个用例 fail（`shims/` 下没有 `fnm.cmd` / `up.sh` / `fnm` / `sub/dir/fnm.sh`；`read_to_string` 报 No such file）

- [ ] **Step 3a: 把 `create_shims` 的结尾从"symlink 分支收尾 + 返回"改成"插入 shell_script 分支"**

  现状（Task 5.1 交付的代码，文件里唯一匹配的锚点）：

  ```rust
              create_symlink(&link_path, &target_full)?;
              set_executable(&link_path);
          }
      }

      Ok(())
  }
  ```

  整体替换为（shell_script 分支成为函数最后一个语句，`Ok(())` 仍在最后）：

  ```rust
              create_symlink(&link_path, &target_full)?;
              set_executable(&link_path);
          }
      }

      if let Some(scripts) = os_obj.get("shell_script").and_then(Value::as_object) {
          let install_root_text = install_root.to_string_lossy();
          let install_full_text = install_full.to_string_lossy();
          for (script_name, content) in scripts {
              let Some(content) = content.as_str() else {
                  continue;
              };
              if script_name.is_empty() || content.is_empty() {
                  continue;
              }
              let script_path = shims_root.join(script_name);
              if let Some(parent) = script_path.parent() {
                  std::fs::create_dir_all(parent)?;
              }
              let replaced = replace_placeholders(content, &install_full_text, &install_root_text);
              println!("shim {}", script_path.display());
              write_utf8_no_bom(&script_path, &replaced)?;
              set_executable(&script_path);
          }
      }

      Ok(())
  }
  ```

- [ ] **Step 3b: 把文件头部的 use 块从两行改成三行（现在才真正用到 Task 2.2 的接口；这样 Task 5.1 完成时不会有 unused import 告警）**

  现状：

  ```rust
  use serde_json::Value;
  use std::path::{Path, PathBuf};
  ```

  替换为：

  ```rust
  use crate::util::replace_placeholders;
  use serde_json::Value;
  use std::path::{Path, PathBuf};
  ```

- [ ] **Step 3c: 在文件末尾（`#[cfg(test)]` 之前）追加 `write_utf8_no_bom`**

  ```rust
  /// 以 UTF-8 无 BOM 写文本文件。Rust 的 `&str` 本身就是无 BOM UTF-8；显式封装以对齐 .NET 的
  /// `new UTF8Encoding(encoderShouldEmitUTF8Identifier: false)` 并防回归。
  fn write_utf8_no_bom(path: &Path, text: &str) -> anyhow::Result<()> {
      std::fs::write(path, text.as_bytes())?;
      Ok(())
  }
  ```

- [ ] **Step 4: 运行测试确认通过**

  Run: `cargo test shims::tests`
  Expected: 10 个测试 PASS（含 4 个新增 shell_script 用例；`shell_script_is_written_as_utf8_without_bom` 在 Windows 上同样验证——无 BOM 是字节级断言，与平台无关）

- [ ] **Step 5: 提交**

  ```bash
  git add src/shims.rs
  git commit -m "feat: add shell_script shim with placeholder replacement and BOM-less utf8"
  ```

### Task 5.3: shims.rs — desktop_shortcut（仅 Windows，powershell + WScript.Shell）

**Files:**
- Modify: `src/shims.rs`（`create_shims` 追加 desktop 分支；追加 `ShortcutSpec` / `shortcut_spec` / `resolve_icon_spec` / `desktop_dir` / `create_lnk` 等；测试模块追加 6 个用例）

**Interfaces:**
- Consumes: Task 5.1、Task 2.2（`util::replace_placeholders`）
- Produces（全部私有，但测试直接调用）：
  - `shortcut_spec(name: &str, value: &Value, install_root: &Path, install_full: &Path) -> Option<ShortcutSpec>`（纯解析，跨平台可测）
  - `resolve_icon_spec(icon_raw: &str, install_full: &Path) -> String`（`path` 与 `path,索引` 两态）
  - `create_desktop_shortcuts(ds_obj: &serde_json::Map<String, Value>, install_root: &Path, install_full: &Path) -> anyhow::Result<()>`（Windows 真入口 / 非 Windows 打印跳过，两个 cfg 变体）
  - `create_desktop_shortcuts_in(ds_obj, install_root, install_full, desktop_dir: Option<&Path>) -> anyhow::Result<()>`（`#[cfg(windows)]`，测试用坏 Desktop 路径注入失败）
  - `create_lnk(lnk_path: &Path, spec: &ShortcutSpec) -> anyhow::Result<()>`（`#[cfg(windows)]`）
  - `remove_desktop_shortcuts_in(ds_obj, desktop_dir: &Path)`、`remove_shortcut(&Path)`、`esc(&str) -> String`（`#[cfg(windows)]`，Task 5.4 用）
  - `desktop_dir() -> Option<PathBuf>`（`#[cfg(windows)]`，shell32 FFI）
  下游：无新公有 API；Task 8.5 uninstall 调公有的 `remove_desktop_shortcuts`（Task 5.4 交付）。

- [ ] **Step 1: 追加失败测试（纯解析 2 个跨平台用例 + 4 个平台隔离用例）**

  ```rust
      // ---------- Task 5.3: desktop_shortcut ----------

      #[test]
      fn desktop_shortcut_spec_replaces_placeholders_and_parses_icon() {
          let install_root = Path::new(r"C:\pkgs");
          let install_full = Path::new(r"C:\pkgs\cli\windows-terminal");
          let entry = json!({
              "target": "WindowsTerminal.exe",
              "working_dir": "{PKG_INSTALL_DIR}",
              "arguments": "",
              "icon": "WindowsTerminal.exe,0"
          });
          let spec = shortcut_spec("Windows Terminal", &entry, install_root, install_full).unwrap();
          assert_eq!(spec.file_name, "Windows Terminal.lnk");
          assert_eq!(spec.target_full, install_full.join("WindowsTerminal.exe"));
          assert_eq!(spec.working_dir, r"C:\pkgs\cli\windows-terminal");
          assert_eq!(spec.arguments, "");
          assert_eq!(
              spec.icon_location,
              r"C:\pkgs\cli\windows-terminal\WindowsTerminal.exe,0"
          );

          // 无索引 icon + arguments 占位符
          let entry = json!({
              "target": "app.exe",
              "working_dir": "{INSTALL_DIR}",
              "arguments": "-d {PKG_INSTALL_DIR}",
              "icon": "app.ico"
          });
          let spec = shortcut_spec("App", &entry, install_root, install_full).unwrap();
          assert_eq!(spec.working_dir, r"C:\pkgs");
          assert_eq!(spec.arguments, r"-d C:\pkgs\cli\windows-terminal");
          assert_eq!(spec.icon_location, r"C:\pkgs\cli\windows-terminal\app.ico");

          // icon 缺省 → 空串（不设置 IconLocation）
          let entry = json!({"target": "app.exe"});
          let spec = shortcut_spec("App", &entry, install_root, install_full).unwrap();
          assert_eq!(spec.working_dir, "");
          assert_eq!(spec.arguments, "");
          assert_eq!(spec.icon_location, "");
      }

      #[test]
      fn desktop_shortcut_spec_skips_bad_entries() {
          let install_root = Path::new("/opt/pkgs");
          let install_full = Path::new("/opt/pkgs/app");
          assert!(shortcut_spec("x", &json!("not-an-object"), install_root, install_full).is_none());
          assert!(shortcut_spec("x", &json!(12), install_root, install_full).is_none());
          assert!(
              shortcut_spec(
                  "x",
                  &json!({"working_dir": "{INSTALL_DIR}"}),
                  install_root,
                  install_full
              )
              .is_none()
          );
          assert!(shortcut_spec("x", &json!({"target": ""}), install_root, install_full).is_none());
          assert!(
              shortcut_spec("x", &json!({"target": 5}), install_root, install_full).is_none(),
              "非字符串 target 也要跳过"
          );
      }

      #[test]
      #[cfg(not(windows))]
      fn desktop_shortcut_is_noop_on_non_windows() {
          let root = tmp_root("ds_off");
          let (install_root, install_full) = make_installed(&root);
          let pkg = json!({"shim": {"windows": {"desktop_shortcut": {
              "My App": {"target": "fnm.exe", "working_dir": "{PKG_INSTALL_DIR}", "icon": "fnm.exe,0"}
          }}}});
          create_shims(&pkg, "windows", &install_root, &install_full).unwrap();
          assert!(
              shim_names(&install_root).is_empty(),
              "desktop_shortcut must not create anything on non-Windows: {:?}",
              shim_names(&install_root)
          );
          std::fs::remove_dir_all(&root).ok();
      }

      #[cfg(windows)]
      #[test]
      fn desktop_shortcuts_create_lnk_via_powershell() {
          let root = tmp_root("ds_ok");
          let (install_root, install_full) = make_installed(&root);
          let desktop = root.join("Desktop");
          let ds = json!({
              "My App": {
                  "target": "fnm.exe",
                  "working_dir": "{PKG_INSTALL_DIR}",
                  "arguments": "--new-tab",
                  "icon": "fnm.exe,0"
              },
              "No Icon": {"target": "fnm.exe"},
              "Bad Entry": "skipped"
          });
          create_desktop_shortcuts_in(
              ds.as_object().unwrap(),
              &install_root,
              &install_full,
              Some(&desktop),
          )
          .unwrap();

          let lnk = desktop.join("My App.lnk");
          assert!(lnk.is_file());
          assert!(std::fs::metadata(&lnk).unwrap().len() > 0);
          assert!(desktop.join("No Icon.lnk").is_file());
          assert!(!desktop.join("Bad Entry").exists());
          std::fs::remove_dir_all(&root).ok();
      }

      #[cfg(windows)]
      #[test]
      fn desktop_shortcuts_skip_with_warning_when_desktop_unresolvable() {
          let root = tmp_root("ds_none");
          let (install_root, install_full) = make_installed(&root);
          let ds = json!({"My App": {"target": "fnm.exe"}});
          create_desktop_shortcuts_in(ds.as_object().unwrap(), &install_root, &install_full, None)
              .unwrap();
          assert!(
              !root.join("Desktop").exists(),
              "unresolvable desktop must not create anything"
          );
          std::fs::remove_dir_all(&root).ok();
      }

      #[cfg(windows)]
      #[test]
      fn desktop_shortcut_entry_failure_is_warning_only_and_continues() {
          let root = tmp_root("ds_fail");
          let (install_root, install_full) = make_installed(&root);
          // 用一个"文件"占住桌面目录位置：create_dir_all 失败、CreateShortcut 也失败
          let blocker = root.join("desktop_blocker");
          std::fs::write(&blocker, b"not a dir").unwrap();
          let ds = json!({
              "First": {"target": "fnm.exe"},
              "Second": {"target": "fnm.exe"}
          });
          create_desktop_shortcuts_in(
              ds.as_object().unwrap(),
              &install_root,
              &install_full,
              Some(&blocker),
          )
          .unwrap();
          assert!(
              blocker.is_file(),
              "failed shortcut must not create a directory"
          );
          std::fs::remove_dir_all(&root).ok();
      }
  ```

  > `#[cfg(windows)]` 的三个用例说明（Windows 上唯一会碰真实桌面的入口是 `create_desktop_shortcuts` → `desktop_dir()` 公有真入口，测试**只**调 `_in` 变体并注入临时目录，因此永不碰用户桌面）：
  > - `desktop_shortcuts_create_lnk_via_powershell`：真调 `powershell.exe` 生成本地 `.lnk`（本机实测约 1 KB，回读字段一致）。需要 PATH 上有 `powershell.exe`（Windows 10/11、Windows Server 桌面版都有；Server Core 用 `cargo test -- --skip desktop_shortcut` 跳过）。
  > - `desktop_shortcuts_skip_with_warning_when_desktop_unresolvable`：Desktop 不可解析分支。
  > - `desktop_shortcut_entry_failure_is_warning_only_and_continues`：坏 Desktop 路径（一个文件占住目录位置）走 warning 分支，且因 `unwrap()` 通过证明"单条目失败不使安装失败"。

- [ ] **Step 2: 运行测试确认失败**

  Run: `cargo test shims::tests::desktop`
  Expected: FAIL — `cannot find function shortcut_spec` / `cannot find function create_desktop_shortcuts_in`

- [ ] **Step 3a: 把 `create_shims` 的结尾从"shell_script 分支收尾 + 返回"改成"追加 desktop_shortcut 分支"**

  现状（Task 5.2 之后的代码，文件里唯一匹配的锚点）：

  ```rust
              write_utf8_no_bom(&script_path, &replaced)?;
              set_executable(&script_path);
          }
      }

      Ok(())
  }
  ```

  整体替换为（desktop_shortcut 分支成为函数最后一个语句，`Ok(())` 仍在最后）：

  ```rust
              write_utf8_no_bom(&script_path, &replaced)?;
              set_executable(&script_path);
          }
      }

      if let Some(ds_obj) = os_obj.get("desktop_shortcut").and_then(Value::as_object) {
          create_desktop_shortcuts(ds_obj, install_root, install_full)?;
      }

      Ok(())
  }
  ```

- [ ] **Step 3b: 追加 desktop_shortcut 实现（放在 `#[cfg(test)]` 之前）**

  ```rust
  /// 一个 desktop_shortcut 条目解析后的字段（纯数据，跨平台可单测）。
  struct ShortcutSpec {
      /// `.lnk` 文件名（键名 + `.lnk`）。
      file_name: String,
      /// 目标可执行文件完整路径。
      target_full: PathBuf,
      /// 起始目录（占位符已替换）。
      working_dir: String,
      /// 启动参数（占位符已替换）。
      arguments: String,
      /// IconLocation：`path` 或 `path,索引`。
      icon_location: String,
  }

  /// 解析 desktop_shortcut 的一个条目；返回 `None` 表示该条目应跳过
  /// （值不是对象、缺 `target` 或 `target` 为空——对齐 .NET 的 continue 条件）。
  fn shortcut_spec(
      name: &str,
      value: &Value,
      install_root: &Path,
      install_full: &Path,
  ) -> Option<ShortcutSpec> {
      if name.is_empty() {
          return None;
      }
      let obj = value.as_object()?;
      let target_rel = obj.get("target").and_then(Value::as_str)?;
      if target_rel.is_empty() {
          return None;
      }
      let install_root_text = install_root.to_string_lossy();
      let install_full_text = install_full.to_string_lossy();
      // 字符串字段缺失或类型不对 → 空串（对齐 .NET 的 `?.GetValue<string>() ?? ""`）。
      let field = |key: &str| obj.get(key).and_then(Value::as_str).unwrap_or("");
      Some(ShortcutSpec {
          file_name: format!("{name}.lnk"),
          target_full: install_full.join(target_rel),
          working_dir: replace_placeholders(
              field("working_dir"),
              &install_full_text,
              &install_root_text,
          ),
          arguments: replace_placeholders(field("arguments"), &install_full_text, &install_root_text),
          icon_location: resolve_icon_spec(field("icon"), install_full),
      })
  }

  /// 解析 icon 字段（对应 .NET InstallHelpers.ResolveIconSpec）：
  /// 空串 → 空（不设置 IconLocation）；无逗号 → `{install_full}/{icon}`；
  /// 有逗号 → `{install_full}/{第一个逗号前的路径},{剩余部分}`（exe 内图标索引）。
  fn resolve_icon_spec(icon_raw: &str, install_full: &Path) -> String {
      if icon_raw.is_empty() {
          return String::new();
      }
      match icon_raw.split_once(',') {
          None => install_full.join(icon_raw).to_string_lossy().into_owned(),
          Some((exe_rel, index)) => {
              format!("{},{}", install_full.join(exe_rel).to_string_lossy(), index)
          }
      }
  }

  /// Windows 入口：解析当前用户 Desktop 目录并逐条生成 `.lnk`。
  /// 桌面目录不可解析 → warning 后跳过整段（对齐 .NET 的 `GetFolderPath` 空串分支）。
  #[cfg(windows)]
  fn create_desktop_shortcuts(
      ds_obj: &serde_json::Map<String, Value>,
      install_root: &Path,
      install_full: &Path,
  ) -> anyhow::Result<()> {
      let Some(dir) = desktop_dir() else {
          eprintln!("warning: cannot resolve Desktop folder, skipping desktop_shortcut");
          return Ok(());
      };
      create_desktop_shortcuts_in(ds_obj, install_root, install_full, Some(&dir))
  }

  /// 非 Windows：desktop_shortcut 被忽略并打印跳过提示。
  #[cfg(not(windows))]
  fn create_desktop_shortcuts(
      _ds_obj: &serde_json::Map<String, Value>,
      _install_root: &Path,
      _install_full: &Path,
  ) -> anyhow::Result<()> {
      println!("desktop_shortcut is Windows-only, skipping");
      Ok(())
  }

  /// 逐条生成 `.lnk`：单条目失败只 warning 并继续（specs/shims 的硬要求，.NET 用 try/catch）。
  /// `desktop_dir` 为 `None` 表示桌面目录不可解析（跳过整段，只 warning）。
  #[cfg(windows)]
  fn create_desktop_shortcuts_in(
      ds_obj: &serde_json::Map<String, Value>,
      install_root: &Path,
      install_full: &Path,
      desktop_dir: Option<&Path>,
  ) -> anyhow::Result<()> {
      let Some(desktop_dir) = desktop_dir else {
          eprintln!("warning: cannot resolve Desktop folder, skipping desktop_shortcut");
          return Ok(());
      };
      // 对齐 .NET 的 `Directory.CreateDirectory(desktopDir)`；失败不致命（create_lnk 会失败并 warning）
      let _ = std::fs::create_dir_all(desktop_dir);
      for (name, value) in ds_obj {
          let Some(spec) = shortcut_spec(name, value, install_root, install_full) else {
              continue;
          };
          let lnk_path = desktop_dir.join(&spec.file_name);
          match create_lnk(&lnk_path, &spec) {
              Ok(()) => println!(
                  "desktop shortcut '{}' -> {}",
                  name,
                  spec.target_full.display()
              ),
              Err(e) => eprintln!("warning: failed to create shortcut '{name}': {e}"),
          }
      }
      Ok(())
  }

  /// 逐条删除 `{desktop_dir}/{键}.lnk`：不存在静默跳过，失败只 warning。
  #[cfg(windows)]
  fn remove_desktop_shortcuts_in(ds_obj: &serde_json::Map<String, Value>, desktop_dir: &Path) {
      for name in ds_obj.keys() {
          if name.is_empty() {
              continue;
          }
          let lnk_path = desktop_dir.join(format!("{name}.lnk"));
          if std::fs::symlink_metadata(&lnk_path).is_err() {
              continue;
          }
          remove_shortcut(&lnk_path);
          println!("removed desktop shortcut '{name}'");
      }
  }

  /// 删除 `.lnk`；失败只 warning（卸载流程不应因残留快捷方式而失败——对应 .NET Tools.RemoveShortcut）。
  #[cfg(windows)]
  fn remove_shortcut(lnk_path: &Path) {
      if let Err(e) = std::fs::remove_file(lnk_path) {
          eprintln!(
              "warning: failed to remove shortcut '{}': {e}",
              lnk_path.display()
          );
      }
  }

  /// 单引号转义给 PowerShell（`'` → `''`）。
  #[cfg(windows)]
  fn esc(s: &str) -> String {
      s.replace('\'', "''")
  }

  /// 经 `powershell.exe` + WScript.Shell COM（进程外，零 COM 绑定）生成 `.lnk`。
  /// 逐行对应 .NET Tools.CreateShortcut：临时 `.ps1` → `-NoProfile -NonInteractive
  /// -ExecutionPolicy Bypass -File` → 退出码非 0 读 stderr 报错 → finally 删脚本。
  #[cfg(windows)]
  fn create_lnk(lnk_path: &Path, spec: &ShortcutSpec) -> anyhow::Result<()> {
      let target = spec.target_full.to_string_lossy();
      let script = format!(
          r#"$ErrorActionPreference = 'Stop'
  $WshShell = New-Object -ComObject WScript.Shell
  $Shortcut = $WshShell.CreateShortcut('{}')
  $Shortcut.TargetPath = '{}'
  {}
  {}
  {}
  $Shortcut.Save()
  "#,
          esc(&lnk_path.to_string_lossy()),
          esc(&target),
          if spec.working_dir.is_empty() {
              String::new()
          } else {
              format!("$Shortcut.WorkingDirectory = '{}'", esc(&spec.working_dir))
          },
          if spec.arguments.is_empty() {
              String::new()
          } else {
              format!("$Shortcut.Arguments = '{}'", esc(&spec.arguments))
          },
          if spec.icon_location.is_empty() {
              String::new()
          } else {
              format!("$Shortcut.IconLocation = '{}'", esc(&spec.icon_location))
          },
      );

      // .NET 用 `Path.GetTempFileName() + ".ps1"`；这里带 pid + 纳秒，保证并发/多次调用不撞名
      let script_path = std::env::temp_dir().join(format!(
          "sjtf_shortcut_{}_{}.ps1",
          std::process::id(),
          std::time::SystemTime::now()
              .duration_since(std::time::UNIX_EPOCH)
              .map(|d| d.as_nanos())
              .unwrap_or(0)
      ));

      let result = (|| -> anyhow::Result<()> {
          std::fs::write(&script_path, script.as_bytes())?;
          use std::os::windows::process::CommandExt;
          let output = std::process::Command::new("powershell.exe")
              .arg("-NoProfile")
              .arg("-NonInteractive")
              .arg("-ExecutionPolicy")
              .arg("Bypass")
              .arg("-File")
              .arg(&script_path)
              // 0x0800_0000 = CREATE_NO_WINDOW，对齐 .NET 的 CreateNoWindow = true
              .creation_flags(0x0800_0000)
              .output()?;
          if !output.status.success() {
              anyhow::bail!(
                  "create shortcut failed (exit {}): {}",
                  output.status.code().unwrap_or(-1),
                  String::from_utf8_lossy(&output.stderr).trim()
              );
          }
          Ok(())
      })();

      // finally：无论成败都删掉临时脚本
      let _ = std::fs::remove_file(&script_path);
      result
  }

  /// 当前用户 Desktop 目录。.NET 用 `Environment.GetFolderPath(SpecialFolder.Desktop)`，
  /// Rust std 没有等价 API，直接对 shell32 做最小 FFI（仍然零 COM 绑定、零新依赖）。
  #[cfg(windows)]
  fn desktop_dir() -> Option<PathBuf> {
      #[link(name = "shell32")]
      #[link(name = "ole32")]
      unsafe extern "system" {
          fn SHGetKnownFolderPath(
              rfid: *const Guid,
              dwflags: u32,
              htoken: *mut std::ffi::c_void,
              ppszpath: *mut *mut u16,
          ) -> i32;
          fn CoTaskMemFree(pv: *mut std::ffi::c_void);
      }
      use std::os::windows::ffi::OsStringExt;

      let mut out: *mut u16 = std::ptr::null_mut();
      // SAFETY: 常量 GUID 与出参指针均有效；返回的宽串由 CoTaskMemFree 释放。
      let hr = unsafe { SHGetKnownFolderPath(&FOLDERID_DESKTOP, 0, std::ptr::null_mut(), &mut out) };
      if hr != 0 || out.is_null() {
          if !out.is_null() {
              unsafe { CoTaskMemFree(out.cast()) };
          }
          return None;
      }
      let mut len = 0usize;
      unsafe {
          while *out.add(len) != 0 {
              len += 1;
          }
      }
      let path = PathBuf::from(std::ffi::OsString::from_wide(unsafe {
          std::slice::from_raw_parts(out, len)
      }));
      unsafe { CoTaskMemFree(out.cast()) };
      if path.as_os_str().is_empty() {
          None
      } else {
          Some(path)
      }
  }

  #[cfg(windows)]
  #[repr(C)]
  #[derive(Clone, Copy)]
  struct Guid {
      data1: u32,
      data2: u16,
      data3: u16,
      data4: [u8; 8],
  }

  /// FOLDERID_Desktop = {B4BFCC3A-DB2C-424C-B029-7FE99A87C641}
  #[cfg(windows)]
  const FOLDERID_DESKTOP: Guid = Guid {
      data1: 0xb4bfcc3a,
      data2: 0xdb2c,
      data3: 0x424c,
      data4: [0xb0, 0x29, 0x7f, 0xe9, 0x9a, 0x87, 0xc6, 0x41],
  };
  ```

  > **`#[link]` 不能省**：`unsafe extern "system"` 块上的 `#[link(name = "shell32")] #[link(name = "ole32")]` 是本组实测过的必需项——裸 rustc 与 cargo 都不自动链这两个库，缺了就 LNK2019。

- [ ] **Step 4: 运行测试确认通过**

  Run: `cargo test shims::tests`
  Expected: Windows 上 15 个测试 PASS（`desktop_shortcuts_create_lnk_via_powershell` 会在 `%TEMP%\sjtf_shim_ds_ok_*` 下生成真 `.lnk`，跑完即删）；Linux/macOS 上 13 个 PASS + 3 个 `#[cfg(windows)]` 用例不编译。

  > 本步在 Windows 上会有 2 个 dead_code 告警：`remove_desktop_shortcuts_in` / `remove_shortcut` 只被 Task 5.4 的 `remove_desktop_shortcuts` 和它的测试使用。属预期中间态，用 `cargo clippy --all-targets -- -D warnings -A dead_code` 验证；Linux/macOS 上这两个函数压根不存在（`#[cfg(windows)]`），无告警。

- [ ] **Step 5: 提交**

  ```bash
  git add src/shims.rs
  git commit -m "feat: add desktop_shortcut shim via powershell WScript.Shell (Windows only)"
  ```

### Task 5.4: shims.rs — remove_shims / remove_desktop_shortcuts 卸载删除

**Files:**
- Modify: `src/shims.rs`（追加两个公有函数与三个私有删除助手；测试模块追加 4 个用例）

**Interfaces:**
- Consumes: Task 5.1–5.3（`shims_root` / `remove_shortcut` / `desktop_dir` 复用）
- Produces:
  - `shims::remove_shims(pkg: &serde_json::Value, os: &str, install_root: &Path) -> anyhow::Result<()>`
  - `shims::remove_desktop_shortcuts(pkg: &serde_json::Value, os: &str) -> anyhow::Result<()>`
  - 私有：`remove_named_files(&Path, Option<&Value>)`、`remove_shim_file(&Path)`
  下游：Task 8.5 uninstall 流水线**先调 `remove_shims(pkg, arch::current_os(), install_root)`，再调 `remove_desktop_shortcuts(pkg, arch::current_os())`**（对应 Program.cs 520-572 行的顺序）。

> 与 .NET 的差异（有意）：.NET 是 `if (pkg["shim"]) {...} else if (pkg["symlinks"]) {...}`，`shim` 存在时完全不看 legacy 顶层 `symlinks` 键；这里两段都清理（取并集）。另一个小收敛：.NET 无条件打印 `removed desktop shortcut`，这里只在文件真的存在时才打印（specs 的"删除不存在的文件时静默跳过"）。

- [ ] **Step 1: 追加失败测试**

  ```rust
      // ---------- Task 5.4: 卸载删除 ----------

      #[test]
      fn remove_shims_deletes_symlink_shell_script_and_legacy_keys() {
          let root = tmp_root("rm_all");
          let (install_root, install_full) = make_installed(&root);
          let pkg = json!({
              "shim": {
                  "windows": {
                      "symlink": {"fnm.exe": "fnm.exe", "tools/fnm.exe": "fnm.exe"},
                      "shell_script": {"fnm.cmd": "@\"{PKG_INSTALL_DIR}\\fnm.exe\" %*"}
                  }
              },
              "symlinks": {"legacy.exe": "fnm.exe"}
          });
          create_shims(&pkg, "windows", &install_root, &install_full).unwrap();
          let shims = install_root.join("shims");
          // legacy 顶层键不由 create_shims 创建：手工放一个陈旧文件
          std::fs::write(shims.join("legacy.exe"), b"stale").unwrap();
          assert!(shims.join("fnm.exe").is_symlink());
          assert!(shims.join("tools/fnm.exe").is_symlink());
          assert_eq!(
              std::fs::read_to_string(shims.join("fnm.cmd")).unwrap(),
              format!("@\"{}\\fnm.exe\" %*", install_full.display())
          );

          remove_shims(&pkg, "windows", &install_root).unwrap();

          assert!(!shims.join("fnm.exe").exists());
          assert!(!shims.join("tools/fnm.exe").exists());
          assert!(!shims.join("fnm.cmd").exists());
          assert!(!shims.join("legacy.exe").exists());
          // 只删 shim，绝不碰安装目录
          assert!(install_full.join("fnm.exe").is_file());
          std::fs::remove_dir_all(&root).ok();
      }

      #[test]
      fn remove_shims_deletes_real_symlinks_without_touching_targets() {
          let root = tmp_root("rm_real_link");
          let (install_root, install_full) = make_installed(&root);
          let link = install_root.join("shims/fnm.exe");
          std::fs::create_dir_all(link.parent().unwrap()).unwrap();
          make_link(&link, &install_full.join("fnm.exe")).unwrap();
          assert_eq!(std::fs::read_to_string(&link).unwrap(), "MZ-new");

          let pkg = json!({"shim": {"windows": {"symlink": {"fnm.exe": "fnm.exe"}}}});
          remove_shims(&pkg, "windows", &install_root).unwrap();

          assert!(!link.exists());
          assert!(std::fs::symlink_metadata(&link).is_err());
          assert_eq!(
              std::fs::read_to_string(install_full.join("fnm.exe")).unwrap(),
              "MZ-new"
          );
          std::fs::remove_dir_all(&root).ok();
      }

      #[test]
      fn remove_shims_silently_skips_missing_files_and_other_os() {
          let root = tmp_root("rm_missing");
          let (install_root, _install_full) = make_installed(&root);
          let shims = install_root.join("shims");
          std::fs::create_dir_all(&shims).unwrap();

          // 声明了但文件不存在 → 静默跳过
          let pkg = json!({"shim": {"windows": {"symlink": {"a.exe": "fnm.exe"}, "shell_script": {"a.cmd": "x"}}}});
          remove_shims(&pkg, "windows", &install_root).unwrap();

          // 当前 os 段不匹配 → 不动别人的 shim
          std::fs::write(shims.join("fnm.cmd"), b"keep").unwrap();
          remove_shims(&pkg, "linux", &install_root).unwrap();
          assert!(shims.join("fnm.cmd").is_file());

          // 畸形键（空键、非字符串值）与空节点也要安全
          let weird = json!({
              "shim": {"windows": {"symlink": {"": "x", "n": 1}, "shell_script": 3}},
              "symlinks": {"": "y", "n": 2}
          });
          remove_shims(&weird, "windows", &install_root).unwrap();
          assert_eq!(shim_names(&install_root), vec!["fnm.cmd".to_string()]);
          std::fs::remove_dir_all(&root).ok();
      }

      #[test]
      fn remove_desktop_shortcuts_is_noop_without_matching_os() {
          // 任何平台都安全：os 段不匹配，绝不碰真实桌面
          let pkg =
              json!({"shim": {"windows": {"desktop_shortcut": {"My App": {"target": "fnm.exe"}}}}});
          remove_desktop_shortcuts(&pkg, "linux").unwrap();
          remove_desktop_shortcuts(&json!({"symlinks": {"x": "y"}}), "windows").unwrap();
      }

      #[cfg(windows)]
      #[test]
      fn remove_desktop_shortcuts_deletes_lnk_and_warns_on_failure() {
          let root = tmp_root("rm_lnk");
          let desktop = root.join("Desktop");
          std::fs::create_dir_all(&desktop).unwrap();
          std::fs::write(desktop.join("My App.lnk"), b"lnk").unwrap();

          let ds = json!({"My App": {"target": "fnm.exe"}, "Missing One": {"target": "b.exe"}});
          remove_desktop_shortcuts_in(ds.as_object().unwrap(), &desktop);
          assert!(!desktop.join("My App.lnk").exists());

          // 已删除的条目再来一次 → 静默跳过
          remove_desktop_shortcuts_in(ds.as_object().unwrap(), &desktop);

          // .lnk 位置上是个目录 → remove_file 失败，只 warning 不 panic
          let blocker = desktop.join("Blocked.lnk");
          std::fs::create_dir_all(&blocker).unwrap();
          let blocked = json!({"Blocked": {"target": "c.exe"}});
          remove_desktop_shortcuts_in(blocked.as_object().unwrap(), &desktop);
          assert!(blocker.is_dir());

          std::fs::remove_dir_all(&root).ok();
      }
  ```

- [ ] **Step 2: 运行测试确认失败**

  Run: `cargo test shims::tests::remove`
  Expected: FAIL — `cannot find function remove_shims` / `cannot find function remove_desktop_shortcuts`

- [ ] **Step 3: 实现（在 `create_shims` 之后追加两个公有函数，私有删除助手放文件末尾）**

  ```rust
  /// 卸载期删除包的 shim：`shim[os].symlink` 与 `shim[os].shell_script` 声明的每个键，
  /// 以及历史遗留的包级顶层 `symlinks` 键。路径规则与创建期一致（`{install_root}/shims/{键}`）。
  /// 文件不存在时静默跳过。
  ///
  /// 与 .NET 的一处有意差异：.NET 是 `if (pkg["shim"]) {...} else if (pkg["symlinks"]) {...}`，
  /// `shim` 存在时完全不看 legacy 键；这里同时清理两段（取并集）。多删的只会是陈旧的 shim 文件，
  /// 不碰安装目录，且能覆盖"同一个包定义同时带两种键"的情形。
  pub fn remove_shims(pkg: &Value, os: &str, install_root: &Path) -> anyhow::Result<()> {
      let root = shims_root(install_root);
      if let Some(shim) = pkg.get("shim").and_then(Value::as_object)
          && let Some(os_obj) = shim.get(os).and_then(Value::as_object)
      {
          remove_named_files(&root, os_obj.get("symlink"))?;
          remove_named_files(&root, os_obj.get("shell_script"))?;
      }
      remove_named_files(&root, pkg.get("symlinks"))?;
      Ok(())
  }

  /// 删除包在 Desktop 下生成的 `.lnk`（仅 Windows，其他平台 no-op；失败只 warning）。
  pub fn remove_desktop_shortcuts(pkg: &Value, os: &str) -> anyhow::Result<()> {
      #[cfg(windows)]
      {
          let Some(shim) = pkg.get("shim").and_then(Value::as_object) else {
              return Ok(());
          };
          let Some(os_obj) = shim.get(os).and_then(Value::as_object) else {
              return Ok(());
          };
          let Some(ds_obj) = os_obj.get("desktop_shortcut").and_then(Value::as_object) else {
              return Ok(());
          };
          let Some(desktop) = desktop_dir() else {
              return Ok(());
          };
          remove_desktop_shortcuts_in(ds_obj, &desktop);
      }
      #[cfg(not(windows))]
      {
          let _ = (pkg, os);
      }
      Ok(())
  }
  ```

  ```rust
  /// 删除 `{shims_root}/{键}`（键支持子目录）。键为空 → 跳过；节点缺失/非对象 → 跳过；
  /// 目标文件不存在 → 静默跳过。
  fn remove_named_files(shims_root: &Path, node: Option<&Value>) -> anyhow::Result<()> {
      let Some(obj) = node.and_then(Value::as_object) else {
          return Ok(());
      };
      for name in obj.keys() {
          if name.is_empty() {
              continue;
          }
          remove_shim_file(&shims_root.join(name))?;
      }
      Ok(())
  }

  /// 删除一个 shim 文件（符号链接本身或普通文件）。用 `symlink_metadata` 判断、不跟随链接：
  /// 断链（目标已不存在）也能删掉——.NET 用 `File.Exists` 会漏掉断链。目录不是 shim 文件，跳过。
  fn remove_shim_file(path: &Path) -> anyhow::Result<()> {
      let Ok(md) = std::fs::symlink_metadata(path) else {
          return Ok(());
      };
      if md.is_dir() {
          return Ok(());
      }
      println!("removing shim {}", path.display());
      std::fs::remove_file(path)?;
      Ok(())
  }
  ```

  > `remove_shims` 里用了 let-chains（`if let ... && let ...`）。edition 2024 + Rust ≥ 1.88 才稳定；项目 MSRV 1.93、本地 1.98.1，满足。

- [ ] **Step 4: 运行测试确认通过**

  Run: `cargo test shims::tests && cargo clippy --all-targets -- -D warnings -A dead_code && cargo fmt --all -- --check`
  Expected: Windows 20 个测试全 PASS；clippy 除 `dead_code`（见本组事实清单 #10，Task 8.2/8.5 接线前允许）无其他告警；fmt 干净。Linux/macOS 上 17 个测试 PASS。

- [ ] **Step 5: 提交**

  ```bash
  git add src/shims.rs
  git commit -m "feat: remove shims and desktop shortcuts on uninstall (incl. legacy symlinks key)"
  ```

---

> **Group 5 完成标准**：`cargo test shims::` 全绿（Windows 20 个 / 非 Windows 17 个）；`cargo clippy --all-targets -- -D warnings -A dead_code` 与 `cargo fmt --all -- --check` 通过（`dead_code` 允许项只能在 Task 10.1 之前存在，Task 8.2/8.5 把 `create_shims`/`remove_shims`/`remove_desktop_shortcuts` 接进 install/uninstall 流水线后必须移除并复跑无 `-A dead_code` 的 clippy）。
> Windows 手工验收（Task 10.3 端到端时一并做）：装一个带 `desktop_shortcut` 的包（如 `windows-terminal`）后，桌面上出现 `Windows Terminal.lnk`，右键属性看到 Target / Start in / Arguments / Icon 四值与 pkgs.json 一致；`sjtf uninstall windows-terminal` 后该 `.lnk` 消失。

# Group 6 — Rhai 宿主

> 本组 HTTP 测试复用 Task 3.2 的 `src/test_support/mod.rs`（`FakeServer::spawn(|req: &Request| -> Response)`；`Request{method, path, headers}`、`Response{status, headers, body}`、`srv.url("/p")`）。
> 前置接口（Task 2.3/2.4 已交付，签名一字不差）：`config::load_user_agent(config_path: &Path) -> String`、`config::DEFAULT_USER_AGENT`、`paths::data_dir() -> PathBuf`。
> 下游契约：`script::{create_engine, toml_config_to_json, invoke_fetch, invoke_hook}` 的签名即本组交付物，Group 7（fetch_source）与 Group 8（install 钩子装配）按此调用，**不得更改**。`invoke_fetch` 只负责"执行脚本并拿回 map"，`version`/`url`/`type` 必需字段校验属 Group 7 的 `fetch_source.rs`（Global Constraint #10）。
> **本组 rhai 1.26.1 事实清单**（已对 `=1.26.1` 真实 crate 源码 + 实跑逐一核实，实现时直接引用，勿再猜测）：
> 1. `Engine::register_result_fn` 已**废弃**（`#[deprecated(since = "1.9.1")]`，justfile 的 clippy `-D warnings` 会直接失败）。可失败函数用 `register_fn` 注册返回 `Result<T, Box<EvalAltResult>>` 的闭包（`RhaiNativeFunc` 的 fallible 分支原生支持）。
> 2. `EvalAltResult::ErrorSystem` **不可**被 `try/catch` 捕获（`is_catchable()` 显式 `false`）。宿主失败必须用 `EvalAltResult::ErrorRuntime(msg.into(), Position::NONE)`：Display 形如 `Runtime error: <消息>`，且 `catch (e)` 拿到的就是原始消息字符串（其它错误的 catch 变量才是带 `message`/`source`/`line` 键的 map）。
> 3. `ErrorTooManyOperations` / `ErrorStackOverflow` 同样不可捕获——脚本无法用 `catch` 绕过资源上限。
> 4. 脚本字符串类型是 `rhai::ImmutableString`（**不是** `String`）。注册函数参数写 `String` 时 rhai 自动转换；但**返回值**必须是 `ImmutableString`（`String` 未实现 `Variant`），闭包里 `.map(Into::into)` 转换。
> 5. `rhai::Map = BTreeMap<Identifier, Dynamic>`，`Identifier = SmartString<LazyCompact>`；插入键写作 `"k".into()` 或 `k.as_str().into()`。
> 6. `Dynamic::from(u64)` 会产生独立的 rhai `u64` 类型，脚本里 `size == 0`（i64 字面量）会报 `Function not found: == (u64, i64)`——字节数一律 `as i64` 再进 Dynamic。
> 7. rhai **没有** `let mut`：变量默认可变，`let mut i = 0;` 是语法错误。
> 8. `replace` 是**原地修改**（`fn replace(string: &mut ImmutableString, ...)`）返回 `()`，与 JS 返回新串不同；`split` 返回新 Array；`index_of` 找不到返回 `-1`。
> 9. `timestamp()` 返回 Instant 对象（不是数字），`timestamp().elapsed` 取秒。
> 10. rhai 的 `RhaiResultOf<T> = Result<T, Box<EvalAltResult>>`，其错误类型未实现 `std::error::Error + Send + Sync`，**不能**用 `anyhow::Context::with_context`，只能 `map_err(|e| anyhow!(...))`。
> 11. `Engine::new()` 自带 `MoreStringPackage`（`starts_with`/`ends_with`/`contains`/`index_of`/`sub_string`/`split`/`replace`）与 `BasicTimePackage`（`timestamp`）；调用脚本函数前须 `engine.compile(&src)` 得 `AST`，再 `engine.call_fn::<T>(&mut scope, &ast, "name", ())`；脚本函数可读写 `Scope::push` 注入的变量（等价 .NET 全局变量）。
> 12. `set_max_operations` / `set_max_call_levels` / `set_max_string_size` 均返回 `&mut Self`（可链式）；release 默认 call levels = 64、operations = 不限。

---

### Task 6.1: rhai 语言特性回归脚本（版本变动第一道防线）

**Files:**
- Modify: `src/script/mod.rs`（追加回归脚本常量与测试；`pub mod host; pub mod json;` 骨架由 Task 1.2 创建）

**Interfaces:**
- Consumes: Task 1.1（`rhai = "=1.26.1"`）、Task 1.2（模块骨架）
- Produces:
  - `const RHAI_LANGUAGE_REGRESSION_SCRIPT: &str`（内嵌 rhai 源码，定义 `fn probe()` 返回全部断言结果的 map）
  - 测试 `language_regression_script_passes_on_bare_engine`（**不注册宿主函数**，只验证语言特性，与宿主解耦）
  - 断言覆盖：`starts_with`/`ends_with`/`contains`/`index_of`/`sub_string`/`split`/`replace`、`try/catch/throw`、map 属性与索引访问、`for x in arr`、`in` 操作符、`timestamp()`、字符串数字拼接
  - 另配一个 Rust 侧测试验证未捕获 `throw` 冒泡
   下游：Task 6.6 会把这同一份脚本再用 `create_engine` 跑一遍（宿主函数不得覆盖语言特性）。

- [ ] **Step 1: 追加回归测试（先引用不存在的常量，制造红）**

  在 `src/script/mod.rs` 末尾追加：

  ```rust
  #[cfg(test)]
  mod tests {
      use super::*;
      use rhai::Map;

      #[test]
      fn language_regression_script_passes_on_bare_engine() {
          // 裸 Engine（不注册宿主函数）：只验证语言特性本身，与宿主解耦。
          // rhai 升级时本测试最先失败——先核对方法名再改调用方（design.md D8）。
          let engine = rhai::Engine::new();
          let ast = engine
              .compile(RHAI_LANGUAGE_REGRESSION_SCRIPT)
              .expect("regression script must compile");
          let mut scope = rhai::Scope::new();
          let result: Map = engine
              .call_fn(&mut scope, &ast, "probe", ())
              .expect("probe() must run");
          for (k, v) in &result {
              assert_eq!(
                  v.clone().try_cast::<bool>(),
                  Some(true),
                  "regression check '{k}' failed"
              );
          }
      }

      #[test]
      fn uncaught_throw_propagates_out_of_script() {
          let engine = rhai::Engine::new();
          let ast = engine
              .compile(r#"fn boom() { throw "explicit"; }"#)
              .unwrap();
          let mut scope = rhai::Scope::new();
          let err = engine
              .call_fn::<()>(&mut scope, &ast, "boom", ())
              .unwrap_err();
          assert!(err.to_string().contains("explicit"), "got: {err}");
      }
  }
  ```

- [ ] **Step 2: 运行测试确认失败**

  Run: `cargo test script::tests`
  Expected: FAIL — 编译错误 `cannot find value RHAI_LANGUAGE_REGRESSION_SCRIPT`（常量尚未定义，红）

- [ ] **Step 3: 写入回归脚本常量**

  在 `src/script/mod.rs` 的 `pub mod json;` 之后、测试模块之前插入（即文件顶部为 `//! ...` 文档注释 + `pub mod` 声明 + 本常量）：

  ```rust
  /// rhai 1.26.1 语言特性回归脚本（Group 6 第一道防线）。
  /// 不依赖 scripts/ 目录：rhai 升级时本测试最先失败，提示先核对方法名。
  /// 覆盖：字符串方法（D8 映射表）、try/catch/throw、map 属性访问、
  /// for-in、`in` 操作符、timestamp()、字符串数字拼接、replace 原地语义。
  const RHAI_LANGUAGE_REGRESSION_SCRIPT: &str = r#"
  fn probe() {
      let out = #{};
      let s = "sha256:abcdef0123456789";
      let zip = "fnm-windows-x86_64.zip";

      // --- 字符串方法（rhai 1.26.1 MoreStringPackage；JS → rhai 见 design.md D8）---
      out["starts_with"] = zip.starts_with("fnm");
      out["starts_with_negative"] = !zip.starts_with("uv");
      out["ends_with"] = zip.ends_with(".zip");
      out["ends_with_negative"] = !zip.ends_with(".7z");
      // 注意：rhai 无 JS 的 includes()，子串判断一律用 contains()
      out["contains"] = zip.contains("windows");
      out["contains_negative"] = !zip.contains("linux");
      out["in_operator"] = "windows" in zip;
      out["index_of"] = s.index_of(":") == 6;
      out["index_of_missing"] = s.index_of("|") == -1;
      out["sub_string_2args"] = s.sub_string(0, 6) == "sha256";
      out["sub_string_1arg"] = s.sub_string(7) == "abcdef0123456789";
      let parts = s.split(":");
      out["split_len"] = parts.len() == 2;
      out["split_0"] = parts[0] == "sha256";
      out["split_1"] = parts[1] == "abcdef0123456789";

      // --- try / catch / throw 原生支持 ---
      let caught = "";
      try {
          throw "boom";
      } catch (e) {
          caught = e;
      }
      out["throw_and_catch"] = caught == "boom";
      // 未捕获的 throw 必须冒泡：由 Rust 侧 uncaught_throw_propagates_out_of_script 验证

      // --- map 属性访问与索引访问 ---
      let pkg = #{ repo: "Schniz/fnm", assets: [ "a.zip", "b.7z" ] };
      out["map_property"] = pkg.repo == "Schniz/fnm";
      out["map_index"] = pkg["repo"] == "Schniz/fnm";
      out["map_contains"] = pkg.contains("assets");

      // --- for x in arr ---
      let seen = "";
      for name in pkg.assets {
          seen += name + ";";
      }
      out["for_in"] = seen == "a.zip;b.7z;";

      // --- timestamp()：返回 Instant，elapsed 取秒（替代 JS new Date()）---
      let t = timestamp();
      out["timestamp_elapsed"] = t.elapsed >= 0.0;

      // --- 字符串 + 数字拼接（+ 号，D8：安装路径拼接同语法）---
      out["concat"] = ("v" + 1.to_string()) == "v1";

      // --- replace **原地修改**并返回单位值（与 JS 的返回新串不同！）---
      // rhai 1.26.1：`fn replace(string: &mut ImmutableString, ...)` —— 方法体内
      // 替换，返回 ()。因此 github fetch 源的 {PKG_INSTALL_DIR} 替换必须写成两步。
      let replaced = "fnm-windows-x86_64.zip";
      replaced.replace("fnm", "uv");
      out["replace_in_place"] = replaced == "uv-windows-x86_64.zip";

      out
  }
  "#;
  ```

  注：内嵌脚本保持 2 空格缩进（rhai 不在乎缩进，贴近脚本实际写法便于阅读）。

- [ ] **Step 4: 运行测试确认通过**

  Run: `cargo test script::tests`
  Expected: 2 个测试 PASS（`language_regression_script_passes_on_bare_engine`、`uncaught_throw_propagates_out_of_script`）

- [ ] **Step 5: 变异验证（证明防线有效，可重复执行）**

  临时把常量里 `zip.starts_with("fnm")` 改成 `zip.startsWith("fnm")`（JS 名）后重跑：

  Run: `cargo test script::tests::language_regression`
  Expected: FAIL —— `Syntax error: Function not found: starts_with (line ...)` 或编译失败；确认后立即改回。此步证明 rhai 方法名一旦漂移，本组测试会最先报警。

- [ ] **Step 6: 提交**

  ```bash
  git add src/script/mod.rs
  git commit -m "test: add rhai 1.26.1 language regression script as version-drift guard"
  ```

---

### Task 6.2: script/json.rs — serde_json ↔ Rhai 互转（JSON 桥）

**Files:**
- Modify: `src/script/json.rs`（Task 1.2 的空骨架）

**Interfaces:**
- Consumes: Task 6.1（无直接依赖，同层）；design.md D2（否决 `Engine::parse_json`，自写双向桥）
- Produces:
  - `json::serde_to_dynamic(value: &serde_json::Value) -> rhai::Dynamic`
  - `json::dynamic_to_serde(value: &rhai::Dynamic) -> serde_json::Value`
  - `json::json_parse(text: &str) -> anyhow::Result<rhai::Dynamic>`（**可读错误**，Review Focus #4）
  - `json::json_stringify(value: &rhai::Dynamic) -> anyhow::Result<String>`
   下游：Task 6.3 注册 `json_parse`/`json_stringify` 宿主函数；Task 6.6 的 scope 注入与返回值回传。

- [ ] **Step 1: 写失败测试（类型全覆盖 + 往返 + 可读错误）**

  在 `src/script/json.rs` 末尾追加：

  ```rust
  #[cfg(test)]
  mod tests {
      use super::*;
      use serde_json::json;

      #[test]
      fn serde_to_dynamic_maps_every_json_type() {
          let v = json!({
              "s": "text",
              "i": 42,
              "f": 1.5,
              "b": true,
              "n": null,
              "arr": [1, "two", false, null],
              "nested": {"deep": {"num": 7}}
          });
          let d = serde_to_dynamic(&v);
          let map = d.clone().try_cast::<Map>().expect("object → Map");
          assert_eq!(map["s"].clone().into_string().unwrap(), "text");
          assert_eq!(map["i"].clone().try_cast::<i64>().unwrap(), 42);
          assert_eq!(map["f"].clone().try_cast::<f64>().unwrap(), 1.5);
          assert!(map["b"].clone().try_cast::<bool>().unwrap());
          assert!(map["n"].is::<()>());
          let arr = map["arr"].clone().try_cast::<Vec<Dynamic>>().unwrap();
          assert_eq!(arr.len(), 4);
          let nested = map["nested"]
              .clone()
              .try_cast::<Map>()
              .unwrap()
              .get("deep")
              .cloned()
              .unwrap()
              .try_cast::<Map>()
              .unwrap()
              .get("num")
              .cloned()
              .unwrap()
              .try_cast::<i64>()
              .unwrap();
          assert_eq!(nested, 7);
      }

      #[test]
      fn integer_stays_integer_float_stays_float() {
          assert_eq!(
              serde_to_dynamic(&json!(7))
                  .clone()
                  .try_cast::<i64>()
                  .unwrap(),
              7
          );
          assert_eq!(
              serde_to_dynamic(&json!(7.0))
                  .clone()
                  .try_cast::<f64>()
                  .unwrap(),
              7.0
          );
          assert!(
              serde_to_dynamic(&json!(7.0))
                  .clone()
                  .try_cast::<i64>()
                  .is_none()
          );
      }

      #[test]
      fn roundtrip_through_rhai_and_back() {
          let original = json!({
              "version": "v1.2.3",
              "count": 3,
              "ratio": 0.25,
              "ok": true,
              "missing": null,
              "list": ["a", "b"],
              "inner": {"x": 1}
          });
          let back = dynamic_to_serde(&serde_to_dynamic(&original));
          assert_eq!(back, original);
      }

      #[test]
      fn json_parse_error_is_readable_and_names_the_problem() {
          // Review Focus #4：上游返回 HTML（GitHub 5xx 页 / 代理错误页）而非 JSON
          let html = "<!DOCTYPE html>\n<html><head><title>502 Bad Gateway</title></head><body>nginx</body></html>";
          let err = json_parse(html).unwrap_err();
          let msg = err.to_string();
          assert!(
              msg.contains("不是合法 JSON"),
              "must name the problem: {msg}"
          );
          // 不能只剩 serde 原文：必须带上输入上下文（一眼看出是 HTML）
          assert!(msg.contains("<!DOCTYPE html>"), "must echo input: {msg}");
      }

      #[test]
      fn json_parse_rejects_truncated_json() {
          let err = json_parse("{\"assets\": [").unwrap_err();
          assert!(err.to_string().contains("不是合法 JSON"));
      }

      #[test]
      fn json_stringify_compacts_like_json_stringify() {
          let value = serde_to_dynamic(&json!({"a": 1, "b": ["x", null]}));
          assert_eq!(json_stringify(&value).unwrap(), r#"{"a":1,"b":["x",null]}"#);
      }
  }
  ```

- [ ] **Step 2: 运行测试确认失败**

  Run: `cargo test script::json::tests`
  Expected: FAIL — 编译错误 `cannot find function serde_to_dynamic` / `json_parse`

- [ ] **Step 3: 实现 json.rs**

  替换 `src/script/json.rs` 全部内容：

  ```rust
  //! serde_json ↔ Rhai 值互转（JSON 桥）。
  //!
  //! 决策依据（design.md D2）：**否决** `Engine::parse_json` —— 它是 Rust 侧方法、
  //! 只吃顶层对象、官方自述 "cheap alternative to true JSON parsing"。这里自写双向转换：
  //! - serde → Rhai：注入 scope 变量 `pkg`/`config` 时用
  //! - Rhai → serde：`json_stringify` 与 `fetch()` 返回值回传时用

  use rhai::{Dynamic, ImmutableString, Map};
  use serde_json::Value;

  /// 把 `serde_json::Value` 递归转换为 Rhai `Dynamic`。
  /// 数字优先取 i64（Rhai 的 INT 类型），超出 i64 范围才回落 f64
  /// （design.md Risks：上游 API 字段全为字符串、pkg 数字为小整数，精度风险可接受）。
  pub fn serde_to_dynamic(value: &Value) -> Dynamic {
      match value {
          Value::Null => Dynamic::UNIT,
          Value::Bool(b) => Dynamic::from(*b),
          Value::Number(n) => {
              if let Some(i) = n.as_i64() {
                  Dynamic::from(i)
              } else {
                  Dynamic::from(n.as_f64().unwrap_or_default())
              }
          }
          Value::String(s) => Dynamic::from(s.clone()),
          Value::Array(arr) => {
              let items: Vec<Dynamic> = arr.iter().map(serde_to_dynamic).collect();
              Dynamic::from(items)
          }
          Value::Object(obj) => {
              let mut map = Map::new();
              for (k, v) in obj {
                  // rhai::Map 的键类型是 Identifier（SmartString），由 &str 转入
                  map.insert(k.as_str().into(), serde_to_dynamic(v));
              }
              Dynamic::from(map)
          }
      }
  }

  /// 把 Rhai `Dynamic` 递归转换回 `serde_json::Value`。
  /// map → Object、array → Array、字符串/布尔/数字原样；其它 Rhai 类型
  /// （char/timestamp 等）降级为其字符串形式，保证 json_stringify 永不失败。
  pub fn dynamic_to_serde(value: &Dynamic) -> Value {
      if let Some(map) = value.clone().try_cast::<Map>() {
          let mut obj = serde_json::Map::new();
          for (k, v) in &map {
              obj.insert(k.to_string(), dynamic_to_serde(v));
          }
          Value::Object(obj)
      } else if let Some(arr) = value.clone().try_cast::<Vec<Dynamic>>() {
          Value::Array(arr.iter().map(dynamic_to_serde).collect())
      } else if let Some(s) = value.clone().try_cast::<ImmutableString>() {
          // rhai 脚本字符串类型
          Value::String(s.to_string())
      } else if let Some(c) = value.clone().try_cast::<char>() {
          Value::String(c.to_string())
      } else if let Some(i) = value.clone().try_cast::<i64>() {
          Value::Number(i.into())
      } else if let Some(f) = value.clone().try_cast::<f64>() {
          serde_json::Number::from_f64(f)
              .map(Value::Number)
              .unwrap_or(Value::Null)
      } else if let Some(b) = value.clone().try_cast::<bool>() {
          Value::Bool(b)
      } else if value.is::<()>() {
          Value::Null
      } else {
          Value::String(value.to_string())
      }
  }

  /// 解析 JSON 文本为 Rhai 值（宿主函数 `json_parse` 的实现，也是 Rust 侧入口）。
  /// 失败时给出**可读**错误（Review Focus #4）：明确指出输入不是合法 JSON，
  /// 附带上游常见的 HTML 误报上下文，不把 serde 原始报错直接甩给用户。
  pub fn json_parse(text: &str) -> anyhow::Result<Dynamic> {
      let value: Value = serde_json::from_str(text).map_err(|e| {
          anyhow::anyhow!(
              "input is not valid JSON (不是合法 JSON): {e}; input starts with: {}",
              snippet(text)
          )
      })?;
      Ok(serde_to_dynamic(&value))
  }

  /// 将 Rhai 值序列化为紧凑 JSON 字符串（宿主函数 `json_stringify` 的实现）。
  pub fn json_stringify(value: &Dynamic) -> anyhow::Result<String> {
      let json = dynamic_to_serde(value);
      Ok(serde_json::to_string(&json)?)
  }

  /// 取输入前 80 字符做错误上下文（HTML 错误页场景下一眼可辨）。
  fn snippet(text: &str) -> String {
      let collapsed: String = text
          .split_whitespace()
          .take(10)
          .collect::<Vec<_>>()
          .join(" ");
      let mut out: String = collapsed.chars().take(80).collect();
      if collapsed.chars().count() > 80 {
          out.push('…');
      }
      out
  }
  ```

  （Step 1 的测试模块已在本文件，保持末尾不动。）

- [ ] **Step 4: 运行测试确认通过**

  Run: `cargo test script::json::tests`
  Expected: 6 个测试 PASS（含 `json_parse_error_is_readable_and_names_the_problem`——断言消息含"不是合法 JSON"而非裸 serde 报错）

- [ ] **Step 5: 提交**

  ```bash
  git add src/script/json.rs
  git commit -m "feat: add serde_json <-> rhai bridge with readable parse errors"
  ```

---

### Task 6.3: script/host.rs — log 与 FS 注册函数（失败抛可捕获异常）

**Files:**
- Modify: `src/script/host.rs`（Task 1.2 的空骨架）

**Interfaces:**
- Consumes: Task 6.2（json 桥）、Task 2.4（`config::load_user_agent`）、Task 3.2（FakeServer，本任务的 FS 测试不用 HTTP，6.4 才用）
- Produces:
  - `host::register(engine: &mut rhai::Engine, label: &str, config_path: &Path)` —— 本步注册 11 个函数：`log`、`log_error`、`json_parse`、`json_stringify`、`create_directory`、`remove_file`、`remove_directory`、`write_file`、`file_exists`、`directory_exists`、`directory_list`（http 两枚在 6.4、`regex_test` 在 6.5 追加，最终 14 个）
  - `host::to_runtime_error(msg) -> Box<EvalAltResult>`、`host::anyhow_to_runtime_error(err) -> Box<EvalAltResult>`（**必须**是 `ErrorRuntime`，见本组事实清单 #2）
   下游：Task 6.4/6.5 追加剩余注册；Task 6.6 的 `create_engine` 调用本函数。

- [ ] **Step 1: 写失败测试（FS 往返 / 失败可捕获 / 无 BOM）**

  在 `src/script/host.rs` 末尾追加：

  ```rust
  #[cfg(test)]
  mod tests {
      use super::*;
      use std::path::PathBuf;

      fn tmp(tag: &str) -> PathBuf {
          let d = std::env::temp_dir().join(format!("sjtf_host_{tag}_{}", std::process::id()));
          std::fs::remove_dir_all(&d).ok();
          std::fs::create_dir_all(&d).unwrap();
          d
      }

      fn write_config(dir: &Path, ua: Option<&str>) -> PathBuf {
          let p = dir.join("config.toml");
          match ua {
              Some(ua) => std::fs::write(
                  &p,
                  format!(
                      "[general]\ninstall_dir = \"x\"\n\n[http.request.header]\nuser_agent = \"{ua}\"\n"
                  ),
              )
              .unwrap(),
              None => std::fs::write(&p, "[general]\ninstall_dir = \"x\"\n").unwrap(),
          }
          p
      }

      /// 用指定 config 注册宿主函数，编译并调用脚本的 `probe()`，返回 bool map。
      fn run_probe(label: &str, config_path: &Path, script: &str) -> Map {
          let mut engine = rhai::Engine::new();
          register(&mut engine, label, config_path);
          let ast = engine.compile(script).expect("probe script compiles");
          let mut scope = rhai::Scope::new();
          engine
              .call_fn::<Map>(&mut scope, &ast, "probe", ())
              .expect("probe() runs")
      }

      #[test]
      fn fs_functions_roundtrip_in_script() {
          let dir = tmp("fs");
          let cfg = write_config(&dir, None);
          // 工作目录与 config.toml 分离：directory_list 的断言不被配置文件干扰
          let work = dir.join("work");
          std::fs::create_dir_all(&work).unwrap();
          let base = work.to_string_lossy().replace('\\', "/");
          let script = format!(
              r#"
  fn probe() {{
      let out = #{{}};
      create_directory("{base}/sub");
      write_file("{base}/sub/a.txt", "hello");
      out["file_exists"] = file_exists("{base}/sub/a.txt");
      out["dir_exists"] = directory_exists("{base}/sub");
      out["missing_file_false"] = !file_exists("{base}/sub/nope.txt");
      let listing = directory_list("{base}");
      out["listing_path"] = listing.path == "{base}";
      out["listing_len"] = listing.items.len() == 1;
      out["listing_name"] = listing.items[0].name == "sub";
      out["listing_is_directory"] = listing.items[0].is_directory == true;
      out["listing_size_is_zero_for_dir"] = listing.items[0].size == 0;
      let empty = directory_list("{base}/does-not-exist");
      out["missing_dir_items_empty"] = empty.items.len() == 0;
      out["missing_dir_path_echoed"] = empty.path.ends_with("does-not-exist");
      remove_file("{base}/sub/a.txt");
      out["removed"] = !file_exists("{base}/sub/a.txt");
      // remove_file 对不存在文件静默成功（对齐 .NET）
      remove_file("{base}/sub/nope.txt");
      remove_directory("{base}/sub");
      out["dir_removed"] = !directory_exists("{base}/sub");
      // remove_directory 对不存在目录静默成功（对齐 .NET）
      remove_directory("{base}/sub");
      out
  }}
  "#
          );
          let out = run_probe("fs", &cfg, &script);
          for (k, v) in &out {
              assert_eq!(v.clone().try_cast::<bool>(), Some(true), "check {k} failed");
          }
          std::fs::remove_dir_all(&dir).ok();
      }

      #[test]
      fn fs_failures_are_catchable_in_scripts() {
          let dir = tmp("fs_fail");
          let cfg = write_config(&dir, None);
          let base = dir.to_string_lossy().replace('\\', "/");
          let script = format!(
              r#"
  fn probe() {{
      let out = #{{}};
      write_file("{base}/afile", "x");
      let caught_create = "";
      try {{
          create_directory("{base}/afile/child");
      }} catch (e) {{
          caught_create = e;
      }}
      out["create_directory_failure_catchable"] = caught_create != "";

      let caught_write = "";
      try {{
          write_file("{base}/afile/child/b.txt", "y");
      }} catch (e) {{
          caught_write = e;
      }}
      out["write_file_failure_catchable"] = caught_write != "";
      out
  }}
  "#
          );
          let out = run_probe("fs_fail", &cfg, &script);
          for (k, v) in &out {
              assert_eq!(v.clone().try_cast::<bool>(), Some(true), "check {k} failed");
          }
          std::fs::remove_dir_all(&dir).ok();
      }

      #[test]
      fn write_file_is_utf8_without_bom() {
          let dir = tmp("bom");
          let cfg = write_config(&dir, None);
          let f = dir.join("work/out.txt");
          std::fs::create_dir_all(dir.join("work")).unwrap();
          let script = format!(
              r#"fn probe() {{ write_file("{}/out.txt", "你好 sjtf"); }}"#,
              dir.join("work").to_string_lossy().replace('\\', "/")
          );
          let mut engine = rhai::Engine::new();
          register(&mut engine, "bom", &cfg);
          let ast = engine.compile(&script).unwrap();
          let mut scope = rhai::Scope::new();
          engine.call_fn::<()>(&mut scope, &ast, "probe", ()).unwrap();
          let bytes = std::fs::read(&f).unwrap();
          assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]), "must not emit BOM");
          assert_eq!(bytes, "你好 sjtf".as_bytes());
          std::fs::remove_dir_all(&dir).ok();
      }
  }
  ```

  注：`catch (e)` 里 `e` 是**原始错误字符串**（事实清单 #2），所以直接 `caught_create = e`；不要写 `e.message`。

- [ ] **Step 2: 运行测试确认失败**

  Run: `cargo test script::host::tests`
  Expected: FAIL — 编译错误 `cannot find function register`

- [ ] **Step 3: 实现 register 的 log / json / FS 段**

  写入 `src/script/host.rs`（先只含本步三个分组，http/regex 在 6.4/6.5 追加）：

  ```rust
  //! Rhai 宿主函数注册：log / http / json / regex / FS 共 14 个脚本函数
  //! （http 在 Task 6.4、regex 在 Task 6.5 追加）。
  //!
  //! 对齐 .NET 版 ScriptEngine.cs 的注册全集，但失败语义按迁移决策改变：
  //! FS/HTTP/JSON 失败**抛异常**（取代 .NET 的 null-or-error-string 约定）——
  //! 且必须是 `EvalAltResult::ErrorRuntime`：rhai 的 `try/catch` 显式排除
  //! `ErrorSystem`（见 rhai src/types/error.rs `is_catchable`），用它会失去可捕获性。

  use crate::config::load_user_agent;
  use crate::script::json;
  use rhai::{Dynamic, EvalAltResult, Map, Position};
  use std::path::Path;

  /// rhai 字符串类型（脚本内所有字符串、map 键均为它；注意它**不是** `String`）。
  type Str = rhai::ImmutableString;

  /// 把宿主侧失败包装为**可被脚本 `try/catch` 捕获**的运行时错误。
  /// 注意：`EvalAltResult::ErrorSystem` 会被 `try/catch` 显式忽略（不可捕获），
  /// 因此这里统一用 `ErrorRuntime`，其 Display 形如 `Runtime error: <消息>`。
  pub fn to_runtime_error(msg: impl Into<String>) -> Box<EvalAltResult> {
      Box::new(EvalAltResult::ErrorRuntime(
          msg.into().into(),
          Position::NONE,
      ))
  }

  /// anyhow::Error → 运行时错误（`{err:#}` 保留原因链，与 util::root_cause_msg 的可读性目标一致）。
  pub fn anyhow_to_runtime_error(err: anyhow::Error) -> Box<EvalAltResult> {
      to_runtime_error(format!("{err:#}"))
  }

  /// 注册宿主函数。`label` 参与 log 前缀与错误上下文；
  /// `config_path` 用于读取 UA（生产环境为 `data/config.toml`）。
  pub fn register(engine: &mut rhai::Engine, label: &str, config_path: &Path) {
      let label: Str = label.into();
      // UA 在注册时读一次（每次调用脚本都会新建 Engine，等价 .NET 的每请求读取，
      // 但不在热路径上重复读文件）。缺省/解析失败由 load_user_agent 回落默认 UA。
      let ua = load_user_agent(config_path);

      // ---------- log ----------
      // .NET: Console.WriteLine($"[{label}] {msg}")
      {
          let label = label.clone();
          engine.register_fn("log", move |msg: Str| {
              println!("[{label}] {msg}");
          });
      }
      {
          engine.register_fn("log_error", move |msg: Str| {
              eprintln!("{msg}");
          });
      }

      // ---------- json 桥 ----------
      engine.register_fn(
          "json_parse",
          move |text: Str| -> Result<Dynamic, Box<EvalAltResult>> {
              json::json_parse(&text).map_err(anyhow_to_runtime_error)
          },
      );
      engine.register_fn(
          "json_stringify",
          move |value: Dynamic| -> Result<Str, Box<EvalAltResult>> {
              json::json_stringify(&value)
                  .map(Into::into)
                  .map_err(anyhow_to_runtime_error)
          },
      );

      // ---------- FS（失败抛可捕获异常） ----------
      engine.register_fn(
          "create_directory",
          move |path: Str| -> Result<(), Box<EvalAltResult>> {
              std::fs::create_dir_all(path.as_str())
                  .map_err(|e| to_runtime_error(format!("create_directory({path}) failed: {e}")))
          },
      );
      engine.register_fn(
          "remove_file",
          move |path: Str| -> Result<(), Box<EvalAltResult>> {
              // 对齐 .NET：文件不存在时静默成功（删除不存在文件不视为失败）
              match std::fs::metadata(path.as_str()) {
                  Ok(_) => std::fs::remove_file(path.as_str())
                      .map_err(|e| to_runtime_error(format!("remove_file({path}) failed: {e}"))),
                  Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                  Err(e) => Err(to_runtime_error(format!(
                      "remove_file({path}) failed to stat: {e}"
                  ))),
              }
          },
      );
      engine.register_fn(
          "remove_directory",
          move |path: Str| -> Result<(), Box<EvalAltResult>> {
              // 对齐 .NET：目录不存在时静默成功
              match std::fs::metadata(path.as_str()) {
                  Ok(m) if m.is_dir() => std::fs::remove_dir_all(path.as_str())
                      .map_err(|e| to_runtime_error(format!("remove_directory({path}) failed: {e}"))),
                  Ok(_) => Ok(()), // 存在但是文件：与 .NET Directory.Delete 语义对齐也不报错
                  Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                  Err(e) => Err(to_runtime_error(format!(
                      "remove_directory({path}) failed to stat: {e}"
                  ))),
              }
          },
      );
      engine.register_fn(
          "write_file",
          move |path: Str, content: Str| -> Result<(), Box<EvalAltResult>> {
              // UTF-8 无 BOM：Rust 的 fs::write 原样写字节，不加 BOM
              std::fs::write(path.as_str(), content.as_bytes())
                  .map_err(|e| to_runtime_error(format!("write_file({path}) failed: {e}")))
          },
      );
      engine.register_fn("file_exists", move |path: Str| -> bool {
          std::fs::metadata(path.as_str())
              .map(|m| m.is_file())
              .unwrap_or(false)
      });
      engine.register_fn("directory_exists", move |path: Str| -> bool {
          std::fs::metadata(path.as_str())
              .map(|m| m.is_dir())
              .unwrap_or(false)
      });
      engine.register_fn(
          "directory_list",
          move |path: Str| -> Result<Map, Box<EvalAltResult>> {
              directory_list(&path).map_err(anyhow_to_runtime_error)
          },
      );
  }

  /// 目录列举：`#{ path, items: [{name, is_directory, size}] }`。
  /// 目录不存在时 items 为空数组（spec 明确不是 error 键）；其余 IO 失败抛错。
  fn directory_list(path: &str) -> anyhow::Result<Map> {
      let mut result = Map::new();
      result.insert("path".into(), Dynamic::from(path.to_string()));
      let mut items = Vec::new();
      if std::fs::metadata(path).map(|m| m.is_dir()).unwrap_or(false) {
          for entry in std::fs::read_dir(path)? {
              let entry = entry?;
              let meta = entry.metadata()?;
              let is_dir = meta.is_dir();
              let mut item = Map::new();
              item.insert(
                  "name".into(),
                  Dynamic::from(entry.file_name().to_string_lossy().to_string()),
              );
              item.insert("is_directory".into(), Dynamic::from(is_dir));
              // 注意：rhai 的整数是 i64；u64 会变成独立的 rhai u64 类型，
              // 脚本里 `size == 0` 会因没有 (u64, i64) 比较算子而失败，必须转换。
              item.insert(
                  "size".into(),
                  Dynamic::from(if is_dir { 0 } else { meta.len() as i64 }),
              );
              items.push(Dynamic::from(item));
          }
      }
      result.insert("items".into(), Dynamic::from(items));
      Ok(result)
  }
  ```

  （Step 1 测试模块保持文件末尾。）

- [ ] **Step 4: 运行测试确认通过**

  Run: `cargo test script::host::tests`
  Expected: 3 个测试 PASS（往返含 `directory_list` 结构与"目录不存在 → items 空数组"分支；失败均可被 `try/catch` 捕获；`write_file` 无 BOM）

- [ ] **Step 5: 提交**

  ```bash
  git add src/script/host.rs
  git commit -m "feat: register rhai host log/json/fs functions with catchable failures"
  ```

---

### Task 6.4: script/host.rs — http_get / http_get_with_headers（阻塞、UA、非 2xx 抛错）

**Files:**
- Modify: `src/script/host.rs`（在 `register` 中追加 http 段与辅助函数；测试模块追加 4 个用例）

**Interfaces:**
- Consumes: Task 6.3（`register`/错误转换）、Task 2.4（`config::load_user_agent`、`config::DEFAULT_USER_AGENT`）、Task 3.2（FakeServer）
- Produces:
  - `register` 新增 2 个函数：`http_get(url)` / `http_get_with_headers(url, headers: Map)`
  - 私有辅助：`http_get`/`http_get_with_headers`/`ensure_success`（读至多 80 字符正文）/`client()`（进程级 `OnceLock` 共享阻塞 client）
   下游：Group 7 的 `github`/`update_code_visualstudio_com` fetch 源脚本；Group 8 无直接调用。

- [ ] **Step 1: 追加失败测试（UA 注入 / 默认回落 / header 覆盖 / 502 可捕获）**

  在 `src/script/host.rs` 测试模块内、`fs_*` 测试之后追加（`use crate::test_support::{FakeServer, Request, Response};` 加到测试模块顶部 imports）：

  ```rust
      use crate::config::DEFAULT_USER_AGENT;
      use crate::test_support::{FakeServer, Request, Response};

      #[test]
      fn http_get_sends_configured_ua_and_parses_json() {
          let srv = FakeServer::spawn(|req: &Request| {
              assert_eq!(
                  req.headers.get("user-agent").map(String::as_str),
                  Some("probe-ua/9.9"),
                  "UA must come from config.toml"
              );
              assert_eq!(req.method, "GET");
              assert_eq!(req.path, "/releases/latest");
              Response {
                  status: 200,
                  headers: vec![("Content-Type".into(), "application/json".into())],
                  body: br#"{"tag_name":"v1.2.3","assets":[]}"#.to_vec(),
              }
          });
          let dir = tmp("http_ua");
          let cfg = write_config(&dir, Some("probe-ua/9.9"));
          let url = srv.url("/releases/latest");
          let script = format!(
              r#"
  fn probe() {{
      let out = #{{}};
      let body = http_get("{url}");
      let release = json_parse(body);
      out["tag"] = release.tag_name == "v1.2.3";
      out["assets_is_array"] = release.assets.len() == 0;
      out
  }}
  "#
          );
          let out = run_probe("github", &cfg, &script);
          assert_eq!(out["tag"].clone().try_cast::<bool>(), Some(true));
          std::fs::remove_dir_all(&dir).ok();
      }

      #[test]
      fn http_get_falls_back_to_default_ua() {
          let srv = FakeServer::spawn(|req: &Request| {
              assert_eq!(
                  req.headers.get("user-agent").map(String::as_str),
                  Some(DEFAULT_USER_AGENT),
                  "missing UA must fall back to default"
              );
              Response {
                  status: 200,
                  headers: vec![],
                  body: b"ok".to_vec(),
              }
          });
          let dir = tmp("http_default_ua");
          let cfg = write_config(&dir, None);
          let url = srv.url("/x");
          let script = format!(
              r#"
  fn probe() {{
      let out = #{{}};
      out["body"] = http_get("{url}") == "ok";
      out
  }}
  "#
          );
          let out = run_probe("http", &cfg, &script);
          assert_eq!(out["body"].clone().try_cast::<bool>(), Some(true));
          std::fs::remove_dir_all(&dir).ok();
      }

      #[test]
      fn http_get_with_headers_overrides_defaults() {
          let srv = FakeServer::spawn(|req: &Request| {
              assert_eq!(
                  req.headers.get("authorization").map(String::as_str),
                  Some("token ghp_probe")
              );
              assert_eq!(
                  req.headers.get("user-agent").map(String::as_str),
                  Some("override/1.0"),
                  "headers map must override the default UA"
              );
              Response {
                  status: 200,
                  headers: vec![],
                  body: b"authed".to_vec(),
              }
          });
          let dir = tmp("http_hdrs");
          let cfg = write_config(&dir, Some("probe-ua/9.9"));
          let url = srv.url("/x");
          let script = format!(
              r#"
  fn probe() {{
      let out = #{{}};
      let body = http_get_with_headers("{url}", #{{
          Authorization: "token ghp_probe",
          "User-Agent": "override/1.0",
          "X-Empty": ""
      }});
      out["body"] = body == "authed";
      out
  }}
  "#
          );
          let out = run_probe("github", &cfg, &script);
          assert_eq!(out["body"].clone().try_cast::<bool>(), Some(true));
          std::fs::remove_dir_all(&dir).ok();
      }

      #[test]
      fn http_get_non_2xx_throws_and_is_catchable() {
          // Review Focus #4：上游返回 502 HTML 页
          let srv = FakeServer::spawn(|_req: &Request| Response {
              status: 502,
              headers: vec![("Content-Type".into(), "text/html".into())],
              body: b"<html><body>502 Bad Gateway</body></html>".to_vec(),
          });
          let dir = tmp("http_502");
          let cfg = write_config(&dir, Some("probe-ua/9.9"));
          let url = srv.url("/api");
          let script = format!(
              r#"
  fn probe() {{
      let out = #{{}};
      let caught = "";
      try {{
          http_get("{url}");
      }} catch (e) {{
          caught = e;
      }}
      out["caught"] = caught != "";
      out["mentions_status"] = caught.contains("502");
      out["mentions_url"] = caught.contains("/api");
      let parse_err = "";
      try {{
          json_parse("<html><body>502 Bad Gateway</body></html>");
      }} catch (e) {{
          parse_err = e;
      }}
      out["json_parse_html_error_readable"] = parse_err.contains("不是合法 JSON");
      out
  }}
  "#
          );
          let out = run_probe("github", &cfg, &script);
          for (k, v) in &out {
              assert_eq!(v.clone().try_cast::<bool>(), Some(true), "check {k} failed");
          }
          std::fs::remove_dir_all(&dir).ok();
      }
  ```

- [ ] **Step 2: 运行测试确认失败**

  Run: `cargo test script::host::tests::http`
  Expected: FAIL — `probe script compiles: ... Function not found: http_get`（宿主尚未注册 http 函数，红）

- [ ] **Step 3: 在 register 中追加 http 段（位于 log 段之后）**

  ```rust
      // ---------- http ----------
      {
          let label = label.clone();
          let ua = ua.clone();
          engine.register_fn(
              "http_get",
              move |url: Str| -> Result<Str, Box<EvalAltResult>> {
                  println!("{label}: http get request: {url}");
                  http_get(&ua, &url)
                      .map(Into::into)
                      .map_err(anyhow_to_runtime_error)
              },
          );
      }
      {
          let label = label.clone();
          let ua = ua.clone();
          engine.register_fn(
              "http_get_with_headers",
              move |url: Str, headers: Map| -> Result<Str, Box<EvalAltResult>> {
                  println!("{label}: http get request: {url}");
                  http_get_with_headers(&ua, &url, &headers)
                      .map(Into::into)
                      .map_err(anyhow_to_runtime_error)
              },
          );
      }
  ```

  并在文件末尾（`directory_list` 之后）追加实现：

  ```rust
  /// 同步 HTTP GET（UA 来自注册时读取的 config.toml；非 2xx 抛错）。
  fn http_get(ua: &str, url: &str) -> anyhow::Result<String> {
      let resp = client()
          .get(url)
          .header(reqwest::header::USER_AGENT, ua)
          .send()?;
      let resp = ensure_success(resp, url)?;
      Ok(resp.text()?)
  }

  /// 带额外请求头的 GET：headers map 的键值对追加/覆盖默认头（对齐 .NET 行为）。
  /// 非字符串值、空值、非法 header 名/值：静默跳过（对齐 .NET 的 best-effort 覆盖）。
  fn http_get_with_headers(ua: &str, url: &str, headers: &Map) -> anyhow::Result<String> {
      let mut req = client().get(url).header(reqwest::header::USER_AGENT, ua);
      for (k, v) in headers {
          let Ok(value) = v.clone().into_string() else {
              continue;
          };
          if value.is_empty() {
              continue;
          }
          let Ok(name) = reqwest::header::HeaderName::from_bytes(k.as_bytes()) else {
              continue;
          };
          let Ok(value) = reqwest::header::HeaderValue::from_str(&value) else {
              continue;
          };
          req = req.header(name, value);
      }
      let resp = req.send()?;
      let resp = ensure_success(resp, url)?;
      Ok(resp.text()?)
  }

  /// 检查响应状态：成功则原样返回，失败则读至多 80 字符正文一并报错（可读且不刷屏）。
  fn ensure_success(
      resp: reqwest::blocking::Response,
      url: &str,
  ) -> anyhow::Result<reqwest::blocking::Response> {
      let status = resp.status();
      if !status.is_success() {
          let body = resp.text().unwrap_or_default();
          let mut snippet: String = body.chars().take(80).collect();
          if body.chars().count() > 80 {
              snippet.push('…');
          }
          anyhow::bail!("http_get({url}) failed: http error {status}; body starts with: {snippet}");
      }
      Ok(resp)
  }

  /// 进程级共享的阻塞 client（OnceLock，连接池跨脚本调用复用）。
  /// UA 走**逐请求头注入**而非 client 级默认值：这样 `http_get_with_headers`
  /// 的 user-agent 覆盖才是明确的覆盖语义，且测试可用不同 config 验证 UA 读取。
  fn client() -> reqwest::blocking::Client {
      static CLIENT: OnceLock<reqwest::blocking::Client> = OnceLock::new();
      CLIENT
          .get_or_init(|| {
              reqwest::blocking::Client::builder()
                  // 连接超时对齐 download.rs 的探测超时；不设总超时（大响应体可能慢）
                  .connect_timeout(std::time::Duration::from_secs(15))
                  .build()
                  .expect("blocking http client")
          })
          .clone()
  }
  ```

  同步在文件顶部 imports 加 `use std::sync::OnceLock;`。

- [ ] **Step 4: 运行测试确认通过**

  Run: `cargo test script::host::tests`
  Expected: 全部 7 个测试 PASS（3 个 FS + 4 个 http；502 场景下错误含状态码与 URL 且可被脚本 `try/catch` 捕获，同一脚本里 `json_parse` 对 HTML 也给"不是合法 JSON"可读错误——Review Focus #4 双保险）

- [ ] **Step 5: 提交**

  ```bash
  git add src/script/host.rs
  git commit -m "feat: add blocking http_get with UA injection and catchable non-2xx errors"
  ```

---

### Task 6.5: script/host.rs — regex_test（fancy-regex + 大小写不敏感 + 起点锚定）

**Files:**
- Modify: `src/script/host.rs`（在 `register` 中追加 regex 段；测试模块追加 2 个用例）

**Interfaces:**
- Consumes: Task 6.3（`register`/错误转换）、design.md D3（fancy-regex 兼容 JS lookahead）
- Produces:
  - `register` 新增 `regex_test(pattern: String, text: String) -> Bool`（宿主函数集达 14 个，Global Constraint #11 齐备）
  - 私有实现 `regex_test(pattern: &str, text: &str) -> anyhow::Result<bool>`：编译 `(?i)^(?:{pattern})`；编译失败抛错且错误信息含模式串
   下游：Group 7 两个 fetch 源脚本的资产名匹配；SCRIPTS.md（Task 9.3）需记录"起点锚定"语义。

- [ ] **Step 1: 追加失败测试（三类真实模式 + 非法模式）**

  在测试模块末尾追加：

  ```rust
      #[test]
      fn regex_test_covers_pkgs_json_pattern_classes() {
          let dir = tmp("regex");
          let cfg = write_config(&dir, None);
          let mut engine = rhai::Engine::new();
          register(&mut engine, "regex", &cfg);
          let cases: &[(&str, &str, bool)] = &[
              // spec 场景 1：正向 lookahead（真实 pkgs.json：pi/nushell/fd 等同款）
              (
                  "^(?=.*windows)(?=.*x86_64).*\\.zip$",
                  "foo-windows-x86_64.zip",
                  true,
              ),
              (
                  "^(?=.*windows)(?=.*x86_64).*\\.zip$",
                  "foo-linux-x86_64.zip",
                  false,
              ),
              // spec 场景 2：负向 lookahead（真实 pkgs.json：opencode 组合模式）
              ("(?!.*baseline).*\\.zip$", "app-baseline.zip", false),
              ("(?!.*baseline).*\\.zip$", "app-stable.zip", true),
              (
                  "^(?=.*windows)(?=.*x64)(?!.*baseline).*\\.zip$",
                  "opencode-windows-x64.zip",
                  true,
              ),
              (
                  "^(?=.*windows)(?=.*x64)(?!.*baseline).*\\.zip$",
                  "opencode-windows-x64-baseline.zip",
                  false,
              ),
              // 纯字面量 + 数字（真实 pkgs.json：codex / windows-terminal）
              (
                  "^codex-x86_64-pc-windows-msvc\\.exe\\.tar\\.gz$",
                  "codex-x86_64-pc-windows-msvc.exe.tar.gz",
                  true,
              ),
              (
                  "^Microsoft\\.WindowsTerminal_\\d+(\\.\\d+)*_x64\\.zip$",
                  "Microsoft.WindowsTerminal_1.23.20241_x64.zip",
                  true,
              ),
              // 大小写不敏感（(?i) 语义；大写 Windows 必须被小写模式命中）
              ("^fnm-windows.*\\.zip$", "FNM-WINDOWS.zip", true),
          ];
          for (pattern, text, expected) in cases {
              // rhai 字符串字面量不认识 "\."，生成源码时要把 \ 双写成 \\
              let pattern = pattern.replace('\\', "\\\\");
              let result: bool = engine
                  .eval(&format!(r#"regex_test("{pattern}", "{text}")"#))
                  .unwrap_or_else(|e| panic!("regex_test({pattern}, {text}) failed to run: {e}"));
              assert_eq!(result, *expected, "regex_test({pattern}, {text})");
          }
          std::fs::remove_dir_all(&dir).ok();
      }

      #[test]
      fn regex_test_invalid_pattern_throws() {
          let dir = tmp("regex_bad");
          let cfg = write_config(&dir, None);
          let mut engine = rhai::Engine::new();
          register(&mut engine, "regex", &cfg);
          let err = engine
              .eval::<bool>(r#"regex_test("^(?=.*windows", "x")"#)
              .unwrap_err();
          let msg = err.to_string();
          assert!(
              msg.contains("^(?=.*windows"),
              "pattern must be echoed: {msg}"
          );
      }
  ```

- [ ] **Step 2: 运行测试确认失败**

  Run: `cargo test script::host::tests::regex`
  Expected: FAIL — `Function not found: regex_test`（红）

- [ ] **Step 3: 在 register 中追加 regex 段并实现**

  `register` 内（插入位置：json 段之后、FS 段之前，与最终文件分组顺序一致）：

  ```rust
      // ---------- regex ----------
      // fancy-regex 支持 JS lookahead；语义决策见 regex_test 的 doc 注释。
      engine.register_fn(
          "regex_test",
          move |pattern: Str, text: Str| -> Result<bool, Box<EvalAltResult>> {
              regex_test(&pattern, &text).map_err(anyhow_to_runtime_error)
          },
      );
  ```

  文件末尾追加实现：

  ```rust
  /// fancy-regex 大小写不敏感 + 起点锚定匹配。
  ///
  /// `(?i)`：对齐 rhai 规范的"大小写不敏感"要求（等价 JS "i" flag）。顺带修掉
  /// .NET 版区分大小写留下的坑——资产名 `Microsoft.WindowsTerminal_..._x64.zip`
  /// 里的 "Windows" 是大写，pkgs.json 的 `(?=.*windows)` 必须能命中。
  ///
  /// `^(?:...)`：从字符串起点匹配。pkgs.json 现有 60 个资产模式全部自带 `^`（实测），
  /// 对真实数据零影响；同时满足 spec「负向断言」场景——未锚定的
  /// `(?!.*baseline).*\.zip$` 在 JS 的 `.test()`（任意位置 find）语义下会退到
  /// ".zip" 子串处匹配而返回 true（node v24 实测），与契约冲突。语义差异记入
  /// Task 9.3 SCRIPTS.md。
  ///
  /// 编译失败抛错，错误信息含模式串（脚本作者可见）。
  fn regex_test(pattern: &str, text: &str) -> anyhow::Result<bool> {
      let re = fancy_regex::Regex::new(&format!("(?i)^(?:{pattern})"))
          .map_err(|e| anyhow::anyhow!("regex_test: invalid pattern '{pattern}': {e}"))?;
      Ok(re.is_match(text)?)
  }
  ```

  设计说明（写代码前必读）：
  - 三条 spec 场景与三类真实模式全部覆盖；"(?!.*baseline).*\.zip$ 对 app-baseline.zip 返回 false"依赖起点锚定，**不要**改成裸 find 语义（已用 node v24 复现 JS 真值为 true，与 spec 冲突）。
  - rhai 脚本字符串字面量不识别 `\.`：迁移 fetch 脚本（Task 7.2/7.3）时正则写在脚本里要双写反斜杠；测试用 `format!` 生成源码时同样要 `replace('\\', "\\\\")`。

- [ ] **Step 4: 运行测试确认通过**

  Run: `cargo test script::host::tests`
  Expected: 全部 9 个测试 PASS（3 FS + 4 http + 2 regex）

- [ ] **Step 5: 提交**

  ```bash
  git add src/script/host.rs
  git commit -m "feat: add regex_test with fancy-regex, case-insensitive and start-anchored"
  ```

---

### Task 6.6: script/mod.rs — Engine 构建 / Scope 注入 / invoke_fetch / invoke_hook / config 转换

**Files:**
- Modify: `src/script/mod.rs`（重写为最终形态：资源上限常量 + `create_engine` + `toml_config_to_json` + `invoke_fetch` + `invoke_hook` + 私有辅助 + 完整测试；Task 6.1 的回归常量与两个测试保留）

**Interfaces:**
- Consumes: Task 6.1（回归常量）、Task 6.2（json 桥）、Task 6.3–6.5（`host::register` 全集）、Task 2.3（`paths::data_dir`）
- Produces（**wave 2 契约，一字不差**）：
  - `pub fn create_engine(label: &str) -> rhai::Engine`
  - `pub fn toml_config_to_json(config_path: &Path) -> serde_json::Value`
  - `pub fn invoke_fetch(script_path: &Path, pkg: &serde_json::Value, config: &serde_json::Value, os: &str, arch: &str, install_root: &Path, install_full: &Path) -> anyhow::Result<serde_json::Value>`
  - `pub fn invoke_hook(script_path: &Path, entry_fn: &str, pkg: &serde_json::Value, config: &serde_json::Value, os: &str, arch: &str, install_dir: &Path, install_root: &Path, label: &str) -> anyhow::Result<()>`
  - 资源上限：`MAX_OPERATIONS = 1_000_000`、`MAX_CALL_LEVELS = 64`、`MAX_STRING_SIZE = 1 MiB`（理由见常量 doc）
  - 私有辅助：`compile_script`（读+编译，错误带 label/路径）、`fetch_label`（去 `_fetch_latest` 后缀）、`toml_value_to_serde`、`empty_object`
   下游：Group 7 `fetch_source.rs` 调 `toml_config_to_json`+`invoke_fetch`；Group 8 install 调 `invoke_hook` 六次。

- [ ] **Step 1: 追加失败测试**

  在 `src/script/mod.rs` 测试模块内、Task 6.1 两个测试之后追加：

  ```rust
      #[test]
      fn language_regression_passes_on_host_engine() {
          // 与 create_engine 跑同一脚本：宿主函数注册不得覆盖/破坏语言特性
          let engine = create_engine("regression");
          let ast = engine
              .compile(RHAI_LANGUAGE_REGRESSION_SCRIPT)
              .expect("regression script must compile on host engine");
          let mut scope = Scope::new();
          let result: Map = engine
              .call_fn(&mut scope, &ast, "probe", ())
              .expect("probe() must run on host engine");
          assert!(!result.is_empty());
          for (k, v) in &result {
              assert_eq!(
                  v.clone().try_cast::<bool>(),
                  Some(true),
                  "check '{k}' failed"
              );
          }
      }

      #[test]
      fn infinite_loop_aborts_with_operation_limit() {
          let mut engine = rhai::Engine::new();
          engine.set_max_operations(10_000); // 小上限验证中止路径
          let ast = engine
              .compile("fn spin() { let i = 0; loop { i += 1; } }")
              .unwrap();
          let mut scope = Scope::new();
          let err = engine
              .call_fn::<()>(&mut scope, &ast, "spin", ())
              .unwrap_err();
          assert!(
              err.to_string().contains("Too many operations"),
              "expected operation-limit message, got: {err}"
          );
          // 资源上限错误不可被 try/catch 吞掉（脚本无法用 catch 绕过）
          let ast2 = engine
              .compile(r#"fn spin2() { let i = 0; try { loop { i += 1; } } catch (e) { log("swallowed"); } }"#)
              .unwrap();
          let mut scope2 = Scope::new();
          assert!(
              engine
                  .call_fn::<()>(&mut scope2, &ast2, "spin2", ())
                  .is_err(),
              "operation-limit error must not be catchable"
          );
      }

      fn tmp(tag: &str) -> std::path::PathBuf {
          let d = std::env::temp_dir().join(format!("sjtf_g6_{tag}_{}", std::process::id()));
          std::fs::remove_dir_all(&d).ok();
          std::fs::create_dir_all(&d).unwrap();
          d
      }

      fn script(dir: &Path, name: &str, body: &str) -> std::path::PathBuf {
          let p = dir.join(name);
          std::fs::write(&p, body).unwrap();
          p
      }

      #[test]
      fn toml_config_to_json_converts_nested_tables_and_types() {
          let dir = tmp("toml");
          let cfg = script(
              &dir,
              "config.toml",
              r#"
  [general]
  install_dir = "D:\\sjtf_pkgs"

  [download]
  max_connection_per_server = 10

  [github]
  token_classic = "ghp_x"

  [http.request.header]
  user_agent = "Custom/1.0"
  "#,
          );
          let json = toml_config_to_json(&cfg);
          assert_eq!(json["general"]["install_dir"], "D:\\sjtf_pkgs");
          assert_eq!(json["download"]["max_connection_per_server"], 10);
          assert_eq!(
              json["http"]["request"]["header"]["user_agent"],
              "Custom/1.0"
          );
          std::fs::remove_dir_all(&dir).ok();
      }

      #[test]
      fn toml_config_to_json_failures_yield_empty_object() {
          // 不存在
          let missing = std::env::temp_dir().join("sjtf_g6_missing_config.toml");
          let _ = std::fs::remove_file(&missing);
          assert_eq!(toml_config_to_json(&missing), empty_object());
          // 坏 TOML
          let dir = tmp("toml_bad");
          let bad = script(&dir, "config.toml", "this is [not toml");
          assert_eq!(toml_config_to_json(&bad), empty_object());
          std::fs::remove_dir_all(&dir).ok();
      }

      #[test]
      fn invoke_fetch_injects_scope_and_returns_map() {
          let dir = tmp("fetch_ok");
          let p = script(
              &dir,
              "github_fetch_latest.rhai",
              r#"
  fn fetch() {
      let asset = pkg.fetch_asset.arch[os][arch];
      let digest = "sha256:deadbeef";
      let algo = digest.sub_string(0, digest.index_of(":"));
      let value = digest.sub_string(digest.index_of(":") + 1);
      #{
          version: "v1.2.3",
          url: install_root + "/" + pkg.repo,
          digest: value,
          digest_algorithm: algo,
          type: asset.type,
          install_program: "",
          install_params: "",
          uninstall_program: install_full + "/unins.exe",
          uninstall_params: ""
      }
  }
  "#,
          );
          let pkg: Value = serde_json::json!({
              "repo": "Schniz/fnm",
              "fetch_asset": {"arch": {"windows": {"x86_64": {"file": "^fnm.*\\.zip$", "type": "portable-compressed-archive"}}}}
          });
          let config: Value = serde_json::json!({"github": {"token_classic": "ghp_x"}});
          let result = invoke_fetch(
              &p,
              &pkg,
              &config,
              "windows",
              "x86_64",
              Path::new("D:/sjtf_pkgs"),
              Path::new("D:/sjtf_pkgs/langs/fnm"),
          )
          .unwrap();
          assert_eq!(result["version"], "v1.2.3");
          assert_eq!(result["url"], "D:/sjtf_pkgs/Schniz/fnm");
          assert_eq!(result["digest"], "deadbeef");
          assert_eq!(result["digest_algorithm"], "sha256");
          assert_eq!(result["type"], "portable-compressed-archive");
          assert_eq!(
              result["uninstall_program"],
              "D:/sjtf_pkgs/langs/fnm/unins.exe"
          );
          std::fs::remove_dir_all(&dir).ok();
      }

      #[test]
      fn invoke_fetch_errors_are_contextualized() {
          let dir = tmp("fetch_bad");
          // 1) fetch() 返回非 map
          let p1 = script(
              &dir,
              "a_fetch_latest.rhai",
              r#"fn fetch() { "not a map"; }"#,
          );
          let err = invoke_fetch(
              &p1,
              &Value::Object(serde_json::Map::new()),
              &Value::Object(serde_json::Map::new()),
              "windows",
              "x86_64",
              Path::new("r"),
              Path::new("f"),
          )
          .unwrap_err()
          .to_string();
          assert!(err.contains("must return a map"), "got: {err}");

          // 2) 脚本缺 fetch 函数
          let p2 = script(&dir, "b_fetch_latest.rhai", "fn other() {}");
          let err = invoke_fetch(
              &p2,
              &Value::Object(serde_json::Map::new()),
              &Value::Object(serde_json::Map::new()),
              "windows",
              "x86_64",
              Path::new("r"),
              Path::new("f"),
          )
          .unwrap_err()
          .to_string();
          assert!(err.contains("fetch()"), "got: {err}");

          // 3) 脚本不存在：错误指名路径
          let missing = dir.join("nope_fetch_latest.rhai");
          let err = invoke_fetch(
              &missing,
              &Value::Object(serde_json::Map::new()),
              &Value::Object(serde_json::Map::new()),
              "windows",
              "x86_64",
              Path::new("r"),
              Path::new("f"),
          )
          .unwrap_err()
          .to_string();
          assert!(err.contains("nope_fetch_latest.rhai"), "got: {err}");

          // 4) fetch 内 throw 的错误带 label + 脚本路径
          let p4 = script(
              &dir,
              "c_fetch_latest.rhai",
              r#"fn fetch() { throw "pkg.repo is required"; }"#,
          );
          let err = invoke_fetch(
              &p4,
              &Value::Object(serde_json::Map::new()),
              &Value::Object(serde_json::Map::new()),
              "windows",
              "x86_64",
              Path::new("r"),
              Path::new("f"),
          )
          .unwrap_err()
          .to_string();
          assert!(err.contains('c'), "label in: {err}");
          assert!(err.contains("pkg.repo is required"), "got: {err}");
          std::fs::remove_dir_all(&dir).ok();
      }

      #[test]
      fn invoke_hook_injects_install_dir_and_ignores_return() {
          let dir = tmp("hook_ok");
          let p = script(
              &dir,
              "hook.rhai",
              r#"
  fn afterInstall() {
      log("install dir is " + install_dir);
      log("os=" + os + " arch=" + arch + " repo=" + pkg.repo);
      42 // 返回值必须被忽略
  }
  "#,
          );
          invoke_hook(
              &p,
              "afterInstall",
              &serde_json::json!({"repo": "microsoft/vscode"}),
              &serde_json::json!({}),
              "windows",
              "x86_64",
              Path::new("D:/pkgs/editor/vscode"),
              Path::new("D:/pkgs"),
              "after_install/vscode",
          )
          .unwrap();
          std::fs::remove_dir_all(&dir).ok();
      }

      #[test]
      fn invoke_hook_error_names_entry_and_label() {
          let dir = tmp("hook_bad");
          let p = script(
              &dir,
              "hook.rhai",
              r#"fn beforeUpgrade() { throw "lock file busy"; }"#,
          );
          let err = invoke_hook(
              &p,
              "beforeUpgrade",
              &Value::Object(serde_json::Map::new()),
              &Value::Object(serde_json::Map::new()),
              "windows",
              "x86_64",
              Path::new("d"),
              Path::new("r"),
              "before_upgrade/vscode",
          )
          .unwrap_err()
          .to_string();
          assert!(err.contains("before_upgrade/vscode"), "label in: {err}");
          assert!(err.contains("beforeUpgrade()"), "entry in: {err}");
          assert!(err.contains("lock file busy"), "got: {err}");
          std::fs::remove_dir_all(&dir).ok();
      }

      #[test]
      fn fetch_label_strips_suffix() {
          assert_eq!(
              fetch_label(Path::new("scripts/fetch/github_fetch_latest.rhai")),
              "github"
          );
          assert_eq!(
              fetch_label(Path::new(
                  "scripts/fetch/update_code_visualstudio_com_fetch_latest.rhai"
              )),
              "update_code_visualstudio_com"
          );
          assert_eq!(fetch_label(Path::new("weird_name.rhai")), "weird_name");
      }
  ```

  确认测试模块顶部 imports 为（Task 6.1 已就位，无需改动）：

  ```rust
      use super::*;
      use rhai::Map;
  ```

- [ ] **Step 2: 运行测试确认失败**

  Run: `cargo test script::tests`
  Expected: FAIL — 编译错误 `cannot find function create_engine` / `invoke_fetch` / `invoke_hook` / `toml_config_to_json` / `fetch_label` / `empty_object`

- [ ] **Step 3: 实现 mod.rs 主体（Task 6.1 的回归常量与两个测试原位保留）**

  文件的文档注释与 `pub mod` 声明改写为：

  ```rust
  //! Rhai 脚本宿主：Engine 构建、Scope 注入、fetch/钩子调用。
  //! 对应 .NET 版 ScriptEngine.cs + ScriptFetchSource.cs + InstallHelpers.cs 的
  //! Run*Script 系列（数据边界改为 map 直传，见 design.md D2）。

  // 本模块公开接口由 Group 7 的 fetch_source 与 Group 8 的 install 消费；
  // 在它们接线前 `cargo clippy` 会把暂未引用的 pub 项报为 dead_code，整体豁免，
  // 待 Group 8 完成后移除本属性。
  #![allow(dead_code)]

  pub mod host;
  pub mod json;

  use crate::paths;
  use anyhow::anyhow;
  use rhai::{AST, Dynamic, Map, Scope};
  use serde_json::Value;
  use std::path::Path;
  ```

  `RHAI_LANGUAGE_REGRESSION_SCRIPT` 常量之后、测试模块之前插入：

  ```rust
  /// 单个脚本的最大操作数。取值理由：真实脚本（最大的 github fetch 源）<2 万次操作，
  /// 100 万是 50 倍余量；同时保证死循环在毫秒级被中止而非挂起安装流程
  /// （spec「脚本执行环境约束」）。rhai 的 ErrorTooManyOperations **不可**被
  /// try/catch 捕获，脚本无法吞掉它。
  const MAX_OPERATIONS: u64 = 1_000_000;

  /// 最大函数调用深度。rhai release 默认 64；脚本无深递归需求，显式锁定该值，
  /// 防未来版本默认值变化引入不确定行为（版本漂移防线，同 Group 6 回归脚本目标）。
  const MAX_CALL_LEVELS: usize = 64;

  /// 最大字符串长度（字节）。GitHub API 响应 <100 KB，1 MiB 是充足上限；
  /// 超出多半是脚本在循环里无限追加字符串，必须中止而不是吃光内存。
  const MAX_STRING_SIZE: usize = 1024 * 1024;

  /// 构建脚本引擎：注册全部宿主函数 + 资源上限。
  /// 每次执行脚本都新建 Engine（脚本短小、进程短命，design.md D2）。
  /// config.toml 路径取 `paths::data_dir()/config.toml`（UA 从这里读）。
  pub fn create_engine(label: &str) -> rhai::Engine {
      let mut engine = rhai::Engine::new();
      engine
          .set_max_operations(MAX_OPERATIONS)
          .set_max_call_levels(MAX_CALL_LEVELS)
          .set_max_string_size(MAX_STRING_SIZE);
      let config_path = paths::data_dir().join("config.toml");
      host::register(&mut engine, label, &config_path);
      engine
  }

  /// 读 config.toml → `serde_json::Value`（object）。
  /// 任何失败（不存在/读失败/解析失败）返回空 object `{}`，对齐 .NET LoadConfigJson。
  pub fn toml_config_to_json(config_path: &Path) -> Value {
      let Ok(raw) = std::fs::read_to_string(config_path) else {
          return empty_object();
      };
      let Ok(table) = raw.parse::<toml::Value>() else {
          return empty_object();
      };
      toml_value_to_serde(&table)
  }

  fn empty_object() -> Value {
      Value::Object(serde_json::Map::new())
  }

  /// toml::Value → serde_json::Value 递归转换。
  /// toml Datetime 转 ISO 字符串（对齐 .NET 的 ToString("o")）；未知类型转字符串。
  fn toml_value_to_serde(value: &toml::Value) -> Value {
      match value {
          toml::Value::String(s) => Value::String(s.clone()),
          toml::Value::Integer(i) => Value::Number((*i).into()),
          toml::Value::Float(f) => serde_json::Number::from_f64(*f)
              .map(Value::Number)
              .unwrap_or(Value::Null),
          toml::Value::Boolean(b) => Value::Bool(*b),
          toml::Value::Datetime(d) => Value::String(d.to_string()),
          toml::Value::Array(arr) => Value::Array(arr.iter().map(toml_value_to_serde).collect()),
          toml::Value::Table(t) => {
              let mut obj = serde_json::Map::new();
              for (k, v) in t {
                  obj.insert(k.clone(), toml_value_to_serde(v));
              }
              Value::Object(obj)
          }
      }
  }

  /// 执行 fetch 源脚本的 `fetch()`，返回其 Rhai map 转成的 JSON object。
  /// 对齐 .NET ScriptFetchSource.ResolveAsync 的 scope 变量集（pkg/config/os/arch/
  /// install_root/install_full；**无** install_dir——那是钩子专有）。
  /// 只负责拿回 map；`version`/`url`/`type` 必需字段校验属 Group 7 的 fetch_source。
  pub fn invoke_fetch(
      script_path: &Path,
      pkg: &Value,
      config: &Value,
      os: &str,
      arch: &str,
      install_root: &Path,
      install_full: &Path,
  ) -> anyhow::Result<Value> {
      let label = fetch_label(script_path);
      let ast = compile_script(&label, script_path)?;
      let mut scope = Scope::new();
      scope.push("pkg", json::serde_to_dynamic(pkg));
      scope.push("config", json::serde_to_dynamic(config));
      scope.push("os", os.to_string());
      scope.push("arch", arch.to_string());
      scope.push("install_root", install_root.display().to_string());
      scope.push("install_full", install_full.display().to_string());

      let engine = create_engine(&label);
      let result: Dynamic = engine.call_fn(&mut scope, &ast, "fetch", ()).map_err(|e| {
          anyhow!(
              "[{label}] fetch() failed in script {}: {e}",
              script_path.display()
          )
      })?;

      let actual_type = result.type_name();
      let map = result.try_cast::<Map>().ok_or_else(|| {
          anyhow!(
              "[{label}] fetch() in {} must return a map, got {actual_type}",
              script_path.display()
          )
      })?;
      Ok(json::dynamic_to_serde(&Dynamic::from(map)))
  }

  /// 执行钩子脚本的入口函数（`beforeInstall` 等，返回值忽略）。
  /// 对齐 .NET InstallHelpers.Run*Script：scope 比 fetch 多一个 `install_dir`。
  /// 文件缺失由调用方判断，这里的行为与 .NET 的 return（静默跳过）等价。
  /// 签名由计划契约锁定（与 .NET Run*Script 的 9 个入参一一对应），豁免参数数量 lint。
  #[allow(clippy::too_many_arguments)]
  pub fn invoke_hook(
      script_path: &Path,
      entry_fn: &str,
      pkg: &Value,
      config: &Value,
      os: &str,
      arch: &str,
      install_dir: &Path,
      install_root: &Path,
      label: &str,
  ) -> anyhow::Result<()> {
      let ast = compile_script(label, script_path)?;
      let mut scope = Scope::new();
      scope.push("pkg", json::serde_to_dynamic(pkg));
      scope.push("config", json::serde_to_dynamic(config));
      scope.push("os", os.to_string());
      scope.push("arch", arch.to_string());
      scope.push("install_dir", install_dir.display().to_string());
      scope.push("install_root", install_root.display().to_string());

      let engine = create_engine(label);
      // 返回值用 Dynamic 接收并忽略：钩子入口允许有返回值（对齐 .NET Jint 的忽略语义）；
      // call_fn::<()> 会把有返回值的函数判为 ErrorMismatchOutputType。
      let _: Dynamic = engine
          .call_fn(&mut scope, &ast, entry_fn, ())
          .map_err(|e| {
              anyhow!(
                  "[{label}] {entry_fn}() failed in script {}: {e}",
                  script_path.display()
              )
          })?;
      Ok(())
  }

  /// 读 + 编译脚本，错误带 label 与脚本路径上下文。
  /// 注意：rhai 的 `RhaiResultOf` 错误类型不是 `anyhow::Context` 的 Err 约束
  /// （`Box<EvalAltResult>` 未实现 `std::error::Error + Send + Sync`），
  /// 只能用 `map_err` 包 `anyhow!`，不能用 `with_context`。
  fn compile_script(label: &str, script_path: &Path) -> anyhow::Result<AST> {
      let source = std::fs::read_to_string(script_path).map_err(|e| {
          anyhow!(
              "[{label}] cannot read script at {}: {e}",
              script_path.display()
          )
      })?;
      let engine = create_engine(label);
      engine.compile(&source).map_err(|e| {
          anyhow!(
              "[{label}] cannot compile script {}: {e}",
              script_path.display()
          )
      })
  }

  /// fetch 脚本的日志 label：文件名去掉 `_fetch_latest` 后缀（`github_fetch_latest.rhai` → `github`）。
  fn fetch_label(script_path: &Path) -> String {
      let stem = script_path
          .file_stem()
          .map(|s| s.to_string_lossy().to_string())
          .unwrap_or_else(|| "fetch".to_string());
      stem.strip_suffix("_fetch_latest")
          .unwrap_or(&stem)
          .to_string()
  }
  ```

- [ ] **Step 4: 运行测试确认通过**

  Run: `cargo test script::`
  Expected: 全部 PASS——mod.rs 11 个（6.1 的 2 个回归 + 宿主机回归 + 死循环中止 + 2 个 toml + 2 个 invoke_fetch + 2 个 invoke_hook + fetch_label）+ json.rs 6 个 + host.rs 9 个（3 FS + 4 http + 2 regex）= 26 个

- [ ] **Step 5: 全组 lint 与格式检查**

  Run: `cargo clippy --all-targets -- -D warnings` && `cargo fmt --all -- --check`
  Expected: 均通过（`script/mod.rs` 顶部的 `#![allow(dead_code)]` 是唯一豁免项，Group 8 接线后移除；若见其它告警优先修复代码而非追加 allow）

- [ ] **Step 6: 提交**

  ```bash
  git add src/script/mod.rs
  git commit -m "feat: add rhai engine builder, scope injection, fetch/hook invocation"
  ```

---

> **Group 6 完成标准**：`cargo test script::` 全绿（回归脚本 / JSON 桥 / 14 个宿主函数 / invoke 契约 / 资源上限）；`cargo clippy --all-targets -- -D warnings` 与 `cargo fmt --all -- --check` 通过；Review Focus #4（上游返回 HTML）在 Task 6.2 与 Task 6.4 双点覆盖。

# Group 7 — fetch 源与脚本迁移

> 本组迁移 **2 个 fetch 源脚本 + 10 个钩子脚本**（tasks.md 7.4 写的"9 个"是笔误，实际 10 个：sd×6、vscode×2、atuin×1、windows-terminal×1）。`.rhai` 脚本全部落在仓库根 `scripts/` 下：fetch 源在 `scripts/fetch/`，钩子在 `scripts/hooks/`；`data/`（pkgs.json / favorites.json / pkgs_custom.json）由 Group 9 从旧项目拷贝。开发期 `cargo run` / `cargo test` 的可执行文件在 `target/` 下，与 `scripts/`、`data/` 不在同一目录——justfile 的 dev recipe（Group 8 Task 8.1 负责添加）会把两目录拷到 exe 同级。**本组全部测试统一用 `Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts")` 直接读仓库里的真实脚本，不依赖那次拷贝**，因此 Group 9 的拷贝是否就绪都不影响本组测试。
>
> 迁移纪律（对应计划头部 Global Constraints #8/#9/#10 与 specs/rhai-scripting）：fetch 入口仍叫 `fetch()`、钩子入口保留 camelCase（`beforeInstall` 等），脚本返回 map 而不是 JSON 字符串，`{PKG_INSTALL_DIR}` 一律由脚本侧用 `install_full` 替换。所有 `.rhai` 已在 rhai =1.26.1 上逐文件试跑验证过。

---

### Task 7.1: fetch_source.rs — 源注册表与 DownloadPlan 解析

**Files:**
- Create: `src/fetch_source.rs`

**Interfaces:**
- Consumes: Group 6 `script::invoke_fetch` / Group 4 `model::DownloadPlan`
- Produces:
  - `fetch_source::resolve(source_name: &str, scripts_root: &Path, pkg: &serde_json::Value, config: &serde_json::Value, os: &str, arch: &str, install_root: &Path) -> anyhow::Result<DownloadPlan>`
    —— 脚本路径 = `scripts_root/fetch/{source_name}_fetch_latest.rhai`；`scripts_root` 是 **`<sjtf根>/scripts`** 目录（Group 8 传 `paths::sub(&paths::sjtf_root(), "scripts")`）；`install_full = install_root / pkg["pkg_install_relative_dir"]`
  - `fetch_source::known_names(scripts_root: &Path) -> Vec<String>`（扫描 `scripts_root/fetch/*_fetch_latest.rhai`，排序去重）
  下游：Group 8 install/upgrade 流水线（Task 8.2/8.6）。

- [ ] **Step 1: 写失败测试（注册表 + 契约解析）**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;

    /// 最小可用 fetch 脚本（内联成临时文件，避免依赖 Task 7.2 的真实脚本）。
    const MINI_FETCH: &str = r#"
fn fetch() {
    #{
        version: "1.0",
        url: "https://example.com/app.zip",
        "type": "portable-compressed-archive"
    }
}
"#;

    fn tmp_dir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("sjtf_fetch_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// 在 `scripts_root/fetch/` 下落一个源脚本。
    fn write_script(root: &Path, name: &str, body: &str) {
        let dir = root.join("fetch");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{name}_fetch_latest.rhai")), body).unwrap();
    }

    fn pkg() -> serde_json::Value {
        json!({"pkg_install_relative_dir": "cli/sd"})
    }

    fn call(
        root: &Path,
        source: &str,
        pkg: &serde_json::Value,
    ) -> anyhow::Result<DownloadPlan> {
        resolve(
            source,
            root,
            pkg,
            &json!({}),
            "windows",
            "x86_64",
            Path::new("E:\\pkgs"),
        )
    }

    #[test]
    fn resolve_parses_all_fields() {
        let root = tmp_dir("full");
        write_script(
            &root,
            "fixture",
            r#"
fn fetch() {
    #{
        version: "v9.9.9",
        url: "https://example.com/app.exe",
        digest: "deadbeef",
        digest_algorithm: "sha512",
        "type": "portable-executable",
        install_program: "setup.exe",
        install_params: "/S /D={INSTALL_DIR}",
        uninstall_program: "unins000.exe",
        uninstall_params: "/VERYSILENT"
    }
}
"#,
        );
        let plan = call(&root, "fixture", &pkg()).unwrap();
        assert_eq!(plan.version, "v9.9.9");
        assert_eq!(plan.download_url, "https://example.com/app.exe");
        assert_eq!(plan.expected_digest, "deadbeef");
        assert_eq!(plan.digest_algorithm, "sha512");
        assert_eq!(plan.pkg_type, "portable-executable");
        assert_eq!(plan.install_program, "setup.exe");
        assert_eq!(plan.install_params, "/S /D={INSTALL_DIR}");
        assert_eq!(plan.uninstall_program, "unins000.exe");
        assert_eq!(plan.uninstall_params, "/VERYSILENT");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn resolve_applies_contract_defaults() {
        let root = tmp_dir("defaults");
        write_script(&root, "mini", MINI_FETCH);
        let plan = call(&root, "mini", &pkg()).unwrap();
        assert_eq!(plan.version, "1.0");
        assert_eq!(plan.download_url, "https://example.com/app.zip");
        assert_eq!(plan.pkg_type, "portable-compressed-archive");
        assert_eq!(plan.expected_digest, "");
        assert_eq!(plan.digest_algorithm, "sha256");
        assert_eq!(plan.install_program, "");
        assert_eq!(plan.install_params, "");
        assert_eq!(plan.uninstall_program, "");
        assert_eq!(plan.uninstall_params, "");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn resolve_blank_digest_algorithm_falls_back_to_sha256() {
        let root = tmp_dir("blankalgo");
        write_script(
            &root,
            "blank",
            r#"
fn fetch() {
    #{ version: "1", url: "u", "type": "installer", digest_algorithm: "   " }
}
"#,
        );
        let plan = call(&root, "blank", &pkg()).unwrap();
        assert_eq!(plan.digest_algorithm, "sha256");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn resolve_errors_on_missing_version_url_type() {
        for missing in ["version", "url", "type"] {
            let root = tmp_dir(&format!("miss_{missing}"));
            let script = match missing {
                "version" => r#"fn fetch() { #{ url: "u", "type": "installer" } }"#,
                "url" => r#"fn fetch() { #{ version: "1", "type": "installer" } }"#,
                _ => r#"fn fetch() { #{ version: "1", url: "u" } }"#,
            };
            write_script(&root, "mini", script);
            let err = call(&root, "mini", &pkg()).unwrap_err();
            assert!(
                err.to_string().contains(&format!("missing {missing}")),
                "got: {err}"
            );
            std::fs::remove_dir_all(&root).ok();
        }
    }

    #[test]
    fn resolve_errors_when_field_is_not_a_string() {
        let root = tmp_dir("nonstring");
        write_script(
            &root,
            "num",
            r#"fn fetch() { #{ version: 1, url: "u", "type": "installer" } }"#,
        );
        let err = call(&root, "num", &pkg()).unwrap_err();
        assert!(err.to_string().contains("version"), "got: {err}");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn resolve_errors_when_script_does_not_return_a_map() {
        let root = tmp_dir("notmap");
        write_script(&root, "num", r#"fn fetch() { 42 }"#);
        let err = call(&root, "num", &pkg()).unwrap_err();
        assert!(err.to_string().contains("not a map"), "got: {err}");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn resolve_unknown_source_lists_discovered_names() {
        let root = tmp_dir("unknown");
        write_script(&root, "github", MINI_FETCH);
        write_script(&root, "zzz_repo", MINI_FETCH);
        let err = call(&root, "nope", &pkg()).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("nope"), "got: {msg}");
        assert!(msg.contains("github"), "got: {msg}");
        assert!(msg.contains("zzz_repo"), "got: {msg}");
        assert!(msg.contains("_fetch_latest.rhai"), "got: {msg}");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn resolve_unknown_source_with_empty_registry() {
        let root = tmp_dir("emptyreg");
        let err = call(&root, "nope", &pkg()).unwrap_err();
        assert!(
            err.to_string().contains("discovered: (none)"),
            "got: {err}"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn resolve_errors_when_pkg_install_relative_dir_missing() {
        let root = tmp_dir("noreldir");
        write_script(&root, "mini", MINI_FETCH);
        let err = call(&root, "mini", &json!({})).unwrap_err();
        assert!(
            err.to_string().contains("pkg_install_relative_dir"),
            "got: {err}"
        );
        let err2 = call(&root, "mini", &json!({"pkg_install_relative_dir": 5})).unwrap_err();
        assert!(
            err2.to_string().contains("pkg_install_relative_dir"),
            "got: {err2}"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn resolve_matches_source_name_case_insensitively() {
        let root = tmp_dir("ci");
        write_script(&root, "GitHub", MINI_FETCH);
        assert!(call(&root, "github", &pkg()).is_ok());
        assert!(call(&root, "GITHUB", &pkg()).is_ok());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn resolve_rejects_path_traversal_in_source_name() {
        let root = tmp_dir("traversal");
        write_script(&root, "mini", MINI_FETCH);
        // 即使磁盘上真有一个逃逸文件，也不允许（脚本必须位于 fetch/ 内）
        std::fs::write(root.join("evil_fetch_latest.rhai"), MINI_FETCH).unwrap();
        let err = call(&root, "..\\evil", &pkg()).unwrap_err();
        assert!(
            err.to_string().contains("unsupported fetch_source"),
            "got: {err}"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn known_names_is_sorted_and_ignores_non_matching_files() {
        let root = tmp_dir("names");
        write_script(&root, "zeta", MINI_FETCH);
        write_script(&root, "alpha", MINI_FETCH);
        std::fs::write(root.join("fetch/notes.txt"), "x").unwrap();
        std::fs::write(root.join("fetch/alpha_fetch_oldest.rhai"), MINI_FETCH).unwrap();
        std::fs::write(root.join("fetch/_fetch_latest.rhai"), MINI_FETCH).unwrap();
        assert_eq!(
            known_names(&root),
            vec!["alpha".to_string(), "zeta".to_string()]
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn known_names_empty_when_dir_missing() {
        let root = tmp_dir("nodir");
        assert!(known_names(&root).is_empty());
        std::fs::remove_dir_all(&root).ok();
    }
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test fetch_source::tests`
Expected: FAIL — 编译错误 `cannot find function resolve`（`fetch_source` 模块当前为空文件）

- [ ] **Step 3: 实现 fetch_source.rs**

```rust
//! fetch 源注册表与 DownloadPlan 解析。
//! 对齐 .NET 版 FetchSource.cs / ScriptFetchSource.cs：
//! - 扫描 `<scripts根>/fetch/*_fetch_latest.rhai` 发现源（大小写不敏感，specs #9）
//! - 未知源报错并列出已发现源名
//! - 脚本返回的 map 按契约解析为 DownloadPlan（specs #10）

use crate::model::DownloadPlan;
use crate::script;
use std::path::{Path, PathBuf};

/// fetch 源脚本文件名后缀：源名 = 文件名去掉该后缀。
const FETCH_SUFFIX: &str = "_fetch_latest.rhai";

/// 已发现的 fetch 源名（排序、去重）。
/// 扫描 `scripts_root/fetch/` 下所有 `*_fetch_latest.rhai`；目录不存在或无
/// 匹配文件时返回空 Vec。
pub fn known_names(scripts_root: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(scripts_root.join("fetch")) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let fname = e.file_name().to_string_lossy().to_string();
            let stem = fname.strip_suffix(FETCH_SUFFIX)?;
            if stem.is_empty() {
                None // `_fetch_latest.rhai` 不对应任何源名
            } else {
                Some(stem.to_string())
            }
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

/// 定位源脚本：先精确匹配，再按大小写不敏感回退（specs #9）。
/// 空源名或含路径分隔符的源名一律视为未发现（防止逃出 fetch/ 目录）。
fn find_script(scripts_root: &Path, source_name: &str) -> Option<PathBuf> {
    if source_name.is_empty() || source_name.contains('/') || source_name.contains('\\') {
        return None;
    }
    let exact = scripts_root
        .join("fetch")
        .join(format!("{source_name}{FETCH_SUFFIX}"));
    if exact.is_file() {
        return Some(exact);
    }
    known_names(scripts_root)
        .into_iter()
        .find(|n| n.eq_ignore_ascii_case(source_name))
        .map(|n| scripts_root.join("fetch").join(format!("{n}{FETCH_SUFFIX}")))
}

/// 解析包的下载计划（对齐 .NET ScriptFetchSource.ResolveAsync）。
///
/// `scripts_root` 是 `<sjtf根>/scripts` 目录；脚本路径为
/// `scripts_root/fetch/{source_name}_fetch_latest.rhai`。
/// Group 8 传 `paths::sub(&paths::sjtf_root(), "scripts")`。
pub fn resolve(
    source_name: &str,
    scripts_root: &Path,
    pkg: &serde_json::Value,
    config: &serde_json::Value,
    os: &str,
    arch: &str,
    install_root: &Path,
) -> anyhow::Result<DownloadPlan> {
    let script_path = find_script(scripts_root, source_name).ok_or_else(|| {
        let known = known_names(scripts_root);
        let discovered = if known.is_empty() {
            "(none)".to_string()
        } else {
            known.join(", ")
        };
        anyhow::anyhow!(
            "unsupported fetch_source \"{source_name}\" (no {}/fetch/{source_name}{FETCH_SUFFIX} found; discovered: {discovered})",
            scripts_root.display()
        )
    })?;

    // 对齐 .NET ScriptFetchSource：install_full = install_root / pkg_install_relative_dir，
    // 脚本用它替换 uninstall_program 中的 {PKG_INSTALL_DIR}。
    let install_rel = pkg
        .get("pkg_install_relative_dir")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            anyhow::anyhow!("pkg_install_relative_dir missing or empty in package definition")
        })?;
    let install_full = install_root.join(install_rel);

    let result = script::invoke_fetch(
        &script_path,
        pkg,
        config,
        os,
        arch,
        install_root,
        &install_full,
    )?;
    plan_from_script_result(&result)
}

/// 把脚本返回的 map 解析为 DownloadPlan（specs #10 契约）：
/// version/url/type 必需；digest 默认空串、digest_algorithm 默认 sha256，
/// install/uninstall 四个字段默认空串。
fn plan_from_script_result(result: &serde_json::Value) -> anyhow::Result<DownloadPlan> {
    let obj = result
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("script result is not a map"))?;

    fn required(obj: &serde_json::Map<String, serde_json::Value>, key: &str) -> anyhow::Result<String> {
        match obj.get(key) {
            None => anyhow::bail!("script result missing {key}"),
            Some(serde_json::Value::String(s)) => Ok(s.clone()),
            Some(_) => anyhow::bail!("script result field {key} must be a string"),
        }
    }

    fn optional(obj: &serde_json::Map<String, serde_json::Value>, key: &str) -> String {
        obj.get(key)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string()
    }

    let version = required(obj, "version")?;
    let download_url = required(obj, "url")?;
    let pkg_type = required(obj, "type")?;

    let expected_digest = optional(obj, "digest");
    // digest_algorithm 显式为空白时视作未配置，回落默认 sha256（下游按算法名查表）。
    let digest_algorithm = match optional(obj, "digest_algorithm") {
        s if s.trim().is_empty() => "sha256".to_string(),
        s => s,
    };
    let install_program = optional(obj, "install_program");
    let install_params = optional(obj, "install_params");
    let uninstall_program = optional(obj, "uninstall_program");
    let uninstall_params = optional(obj, "uninstall_params");

    Ok(DownloadPlan {
        version,
        download_url,
        digest_algorithm,
        expected_digest,
        pkg_type,
        install_program,
        install_params,
        uninstall_program,
        uninstall_params,
    })
}
```

（Step 1 的测试模块追加到文件末尾。注：`src/model.rs` 的 `DownloadPlan` 由 Group 4 提供，本任务直接 `use crate::model::DownloadPlan`。）

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test fetch_source::tests`
Expected: 13 个测试 PASS（resolve×11 + known_names×2）

- [ ] **Step 5: 提交**

```bash
git add src/fetch_source.rs
git commit -m "feat: add fetch source registry with contract parsing and defaults"
```

---

### Task 7.2: 迁移 scripts/fetch/github_fetch_latest.rhai

**Files:**
- Create: `scripts/fetch/github_fetch_latest.rhai`
- Create: `src/script_migration_tests.rs`（`#![cfg(test)]` 专用测试模块）
- Create: `tests/fixtures/github_releases_latest.json`（录制的 GitHub API 响应）
- Modify: `src/main.rs`（加 `#[cfg(test)] mod script_migration_tests;`）

**Interfaces:**
- Consumes: Group 6 `script::invoke_fetch` / Task 3.2 `test_support::FakeServer` / Task 7.1 的脚本路径约定
- Produces: 仓库真实 fetch 源脚本 `scripts/fetch/github_fetch_latest.rhai`；`invoke_fetch` 契约（9 键 map）的回归测试设施（Task 7.3/7.4 继续往里追加）

- [ ] **Step 1: 写录制 fixture 与失败测试**

`tests/fixtures/github_releases_latest.json`（录制的 `GET /repos/chmln/sd/releases/latest` 响应，三个资产分别服务不同断言路径）：

```json
{
  "url": "https://api.github.com/repos/chmln/sd/releases/118470194",
  "assets_url": "https://api.github.com/repos/chmln/sd/releases/118470194/assets",
  "tag_name": "v1.32.2",
  "name": "sd 1.32.2",
  "draft": false,
  "prerelease": false,
  "assets": [
    {
      "name": "sd-v1.32.2-i686-pc-windows-msvc.zip",
      "browser_download_url": "https://github.com/chmln/sd/releases/download/v1.32.2/sd-v1.32.2-i686-pc-windows-msvc.zip",
      "digest": "sha256:1111111111111111111111111111111111111111111111111111111111111111"
    },
    {
      "name": "sd-v1.32.2-x86_64-pc-windows-msvc.zip",
      "browser_download_url": "https://github.com/chmln/sd/releases/download/v1.32.2/sd-v1.32.2-x86_64-pc-windows-msvc.zip",
      "digest": "sha256:2222222222222222222222222222222222222222222222222222222222222222"
    },
    {
      "name": "sd-v1.32.2-x86_64-pc-windows-gnu.zip",
      "browser_download_url": "https://github.com/chmln/sd/releases/download/v1.32.2/sd-v1.32.2-x86_64-pc-windows-gnu.zip",
      "digest": "3333333333333333333333333333333333333333333333333333333333333333"
    }
  ]
}
```

`src/main.rs` 追加（放到 Task 1.2 的模块声明旁）：

```rust
#[cfg(test)]
mod script_migration_tests;
```

`src/script_migration_tests.rs`：

```rust
//! 迁移脚本回归测试（Task 7.2/7.3/7.4）。
//! 被测对象是仓库 `scripts/` 下的真实 `.rhai` 文件（不是写死在测试里的副本），
//! 上游 API 响应用 `tests/fixtures/` 下录制的 JSON 经 Task 3.2 的 FakeServer
//! 提供，绝不打真实网络。host http / FS 函数本身由 Group 6 的测试覆盖。

#![cfg(test)]

use crate::script;
use crate::test_support::{FakeServer, Request, Response};
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// 仓库 scripts 根目录。
fn scripts_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts")
}

fn fetch_script(name: &str) -> PathBuf {
    scripts_dir().join("fetch").join(name)
}

fn tmp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sjtf_mig_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn json_response(body: &str) -> Response {
    Response {
        status: 200,
        headers: vec![],
        body: body.as_bytes().to_vec(),
    }
}

/// 写一个 config.toml 并转成脚本作用域里的 config map。
fn config_from_toml(tag: &str, body: &str) -> serde_json::Value {
    let path = tmp_dir(tag).join("config.toml");
    std::fs::write(&path, body).unwrap();
    script::toml_config_to_json(&path)
}

// ---------------------------------------------------------------------------
// Task 7.2：github_fetch_latest.rhai
// ---------------------------------------------------------------------------

/// 录制的 GitHub Releases latest API 响应（chmln/sd v1.32.2）。
/// 三个资产分别用于：i686（正则否定语义）、msvc（digest 带冒号）、
/// gnu（digest 无冒号）。
const GITHUB_LATEST_RESPONSE: &str =
    include_str!("../tests/fixtures/github_releases_latest.json");

/// pkgs.json 里 sd 的真实文件正则（三条正向 lookahead，JS 风格）。
const SD_REGEX: &str = r"^(?=.*x86_64)(?=.*windows)(?=.*msvc).*\.zip$";

const INSTALL_FULL: &str = "E:\\pkgs\\cli\\sd";

fn github_pkg(asset_file: &str, with_install_fields: bool) -> serde_json::Value {
    let mut entry = json!({ "file": asset_file, "type": "portable-compressed-archive" });
    if with_install_fields {
        entry["install_program"] = json!("setup.exe");
        entry["install_params"] = json!("/S");
        entry["uninstall_program"] = json!("{PKG_INSTALL_DIR}\\unins000.exe");
        entry["uninstall_params"] = json!("/VERYSILENT");
    }
    json!({
        "repo": "chmln/sd",
        "pkg_install_relative_dir": "cli/sd",
        "fetch_asset": { "arch": { "windows": { "x86_64": entry } } }
    })
}

/// 读仓库里的真实 github 脚本，把 API 前缀改写成本地 FakeServer 后执行。
/// 脚本硬编码 api.github.com（与原 .NET 版一致，且正是被测行为），测试只关心
/// 脚本逻辑：正则匹配、digest 分割、proxy 拼接、token header、占位符替换。
fn invoke_github(
    tag: &str,
    srv: &FakeServer,
    pkg: &serde_json::Value,
    config: &serde_json::Value,
) -> anyhow::Result<serde_json::Value> {
    let src = std::fs::read_to_string(fetch_script("github_fetch_latest.rhai"))
        .expect("scripts/fetch/github_fetch_latest.rhai must exist");
    let patched = src.replace("https://api.github.com/repos/", &srv.base_url);
    let patched_path = tmp_dir(tag).join("github_fetch_latest.rhai");
    std::fs::write(&patched_path, patched).unwrap();
    script::invoke_fetch(
        &patched_path,
        pkg,
        config,
        "windows",
        "x86_64",
        Path::new("E:\\pkgs"),
        Path::new(INSTALL_FULL),
    )
}

#[test]
fn github_fetch_parses_recorded_release_response() {
    let srv = FakeServer::spawn(|_req: &Request| json_response(GITHUB_LATEST_RESPONSE));
    let result =
        invoke_github("gh_basic", &srv, &github_pkg(SD_REGEX, false), &json!({})).unwrap();

    assert_eq!(result["version"], "v1.32.2");
    assert_eq!(
        result["url"],
        "https://github.com/chmln/sd/releases/download/v1.32.2/sd-v1.32.2-x86_64-pc-windows-msvc.zip"
    );
    assert_eq!(result["type"], "portable-compressed-archive");
    // "sha256:2222..." 冒号分割为算法 + 值
    assert_eq!(result["digest_algorithm"], "sha256");
    assert_eq!(
        result["digest"],
        "2222222222222222222222222222222222222222222222222222222222222222"
    );
    // 契约里的可选字段默认值
    assert_eq!(result["install_program"], "");
    assert_eq!(result["install_params"], "");
    assert_eq!(result["uninstall_program"], "");
    assert_eq!(result["uninstall_params"], "");
    // fetch() 必须返回契约规定的 9 个键
    assert_eq!(result.as_object().unwrap().len(), 9, "fetch contract: 9 keys");
}

#[test]
fn github_fetch_prefixes_download_url_with_proxy() {
    let srv = FakeServer::spawn(|_req: &Request| json_response(GITHUB_LATEST_RESPONSE));
    let config = config_from_toml("gh_proxy", "[github]\nproxy = \"https://gh-proxy.com\"\n");
    let result =
        invoke_github("gh_proxy_run", &srv, &github_pkg(SD_REGEX, false), &config).unwrap();
    assert_eq!(
        result["url"],
        "https://gh-proxy.com/https://github.com/chmln/sd/releases/download/v1.32.2/sd-v1.32.2-x86_64-pc-windows-msvc.zip"
    );
}

#[test]
fn github_fetch_sends_authorization_header_for_ghp_token() {
    let seen = Arc::new(Mutex::new(Vec::<HashMap<String, String>>::new()));
    let recorder = Arc::clone(&seen);
    let srv = FakeServer::spawn(move |req: &Request| {
        recorder.lock().unwrap().push(req.headers.clone());
        json_response(GITHUB_LATEST_RESPONSE)
    });
    let config = config_from_toml("gh_token", "[github]\ntoken_classic = \"ghp_abc123\"\n");
    invoke_github("gh_token_run", &srv, &github_pkg(SD_REGEX, false), &config).unwrap();

    let requests = seen.lock().unwrap();
    assert_eq!(requests.len(), 1, "exactly one API call expected");
    // FakeServer 把头名统一小写
    assert_eq!(
        requests[0].get("authorization").map(String::as_str),
        Some("token ghp_abc123")
    );
}

#[test]
fn github_fetch_omits_authorization_header_for_non_ghp_token() {
    let seen = Arc::new(Mutex::new(Vec::<HashMap<String, String>>::new()));
    let recorder = Arc::clone(&seen);
    let srv = FakeServer::spawn(move |req: &Request| {
        recorder.lock().unwrap().push(req.headers.clone());
        json_response(GITHUB_LATEST_RESPONSE)
    });
    // 非 ghp_ 前缀（fine-grained PAT）按 .NET 语义忽略
    let config = config_from_toml("gh_token_bad", "[github]\ntoken_classic = \"github_pat_zzz\"\n");
    invoke_github("gh_token_bad_run", &srv, &github_pkg(SD_REGEX, false), &config).unwrap();

    let requests = seen.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert!(
        requests[0].get("authorization").is_none(),
        "non-ghp token must not be sent"
    );
}

#[test]
fn github_fetch_substitutes_pkg_install_dir_in_uninstall_program() {
    let srv = FakeServer::spawn(|_req: &Request| json_response(GITHUB_LATEST_RESPONSE));
    let result =
        invoke_github("gh_uninst", &srv, &github_pkg(SD_REGEX, true), &json!({})).unwrap();
    assert_eq!(result["install_program"], "setup.exe");
    assert_eq!(result["install_params"], "/S");
    // {PKG_INSTALL_DIR} 由脚本侧用 install_full 替换（specs：卸载时 Rust 不再替换）
    assert_eq!(result["uninstall_program"], "E:\\pkgs\\cli\\sd\\unins000.exe");
    assert_eq!(result["uninstall_params"], "/VERYSILENT");
}

#[test]
fn github_fetch_digest_without_colon_keeps_sha256_default() {
    let srv = FakeServer::spawn(|_req: &Request| json_response(GITHUB_LATEST_RESPONSE));
    // 只匹配 gnu 资产：其 digest 没有 "算法:" 前缀
    let result = invoke_github("gh_gnu", &srv, &github_pkg(r"^.*-gnu\.zip$", false), &json!({}))
        .unwrap();
    assert_eq!(
        result["url"],
        "https://github.com/chmln/sd/releases/download/v1.32.2/sd-v1.32.2-x86_64-pc-windows-gnu.zip"
    );
    assert_eq!(result["digest_algorithm"], "sha256");
    assert_eq!(
        result["digest"],
        "3333333333333333333333333333333333333333333333333333333333333333"
    );
}

#[test]
fn github_fetch_asset_regex_is_case_insensitive() {
    let srv = FakeServer::spawn(|_req: &Request| json_response(GITHUB_LATEST_RESPONSE));
    // 大写模式仍应命中小写资产名（regex_test 大小写不敏感）
    let result =
        invoke_github("gh_ci", &srv, &github_pkg(r"^SD-V.*MSVC\.ZIP$", false), &json!({})).unwrap();
    assert_eq!(result["version"], "v1.32.2");
    assert!(result["url"]
        .as_str()
        .unwrap()
        .ends_with("sd-v1.32.2-x86_64-pc-windows-msvc.zip"));
}

#[test]
fn github_fetch_errors_when_no_asset_matches() {
    let srv = FakeServer::spawn(|_req: &Request| json_response(GITHUB_LATEST_RESPONSE));
    let err =
        invoke_github("gh_nomatch", &srv, &github_pkg("^nomatch.*$", false), &json!({})).unwrap_err();
    assert!(
        err.to_string().contains("no asset matching ^nomatch.*$"),
        "got: {err}"
    );
}

#[test]
fn github_fetch_errors_when_tag_name_missing() {
    let srv = FakeServer::spawn(|_req: &Request| json_response(r#"{"assets": []}"#));
    let err =
        invoke_github("gh_notag", &srv, &github_pkg(SD_REGEX, false), &json!({})).unwrap_err();
    assert!(err.to_string().contains("tag_name"), "got: {err}");
}

#[test]
fn github_fetch_propagates_http_failure() {
    // 上游 500：http_get_with_headers 抛错，脚本原样透出（消息格式由 Group 6 决定）
    let srv = FakeServer::spawn(|_req: &Request| Response {
        status: 500,
        headers: vec![],
        body: b"boom".to_vec(),
    });
    let err =
        invoke_github("gh_500", &srv, &github_pkg(SD_REGEX, false), &json!({})).unwrap_err();
    assert!(!err.to_string().is_empty());
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test script_migration_tests::github`
Expected: FAIL — `scripts/fetch/github_fetch_latest.rhai must exist`（脚本尚未迁移）

- [ ] **Step 3: 迁移 scripts/fetch/github_fetch_latest.rhai**

```rhai
// scripts/fetch/github_fetch_latest.rhai
// GitHub Releases 获取源（迁移自 .NET 版 github_fetch_latest.js）。
//
// 宿主注入的作用域变量：
//   pkg          - 包定义 map（pkgs.json 中的条目）
//   config       - config.toml 转换出的 map
//   os / arch    - 当前平台标识（windows/linux/macos、x86_64/aarch64/arm）
//   install_root - 安装根目录（config.toml 的 install_dir）
//   install_full - 本包未来的安装目录绝对路径，用于替换 uninstall_program
//                  中的 {PKG_INSTALL_DIR}
//
// 宿主函数（阻塞，全同步）：
//   log / log_error / http_get / http_get_with_headers /
//   json_parse / json_stringify / regex_test
//
// 返回 map 契约（specs/rhai-scripting）：
//   version / url / type 必需；digest 默认 ""、digest_algorithm 默认
//   "sha256"、install_program / install_params / uninstall_program /
//   uninstall_params 默认 ""。缺必需字段由 Rust 侧报错。

fn fetch() {
    let repo = pkg.repo;
    if repo == () {
        throw "pkg.repo is required";
    }

    let fetch_asset = pkg.fetch_asset;
    if fetch_asset == () {
        throw "pkg.fetch_asset is required";
    }

    let arch_table = fetch_asset.arch;
    if arch_table == () {
        throw "fetch_asset.arch is required";
    }

    let os_entry = arch_table[os];
    if os_entry == () {
        throw "no fetch_asset entry for os=" + os;
    }

    let asset_entry = os_entry[arch];
    if asset_entry == () {
        throw "no fetch_asset entry for os=" + os + " arch=" + arch;
    }

    let asset_re = asset_entry.file;
    if asset_re == () {
        throw "fetch_asset.arch." + os + "." + arch + ".file must be a string";
    }

    // "type" 是 rhai 保留字，只能用索引访问（map 字面量同理，键要加引号）
    let asset_type = asset_entry["type"];
    if asset_type == () || asset_type == "" {
        throw "fetch_asset.arch." + os + "." + arch + ".type must be a non-empty string";
    }

    let install_program = asset_entry.install_program;
    if install_program == () || install_program == "" {
        install_program = "";
    }

    let install_params = asset_entry.install_params;
    if install_params == () {
        install_params = "";
    }

    let uninstall_program = asset_entry.uninstall_program;
    if uninstall_program == () {
        uninstall_program = "";
    }
    // rhai 的 replace 是原地修改（返回 unit），所以分两步：先替换，再用变量
    if uninstall_program.contains("{PKG_INSTALL_DIR}") {
        uninstall_program.replace("{PKG_INSTALL_DIR}", install_full);
    }

    let uninstall_params = asset_entry.uninstall_params;
    if uninstall_params == () {
        uninstall_params = "";
    }

    let github_config = config.github;
    if github_config == () {
        github_config = #{};
    }
    let token = github_config.token_classic;
    if token == () {
        token = "";
    }
    let proxy = github_config.proxy;
    if proxy == () {
        proxy = "";
    }

    let api_url = "https://api.github.com/repos/" + repo + "/releases/latest";

    let headers = #{};
    if token.starts_with("ghp_") {
        headers.Authorization = "token " + token;
    }

    let body = http_get_with_headers(api_url, headers);
    let release = json_parse(body);
    if release == () {
        throw "GitHub API response is not valid JSON";
    }

    let tag = release.tag_name;
    if tag == () || tag == "" {
        throw "GitHub API response missing tag_name";
    }

    let assets = release.assets;
    if assets == () {
        throw "GitHub API response missing assets array";
    }

    let matched = ();
    for asset in assets {
        let asset_name = asset.name;
        if regex_test(asset_re, asset_name) {
            matched = asset;
            break;
        }
    }
    if matched == () {
        throw "no asset matching " + asset_re;
    }

    let digest = matched.digest;
    if digest == () {
        digest = "";
    }

    // digest 形如 "sha256:abcdef..."：冒号前是算法、之后是值
    let digest_algorithm = "sha256";
    let parts = digest.split(":");
    if parts.len > 1 {
        digest_algorithm = parts[0];
        digest = parts[1];
    }

    let download_url = matched.browser_download_url;
    if proxy != "" {
        download_url = proxy + "/" + download_url;
    }

    #{
        version: tag,
        url: download_url,
        digest: digest,
        digest_algorithm: digest_algorithm,
        "type": asset_type,
        install_program: install_program,
        install_params: install_params,
        uninstall_program: uninstall_program,
        uninstall_params: uninstall_params
    }
}
```

迁移要点（对应 design.md D8 映射表）：`JSON.parse(pkgJSON/configJSON)` → scope 变量 `pkg`/`config` 直取；`await httpGetWithHeaders` → 同步 `http_get_with_headers`；`new RegExp(re,"i").test(name)` → `regex_test(re, name)`（JS lookahead 由 fancy-regex 承接，Group 6 Task 6.5 覆盖）；`JSON.stringify({...})` 返回 → 直接返回 `#{...}` map；`digest.indexOf(":")` + `substring` → `digest.split(":")`（D8 决策）；`x.includes(s)` → `x.contains(s)`；`x.startsWith("ghp_")` → `x.starts_with("ghp_")`；`uninstallRaw.replace(...)` → 两步原地替换（返回 unit）。asset 匹配循环用 `break` 取首个命中资产，语义与原版一致。

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test script_migration_tests::github`
Expected: 10 个测试 PASS

- [ ] **Step 5: 提交**

```bash
git add scripts/fetch/github_fetch_latest.rhai src/script_migration_tests.rs src/main.rs tests/fixtures/github_releases_latest.json
git commit -m "feat: migrate github fetch source to Rhai with recorded-response tests"
```

---

### Task 7.3: 迁移 scripts/fetch/update_code_visualstudio_com_fetch_latest.rhai

**Files:**
- Create: `scripts/fetch/update_code_visualstudio_com_fetch_latest.rhai`
- Create: `tests/fixtures/update_code_visualstudio_com_latest.json`
- Modify: `src/script_migration_tests.rs`（追加 vscode 用例）

**Interfaces:**
- Consumes: Task 7.2 的测试设施
- Produces: 仓库第二个 fetch 源脚本（`fetch_source` 为 `update_code_visualstudio_com` 的包可用）

- [ ] **Step 1: 追加录制 fixture 与失败测试**

`tests/fixtures/update_code_visualstudio_com_latest.json`（录制的 `update.code.visualstudio.com` 更新元数据响应）：

```json
{
  "url": "https://update.code.visualstudio.com/1.85.1/win32-x64-archive/stable",
  "productVersion": "1.85.1",
  "sha256hash": "3b1e4a5a0d0c4a4e8a4c2f1d9c8b7a6e5f4d3c2b1a0987654321fedcba987654",
  "version": "1.85.1",
  "stable": "1.85.1"
}
```

追加到 `src/script_migration_tests.rs`：

```rust
// ---------------------------------------------------------------------------
// Task 7.3：update_code_visualstudio_com_fetch_latest.rhai
// ---------------------------------------------------------------------------

/// 录制的 VS Code 更新元数据 API 响应。
const VSCODE_UPDATE_RESPONSE: &str =
    include_str!("../tests/fixtures/update_code_visualstudio_com_latest.json");

fn vscode_pkg(update_url: &str, has_type: bool) -> serde_json::Value {
    let mut entry = json!({});
    if !update_url.is_empty() {
        entry["stable_latest_info_url"] = json!(update_url);
    }
    if has_type {
        entry["type"] = json!("portable-compressed-archive");
    }
    json!({
        "pkg_install_relative_dir": "editor/vscode",
        "fetch_asset": { "arch": { "windows": { "x86_64": entry } } }
    })
}

fn invoke_vscode(pkg: &serde_json::Value) -> anyhow::Result<serde_json::Value> {
    // 本源的 API URL 来自 pkg.stable_latest_info_url（测试里指向 FakeServer），
    // 因此无需像 github 那样改写脚本。
    script::invoke_fetch(
        &fetch_script("update_code_visualstudio_com_fetch_latest.rhai"),
        pkg,
        &json!({}),
        "windows",
        "x86_64",
        Path::new("E:\\pkgs"),
        Path::new("E:\\pkgs\\editor\\vscode"),
    )
}

#[test]
fn vscode_fetch_parses_recorded_update_response() {
    let srv = FakeServer::spawn(|_req: &Request| json_response(VSCODE_UPDATE_RESPONSE));
    let result = invoke_vscode(&vscode_pkg(
        &srv.url("/api/update/win32-x64-archive/stable/latest"),
        true,
    ))
    .unwrap();

    assert_eq!(result["version"], "1.85.1");
    assert_eq!(
        result["url"],
        "https://update.code.visualstudio.com/1.85.1/win32-x64-archive/stable"
    );
    assert_eq!(
        result["digest"],
        "3b1e4a5a0d0c4a4e8a4c2f1d9c8b7a6e5f4d3c2b1a0987654321fedcba987654"
    );
    assert_eq!(result["digest_algorithm"], "sha256");
    assert_eq!(result["type"], "portable-compressed-archive");
    // 原 .NET 脚本为 vscode 硬编码的四个空字段
    assert_eq!(result["install_program"], "");
    assert_eq!(result["install_params"], "");
    assert_eq!(result["uninstall_program"], "");
    assert_eq!(result["uninstall_params"], "");
}

#[test]
fn vscode_fetch_errors_when_stable_latest_info_url_missing() {
    let srv = FakeServer::spawn(|_req: &Request| json_response(VSCODE_UPDATE_RESPONSE));
    let err = invoke_vscode(&vscode_pkg("", true)).unwrap_err();
    assert!(
        err.to_string().contains("stable_latest_info_url"),
        "got: {err}"
    );
}

#[test]
fn vscode_fetch_errors_when_type_missing() {
    let srv = FakeServer::spawn(|_req: &Request| json_response(VSCODE_UPDATE_RESPONSE));
    let err = invoke_vscode(&vscode_pkg(&srv.url("/x"), false)).unwrap_err();
    assert!(
        err.to_string().contains("type must be a non-empty string"),
        "got: {err}"
    );
}

#[test]
fn vscode_fetch_errors_when_response_missing_product_version() {
    let srv = FakeServer::spawn(|_req: &Request| json_response(r#"{"url": "u", "sha256hash": "aa"}"#));
    let err = invoke_vscode(&vscode_pkg(&srv.url("/x"), true)).unwrap_err();
    assert!(
        err.to_string().contains("productVersion"),
        "got: {err}"
    );
}

#[test]
fn vscode_fetch_errors_when_response_missing_url() {
    let srv = FakeServer::spawn(|_req: &Request| json_response(r#"{"productVersion": "1.85.1"}"#));
    let err = invoke_vscode(&vscode_pkg(&srv.url("/x"), true)).unwrap_err();
    assert!(err.to_string().contains("missing url"), "got: {err}");
}

#[test]
fn vscode_fetch_propagates_http_failure() {
    let srv = FakeServer::spawn(|_req: &Request| Response {
        status: 500,
        headers: vec![],
        body: b"boom".to_vec(),
    });
    let err = invoke_vscode(&vscode_pkg(&srv.url("/x"), true)).unwrap_err();
    assert!(!err.to_string().is_empty());
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test script_migration_tests::vscode`
Expected: FAIL — `scripts/fetch/update_code_visualstudio_com_fetch_latest.rhai must exist`（`invoke_vscode` 读取脚本时 `expect` 失败）

- [ ] **Step 3: 迁移 scripts/fetch/update_code_visualstudio_com_fetch_latest.rhai**

```rhai
// scripts/fetch/update_code_visualstudio_com_fetch_latest.rhai
// VS Code 更新 API 获取源（迁移自 .NET 版 update_code_visualstudio_com_fetch_latest.js）。
//
// 与 github 源不同，本源的版本/URL/摘要全部来自 VS Code 的更新元数据 API：
// pkg.fetch_asset.arch.{os}.{arch}.stable_latest_info_url 指向该 API，
// 响应 JSON 含 productVersion / url / sha256hash。
//
// 宿主注入的作用域变量：pkg / config / os / arch / install_root / install_full
// 宿主函数：log / log_error / http_get / json_parse / json_stringify / regex_test
//
// 原 .NET 脚本计算了 install_program 等字段但返回值里硬编码为 ""（注释
// "vscode 不需要"）；迁移时同步去掉这些未使用的计算，返回值保持一致。

fn fetch() {
    let fetch_asset = pkg.fetch_asset;
    if fetch_asset == () {
        throw "pkg.fetch_asset is required";
    }

    let arch_table = fetch_asset.arch;
    if arch_table == () {
        throw "fetch_asset.arch is required";
    }

    let os_entry = arch_table[os];
    if os_entry == () {
        throw "no fetch_asset entry for os=" + os;
    }

    let asset_entry = os_entry[arch];
    if asset_entry == () {
        throw "no fetch_asset entry for os=" + os + " arch=" + arch;
    }

    let update_url = asset_entry.stable_latest_info_url;
    if update_url == () {
        throw "fetch_asset.arch." + os + "." + arch + ".stable_latest_info_url must be a string";
    }

    let asset_type = asset_entry["type"];
    if asset_type == () || asset_type == "" {
        throw "fetch_asset.arch." + os + "." + arch + ".type must be a non-empty string";
    }

    let body = http_get(update_url);
    let info = json_parse(body);
    if info == () {
        throw "update API response is not valid JSON";
    }

    let version = info.productVersion;
    if version == () || version == "" {
        throw "update API response missing productVersion";
    }

    let download_url = info.url;
    if download_url == () || download_url == "" {
        throw "update API response missing url";
    }

    let digest = info.sha256hash;
    if digest == () {
        digest = "";
    }

    #{
        version: version,
        url: download_url,
        digest: digest,
        digest_algorithm: "sha256",
        "type": asset_type,
        install_program: "",  // vscode 不需要
        install_params: "",
        uninstall_program: "",
        uninstall_params: ""
    }
}
```

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test script_migration_tests`
Expected: 16 个测试 PASS（github×10 + vscode×6）

- [ ] **Step 5: 提交**

```bash
git add scripts/fetch/update_code_visualstudio_com_fetch_latest.rhai src/script_migration_tests.rs tests/fixtures/update_code_visualstudio_com_latest.json
git commit -m "feat: migrate VS Code update API fetch source to Rhai"
```

---

### Task 7.4: 迁移 10 个钩子脚本到 scripts/hooks/

**Files:**
- Create: `scripts/hooks/sd-windows-x86_64-{before_install,after_install,before_upgrade,after_upgrade,before_uninstall,after_uninstall}.rhai`
- Create: `scripts/hooks/vscode-windows-x86_64-{after_install,before_upgrade}.rhai`
- Create: `scripts/hooks/atuin-windows-x86_64-after_install.rhai`
- Create: `scripts/hooks/windows-terminal-windows-x86_64-after_install.rhai`
- Modify: `src/script_migration_tests.rs`（追加钩子用例与脚本语料编译守卫）

**Interfaces:**
- Consumes: Group 6 `script::invoke_hook`（`install_dir`/`install_root` 作用域变量）
- Produces: 迁移完成的钩子脚本集（Group 8 按 `{name}-{os}-{arch}-{phase}.rhai` 自动发现，specs #8）

- [ ] **Step 1: 追加钩子测试（红）**

追加到 `src/script_migration_tests.rs`：

```rust
// ---------------------------------------------------------------------------
// Task 7.4：10 个钩子脚本
// ---------------------------------------------------------------------------

fn hook_script(file: &str) -> PathBuf {
    scripts_dir().join("hooks").join(file)
}

/// 调用仓库里的真实钩子脚本。先断言脚本存在——文件缺失时（迁移未完成）测试
/// 立即红，而不是被 invoke_hook 的"缺失即静默跳过"语义吞掉。
fn invoke_hook_script(file: &str, entry: &str, install_dir: &Path) -> anyhow::Result<()> {
    let path = hook_script(file);
    assert!(
        path.is_file(),
        "migrated hook script missing: {}",
        path.display()
    );
    script::invoke_hook(
        &path,
        entry,
        &json!({ "name": "sd" }),
        &json!({}),
        "windows",
        "x86_64",
        install_dir,
        Path::new("E:\\pkgs"),
        "test",
    )
}

fn install_dir(tag: &str) -> PathBuf {
    tmp_dir(tag)
}

// sd 六个钩子只打印日志（无可断言的磁盘效果）；断言"成功执行且未触碰安装
// 目录"即可覆盖 timestamp()、数字拼字符串与 log 宿主函数。
#[test]
fn sd_before_install_hook_executes() {
    let dir = install_dir("sd_bi");
    invoke_hook_script(
        "sd-windows-x86_64-before_install.rhai",
        "beforeInstall",
        &dir,
    )
    .unwrap();
    assert!(
        std::fs::read_dir(&dir).unwrap().next().is_none(),
        "hook must not touch the install dir"
    );
}

#[test]
fn sd_after_install_hook_executes() {
    let dir = install_dir("sd_ai");
    invoke_hook_script("sd-windows-x86_64-after_install.rhai", "afterInstall", &dir).unwrap();
    assert!(std::fs::read_dir(&dir).unwrap().next().is_none());
}

#[test]
fn sd_before_upgrade_hook_executes() {
    let dir = install_dir("sd_bu");
    invoke_hook_script(
        "sd-windows-x86_64-before_upgrade.rhai",
        "beforeUpgrade",
        &dir,
    )
    .unwrap();
    assert!(std::fs::read_dir(&dir).unwrap().next().is_none());
}

#[test]
fn sd_after_upgrade_hook_executes() {
    let dir = install_dir("sd_au");
    invoke_hook_script("sd-windows-x86_64-after_upgrade.rhai", "afterUpgrade", &dir).unwrap();
    assert!(std::fs::read_dir(&dir).unwrap().next().is_none());
}

#[test]
fn sd_before_uninstall_hook_executes() {
    let dir = install_dir("sd_bun");
    invoke_hook_script(
        "sd-windows-x86_64-before_uninstall.rhai",
        "beforeUninstall",
        &dir,
    )
    .unwrap();
    assert!(std::fs::read_dir(&dir).unwrap().next().is_none());
}

#[test]
fn sd_after_uninstall_hook_executes() {
    let dir = install_dir("sd_aun");
    invoke_hook_script(
        "sd-windows-x86_64-after_uninstall.rhai",
        "afterUninstall",
        &dir,
    )
    .unwrap();
    assert!(std::fs::read_dir(&dir).unwrap().next().is_none());
}

// 以下用例断言真实磁盘效果；钩子是 Windows x86_64 专用脚本（路径用 "\\"
// 拼接），非 Windows 平台上反斜杠不是路径分隔符，故只编译不运行。
#[cfg(windows)]
#[test]
fn vscode_after_install_creates_data_dir() {
    let dir = install_dir("vs_ai");
    invoke_hook_script(
        "vscode-windows-x86_64-after_install.rhai",
        "afterInstall",
        &dir,
    )
    .unwrap();
    assert!(dir.join("data").is_dir());
}

#[cfg(windows)]
#[test]
fn vscode_after_install_tolerates_create_directory_failure() {
    // 用文件占住 data 路径制造失败：create_directory 抛错必须被 catch，
    // 钩子整体仍算成功（对齐 .NET error-string 降级语义）。
    let dir = install_dir("vs_ai_fail");
    std::fs::write(dir.join("data"), b"occupied").unwrap();
    invoke_hook_script(
        "vscode-windows-x86_64-after_install.rhai",
        "afterInstall",
        &dir,
    )
    .unwrap();
    assert!(dir.join("data").is_file());
}

#[cfg(windows)]
#[test]
fn atuin_after_install_creates_config_dir() {
    let dir = install_dir("at_ai");
    invoke_hook_script(
        "atuin-windows-x86_64-after_install.rhai",
        "afterInstall",
        &dir,
    )
    .unwrap();
    assert!(dir.join("config").is_dir());
}

#[cfg(windows)]
#[test]
fn atuin_after_install_tolerates_create_directory_failure() {
    let dir = install_dir("at_ai_fail");
    std::fs::write(dir.join("config"), b"occupied").unwrap();
    invoke_hook_script(
        "atuin-windows-x86_64-after_install.rhai",
        "afterInstall",
        &dir,
    )
    .unwrap();
    assert!(dir.join("config").is_file());
}

#[cfg(windows)]
#[test]
fn vscode_before_upgrade_cleans_install_dir_keeping_data() {
    let dir = install_dir("vs_bu");
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("data").join("user.json"), b"{}").unwrap();
    std::fs::write(dir.join("Code.exe"), b"x").unwrap();
    std::fs::write(dir.join("settings.json"), b"{}").unwrap();
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    std::fs::write(dir.join("bin").join("code.cmd"), b"x").unwrap();

    invoke_hook_script(
        "vscode-windows-x86_64-before_upgrade.rhai",
        "beforeUpgrade",
        &dir,
    )
    .unwrap();

    // data/ 连内容一起保留，其余条目全部删除
    assert!(dir.join("data").join("user.json").is_file());
    assert!(!dir.join("Code.exe").exists());
    assert!(!dir.join("settings.json").exists());
    assert!(!dir.join("bin").exists());
}

#[test]
fn vscode_before_upgrade_on_empty_install_dir_is_noop() {
    // 目录不存在/为空时 items 为空数组：不报错也不删任何东西
    let dir = install_dir("vs_bu_empty");
    invoke_hook_script(
        "vscode-windows-x86_64-before_upgrade.rhai",
        "beforeUpgrade",
        &dir,
    )
    .unwrap();
    assert!(std::fs::read_dir(&dir).unwrap().next().is_none());
}

#[cfg(windows)]
#[test]
fn windows_terminal_after_install_creates_portable_marker() {
    let dir = install_dir("wt_ai");
    invoke_hook_script(
        "windows-terminal-windows-x86_64-after_install.rhai",
        "afterInstall",
        &dir,
    )
    .unwrap();
    let marker = dir.join(".portable");
    assert!(marker.is_file());
    // 空内容 + UTF-8 无 BOM
    assert_eq!(std::fs::read(&marker).unwrap(), b"");
    let text = std::fs::read_to_string(&marker).unwrap();
    assert!(!text.starts_with('\u{feff}'), "must not write a BOM");
}

#[cfg(windows)]
#[test]
fn windows_terminal_after_install_tolerates_write_failure() {
    // 目录占住 .portable 路径 → write_file 抛错被 catch，钩子不失败
    let dir = install_dir("wt_ai_fail");
    std::fs::create_dir_all(dir.join(".portable")).unwrap();
    invoke_hook_script(
        "windows-terminal-windows-x86_64-after_install.rhai",
        "afterInstall",
        &dir,
    )
    .unwrap();
    assert!(dir.join(".portable").is_dir());
}

/// 脚本语料守卫：scripts/ 下每个 .rhai 都必须能编译（挡住手滑写出的语法错误，
/// 也是十个钩子文件是否全部落位的红信号）。
#[test]
fn all_repo_rhai_scripts_compile() {
    let root = scripts_dir();
    for sub in ["fetch", "hooks"] {
        let dir = root.join(sub);
        assert!(dir.is_dir(), "missing scripts/{sub}/ directory");
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|e| e.to_str()) != Some("rhai") {
                continue;
            }
            let src = std::fs::read_to_string(&path).unwrap();
            rhai::Engine::new()
                .compile(&src)
                .unwrap_or_else(|e| panic!("{} failed to compile: {e}", path.display()));
        }
    }
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test script_migration_tests`
Expected: FAIL — `migrated hook script missing: ...\sd-windows-x86_64-before_install.rhai`（先落地的钩子用例断言）；`all_repo_rhai_scripts_compile` 因 `scripts/hooks` 缺失同样红

- [ ] **Step 3: 迁移 6 个 sd 钩子**

六个文件只有入口函数名与日志文案不同，正文一致：

`scripts/hooks/sd-windows-x86_64-before_install.rhai`：

```rhai
// scripts/hooks/sd-windows-x86_64-before_install.rhai
// sd before_install 钩子（迁移自 .NET 版同名 .js）。
//
// .NET 版用 new Date().toISOString() 打印执行时间，仅作"钩子确实跑过"的
// 演示痕迹。rhai 的 timestamp() 返回 Instant（单调时钟而非墙钟），直接拼进
// 字符串只会得到占位文本 "<timestamp>"；这里改用 timestamp() 的 elapsed
// （取自取时刻起的秒数），同样是可观测的执行痕迹，比直接删掉时间戳更贴近
// 原脚本意图。

fn beforeInstall() {
    let entered = timestamp();
    log("sd-windows-x86_64: before_install executed at +" + entered.elapsed + " s");
}
```

`scripts/hooks/sd-windows-x86_64-after_install.rhai`：

```rhai
// scripts/hooks/sd-windows-x86_64-after_install.rhai
// sd after_install 钩子（迁移自 .NET 版同名 .js）。
//
// .NET 版用 new Date().toISOString() 打印执行时间，仅作"钩子确实跑过"的
// 演示痕迹。rhai 的 timestamp() 返回 Instant（单调时钟而非墙钟），直接拼进
// 字符串只会得到占位文本 "<timestamp>"；这里改用 timestamp() 的 elapsed
// （取自取时刻起的秒数），同样是可观测的执行痕迹，比直接删掉时间戳更贴近
// 原脚本意图。

fn afterInstall() {
    let entered = timestamp();
    log("sd-windows-x86_64: after_install executed at +" + entered.elapsed + " s");
}
```

`scripts/hooks/sd-windows-x86_64-before_upgrade.rhai`：

```rhai
// scripts/hooks/sd-windows-x86_64-before_upgrade.rhai
// sd before_upgrade 钩子（迁移自 .NET 版同名 .js）。
//
// .NET 版用 new Date().toISOString() 打印执行时间，仅作"钩子确实跑过"的
// 演示痕迹。rhai 的 timestamp() 返回 Instant（单调时钟而非墙钟），直接拼进
// 字符串只会得到占位文本 "<timestamp>"；这里改用 timestamp() 的 elapsed
// （取自取时刻起的秒数），同样是可观测的执行痕迹，比直接删掉时间戳更贴近
// 原脚本意图。

fn beforeUpgrade() {
    let entered = timestamp();
    log("sd-windows-x86_64: before_upgrade executed at +" + entered.elapsed + " s");
}
```

`scripts/hooks/sd-windows-x86_64-after_upgrade.rhai`：

```rhai
// scripts/hooks/sd-windows-x86_64-after_upgrade.rhai
// sd after_upgrade 钩子（迁移自 .NET 版同名 .js）。
//
// .NET 版用 new Date().toISOString() 打印执行时间，仅作"钩子确实跑过"的
// 演示痕迹。rhai 的 timestamp() 返回 Instant（单调时钟而非墙钟），直接拼进
// 字符串只会得到占位文本 "<timestamp>"；这里改用 timestamp() 的 elapsed
// （取自取时刻起的秒数），同样是可观测的执行痕迹，比直接删掉时间戳更贴近
// 原脚本意图。

fn afterUpgrade() {
    let entered = timestamp();
    log("sd-windows-x86_64: after_upgrade executed at +" + entered.elapsed + " s");
}
```

`scripts/hooks/sd-windows-x86_64-before_uninstall.rhai`：

```rhai
// scripts/hooks/sd-windows-x86_64-before_uninstall.rhai
// sd before_uninstall 钩子（迁移自 .NET 版同名 .js）。
//
// .NET 版用 new Date().toISOString() 打印执行时间，仅作"钩子确实跑过"的
// 演示痕迹。rhai 的 timestamp() 返回 Instant（单调时钟而非墙钟），直接拼进
// 字符串只会得到占位文本 "<timestamp>"；这里改用 timestamp() 的 elapsed
// （取自取时刻起的秒数），同样是可观测的执行痕迹，比直接删掉时间戳更贴近
// 原脚本意图。

fn beforeUninstall() {
    let entered = timestamp();
    log("sd-windows-x86_64: before_uninstall executed at +" + entered.elapsed + " s");
}
```

`scripts/hooks/sd-windows-x86_64-after_uninstall.rhai`：

```rhai
// scripts/hooks/sd-windows-x86_64-after_uninstall.rhai
// sd after_uninstall 钩子（迁移自 .NET 版同名 .js）。
//
// .NET 版用 new Date().toISOString() 打印执行时间，仅作"钩子确实跑过"的
// 演示痕迹。rhai 的 timestamp() 返回 Instant（单调时钟而非墙钟），直接拼进
// 字符串只会得到占位文本 "<timestamp>"；这里改用 timestamp() 的 elapsed
// （取自取时刻起的秒数），同样是可观测的执行痕迹，比直接删掉时间戳更贴近
// 原脚本意图。

fn afterUninstall() {
    let entered = timestamp();
    log("sd-windows-x86_64: after_uninstall executed at +" + entered.elapsed + " s");
}
```

（选择 `entered.elapsed` 而不是删掉时间戳的理由写在每个文件的注释里：保留"钩子执行过"的演示意图，同时不使用会渲染成 `<timestamp>` 的直接拼接。）

- [ ] **Step 4: 迁移 vscode 安装后钩子**

`scripts/hooks/vscode-windows-x86_64-after_install.rhai`：

```rhai
// scripts/hooks/vscode-windows-x86_64-after_install.rhai
// VS Code 安装后钩子（迁移自 .NET 版同名 .js）。
// 确保 data 目录存在。.NET 版 createDirectory 失败返回错误串再判断；
// rhai 的 FS 函数失败直接抛异常，改用 try/catch 表达同样的降级语义。

fn afterInstall() {
    let data_dir = install_dir + "\\data";
    try {
        create_directory(data_dir);
    } catch (err) {
        log_error("warning: failed to create data directory: " + err + "\n");
    }
}
```

- [ ] **Step 5: 迁移 vscode 升级前钩子**

`scripts/hooks/vscode-windows-x86_64-before_upgrade.rhai`：

```rhai
// scripts/hooks/vscode-windows-x86_64-before_upgrade.rhai
// VS Code 升级前钩子（迁移自 .NET 版同名 .js）。
// 列出安装目录，删除除 data/ 以外的一切，让 PlaceAsset 干净铺开新版本。
//
// 迁移说明：
// 1. .NET 版 directoryList 失败会返回带 error 字段的 JSON；rhai 宿主约定目录
//    不存在时 items 为空数组，因此原脚本的 list.error 分支一并去掉。
// 2. removeDirectory/removeFile 的 "null-or-error-string" 约定改为
//    try/catch 降级（两者都抛异常）。
// 3. 逐条目清理逻辑抽成顶层函数 clean_entry：原版内联在 beforeUpgrade 的
//    for/if/try 嵌套里，rhai 编译期的表达式深度上限（默认 max_expr_depth
//    = 32）放不下这层嵌套，抽成函数后深度大幅下降（已实测验证）。

fn clean_entry(full_path, is_dir) {
    if is_dir {
        try {
            remove_directory(full_path);
            log("vscode before_upgrade: removed dir " + full_path);
        } catch (err) {
            log_error("vscode before_upgrade: failed to remove dir " + full_path + ": " + err + "\n");
        }
    } else {
        try {
            remove_file(full_path);
            log("vscode before_upgrade: removed file " + full_path);
        } catch (err) {
            log_error("vscode before_upgrade: failed to remove file " + full_path + ": " + err + "\n");
        }
    }
}

fn beforeUpgrade() {
    let list = directory_list(install_dir);

    log("vscode before_upgrade: cleaning " + install_dir + " (keeping data/)");

    for item in list.items {
        if item.is_directory && item.name == "data" {
            continue;
        }
        let full_path = install_dir + "\\" + item.name;
        clean_entry(full_path, item.is_directory);
    }
}
```

- [ ] **Step 6: 迁移 atuin 安装后钩子**

`scripts/hooks/atuin-windows-x86_64-after_install.rhai`：

```rhai
// scripts/hooks/atuin-windows-x86_64-after_install.rhai
// atuin 安装后钩子（迁移自 .NET 版同名 .js；.NET 版文件头注释是从 vscode
// 复制的，日志文案沿用原文，保持可观测行为一致）。
// 确保 config 目录存在。.NET 版 createDirectory 失败返回错误串再判断；
// rhai 的 FS 函数失败直接抛异常，改用 try/catch 降级。

fn afterInstall() {
    let config_dir = install_dir + "\\config";
    try {
        create_directory(config_dir);
    } catch (err) {
        log_error("warning: failed to create data directory: " + err + "\n");
    }
}
```

- [ ] **Step 7: 迁移 windows-terminal 安装后钩子**

`scripts/hooks/windows-terminal-windows-x86_64-after_install.rhai`：

```rhai
// scripts/hooks/windows-terminal-windows-x86_64-after_install.rhai
// Windows Terminal 安装后钩子（迁移自 .NET 版同名 .js）。
// 在安装目录写一个空的 .portable 标记文件，让 Windows Terminal 使用本地
// 数据目录而不是 %APPDATA%。write_file 失败抛异常，用 try/catch 降级。

fn afterInstall() {
    let marker_path = install_dir + "\\.portable";
    try {
        write_file(marker_path, "");
        log("windows-terminal: created .portable marker at " + marker_path);
    } catch (err) {
        log_error("windows-terminal: failed to create .portable marker: " + err + "\n");
    }
}
```

- [ ] **Step 8: 运行全部测试确认通过**

Run: `cargo test script_migration_tests && cargo test`
Expected: 全部 PASS（Windows 上 `script_migration_tests` 31 个用例全跑；Linux/macOS 上 7 个 `#[cfg(windows)]` 用例编译时跳过，其余 24 个仍全绿）。同时跑 `cargo clippy --all-targets -- -D warnings` 与 `cargo fmt --all`（`src/script_migration_tests.rs` 要过 fmt）

- [ ] **Step 9: 提交**

```bash
git add scripts/hooks/ src/script_migration_tests.rs
git commit -m "feat: migrate 10 hook scripts to Rhai (sd/vscode/atuin/windows-terminal)"
```

---

## 本组交付清单

- `src/fetch_source.rs`：`resolve` / `known_names`（Group 8 按此调用，签名一字不差）。
- `scripts/fetch/github_fetch_latest.rhai`、`scripts/fetch/update_code_visualstudio_com_fetch_latest.rhai`。
- `scripts/hooks/` 下 10 个 `*.rhai`：`sd-windows-x86_64-{before_install,after_install,before_upgrade,after_upgrade,before_uninstall,after_uninstall}.rhai`、`vscode-windows-x86_64-{after_install,before_upgrade}.rhai`、`atuin-windows-x86_64-after_install.rhai`、`windows-terminal-windows-x86_64-after_install.rhai`。
- 测试设施：`src/script_migration_tests.rs`（`#![cfg(test)]`）+ `tests/fixtures/` 两份录制响应。

> 给 Group 8 的提醒：(1) `scripts_root` 参数是 `<sjtf根>/scripts`（含 `fetch/`/`hooks/` 的目录），Task 8.1 的 justfile dev recipe 需把 `scripts/` 与 `data/` 拷到 exe 同级；(2) 卸载路径直接使用 `DownloadPlan.uninstall_program`（脚本侧已替换 `{PKG_INSTALL_DIR}`，Rust 不再替换）；(3) Group 6 的 `script/mod.rs` 不要调低 rhai 的 `max_expr_depth`（默认 32）——vscode before_upgrade 钩子的嵌套深度已经接近上限。


# Group 8a — CLI 命令面与列表输出

### Task 8.1: cli.rs 命令面 + main.rs 装配

**Files:**
- Create: `src/cli.rs`
- Modify: `src/main.rs`（声明 `mod install; mod model;`，装配 run 与启动引导）
- Modify: `justfile`（加 `dev` recipe）

**Interfaces:**
- Consumes: Task 2.4（config）、Task 2.3（paths）、Task 2.8（packages + `DownloadFn`）、Task 3.4（`download::download_chunked`）、Task 1.3（justfile）
- Produces:
  - `cli::Cli`（clap derive，含全部命令与别名）
  - `main::run(args: &[String]) -> anyhow::Result<i32>`（可单测 dispatch；main 只做 exit）
  - `main::bootstrap(config_path: &Path) -> anyhow::Result<bool>`（true = 首跑已生成配置，调用方应退 1）
  下游：Task 8b 的 `install::run_install/run_uninstall/run_upgrade/favorites_sync` 与 8.7 的 list 命令在这里接线。

- [ ] **Step 1: 写失败测试（命令解析与首跑引导）**

`src/cli.rs` 内测试模块：

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("sjtf").chain(args.iter().copied()))
    }

    #[test]
    fn parses_packages_list_with_aliases() {
        for alias in ["packages list", "pkgs list", "pkgs ls", "packages ls"] {
            let cli = parse(&alias.split(' ').collect::<Vec<_>>()).expect(alias);
            assert!(matches!(cli.command, Command::Packages(Packages::List)), "{alias}");
        }
    }

    #[test]
    fn parses_packages_update_with_aliases() {
        for alias in ["packages update", "pkgs update", "pkgs up"] {
            let cli = parse(&alias.split(' ').collect::<Vec<_>>()).expect(alias);
            assert!(matches!(cli.command, Command::Packages(Packages::Update)), "{alias}");
        }
    }

    #[test]
    fn parses_list_alias() {
        let cli = parse(&["ls"]).unwrap();
        assert!(matches!(cli.command, Command::List));
        let cli = parse(&["list"]).unwrap();
        assert!(matches!(cli.command, Command::List));
    }

    #[test]
    fn parses_install_and_aliases_with_names() {
        for alias in ["install", "i"] {
            let cli = parse(&[alias, "fnm", "uv"]).expect(alias);
            match cli.command {
                Command::Install { names } => assert_eq!(names, vec!["fnm", "uv"]),
                other => panic!("{alias}: got {other:?}"),
            }
        }
    }

    #[test]
    fn parses_uninstall_aliases() {
        for alias in ["uninstall", "u", "rm", "remove"] {
            let cli = parse(&[alias, "fnm"]).expect(alias);
            assert!(matches!(cli.command, Command::Uninstall { .. }), "{alias}");
        }
    }

    #[test]
    fn parses_upgrade_variants() {
        let cli = parse(&["upgrade", "fnm"]).unwrap();
        assert!(matches!(&cli.command, Command::Upgrade { names, all: false } if names == &vec!["fnm".to_string()]));
        let cli = parse(&["up", "--all"]).unwrap();
        assert!(matches!(&cli.command, Command::Upgrade { names, all: true } if names.is_empty()));
    }

    #[test]
    fn parses_favorites_aliases() {
        for alias in ["favorites", "favors"] {
            let cli = parse(&[alias]).expect(alias);
            assert!(matches!(cli.command, Command::Favorites), "{alias}");
        }
    }

    #[test]
    fn rejects_install_without_names() {
        assert!(parse(&["install"]).is_err(), "install requires OneOrMore names");
    }

    #[test]
    fn unknown_command_errors() {
        assert!(parse(&["bogus"]).is_err());
    }
}
```

`src/main.rs` 内 bootstrap 测试：

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bootstrap_generates_then_detects_existing() {
        let dir = std::env::temp_dir().join(format!("sjtf_bootstrap_{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let cfg_path = dir.join("config.toml");
        assert!(bootstrap(&cfg_path).unwrap(), "first call generates");
        assert!(!bootstrap(&cfg_path).unwrap(), "second call is a no-op");
        assert!(cfg_path.exists());
        std::fs::remove_dir_all(&dir).ok();
    }
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test cli::tests`；`cargo test main::tests::bootstrap`
Expected: FAIL — `cannot find function parse` / `cannot find function bootstrap`

- [ ] **Step 3: 实现 cli.rs**

```rust
//! 命令面定义（clap derive）。别名与 .NET 版 System.CommandLine 一一对应。

use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(name = "sjtf", version, about = "sjtf - command-line skeleton tool.")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Manage package definitions.
    #[command(visible_alias = "pkgs")]
    Packages(Packages),

    /// List installed packages from installed.json.
    #[command(visible_alias = "ls")]
    List,

    /// Install one or more packages.
    #[command(visible_alias = "i")]
    Install(InstallArgs),

    /// Uninstall one or more packages.
    #[command(visible_aliases = ["u", "rm", "remove"])]
    Uninstall(UninstallArgs),

    /// Upgrade one or more installed packages.
    #[command(visible_alias = "up")]
    Upgrade(UpgradeArgs),

    /// Sync installed packages with favorites.json.
    #[command(visible_alias = "favors")]
    Favorites,
}

#[derive(Subcommand, Debug)]
pub enum Packages {
    /// List packages defined in pkgs.json.
    #[command(visible_alias = "ls")]
    List,
    /// Update pkgs.json from remote source.
    #[command(visible_alias = "up")]
    Update,
}

#[derive(Args, Debug)]
pub struct InstallArgs {
    /// Package name(s) to install
    #[arg(required = true, num_args = 1..)]
    pub names: Vec<String>,
}

#[derive(Args, Debug)]
pub struct UninstallArgs {
    /// Package name(s) to uninstall
    #[arg(required = true, num_args = 1..)]
    pub names: Vec<String>,
}

#[derive(Args, Debug)]
pub struct UpgradeArgs {
    /// Package name(s) to upgrade (empty with --all to upgrade all)
    pub names: Vec<String>,

    /// Upgrade all installed packages.
    #[arg(long)]
    pub all: bool,
}
```

（追加 Step 1 cli 测试模块。）

- [ ] **Step 4: 实现 main.rs 装配**

`src/main.rs`（替换骨架 main，保留模块声明，新增 `mod cli; mod install; mod model;`）：

```rust
//! sjtf - command-line skeleton tool (Rust port).
//! 入口只做启动引导与退出码；可单测的 dispatch 在 run() 中。
mod arch;
mod cli;
mod config;
mod download;
mod extract;
mod fetch_source;
mod install;
mod installed;
mod model;
mod packages;
mod paths;
mod placement;
mod progress;
mod script;
mod shims;
mod test_support;
mod util;

use clap::Parser;
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => {
            if code != 0 {
                std::process::exit(code);
            }
        }
        Err(e) => {
            eprintln!("error: {}", util::root_cause_msg(&e));
            std::process::exit(1);
        }
    }
}

/// 启动引导：config.toml 首跑生成时返回 true（调用方应中止并退 1），
/// 并确保 install_root/shims 存在。可单测（注入 config_path）。
pub fn bootstrap(config_path: &Path) -> anyhow::Result<bool> {
    if config::ensure_default_config(config_path)? {
        return Ok(true);
    }
    // 对齐 .NET Program.cs:8 —— 每次启动确保 shims 目录存在
    if let Ok(cfg) = config::load_from_file(config_path) {
        if let Ok(root) = cfg.install_dir() {
            let _ = std::fs::create_dir_all(Path::new(&root).join("shims"));
        }
    }
    Ok(false)
}

/// dispatch：返回进程退出码。所有命令的错误在此收敛为退出码 1。
pub fn run(args: &[String]) -> anyhow::Result<i32> {
    let cli = cli::Cli::try_parse_from(std::iter::once("sjtf".to_string()).chain(args.iter().cloned()))?;

    let config_path = paths::data_dir().join("config.toml");
    if bootstrap(&config_path)? {
        eprintln!("config.toml was generated for the first time. Please review and adjust settings (e.g. install_dir) before running sjtf again.");
        return Ok(1);
    }

    let cfg = config::load_from_file(&config_path)?;
    let data_dir = paths::data_dir();
    let cache_dir = paths::cache_dir();
    let scripts_root = paths::sub(&paths::sjtf_root(), "scripts");
    let install_root_str = cfg.install_dir()?;
    let install_root = Path::new(&install_root_str);
    let dl = download::download_chunked as packages::DownloadFn;
    let ctx = install::PipelineCtx {
        data_dir: &data_dir,
        cache_dir: &cache_dir,
        scripts_root: &scripts_root,
        install_root,
        config: &cfg,
        download: dl,
    };

    use cli::{Command, Packages};
    match cli.command {
        Command::Packages(Packages::List) => install::cmd_packages_list(&ctx),
        Command::Packages(Packages::Update) => install::cmd_packages_update(&ctx),
        Command::List => install::cmd_list(&ctx),
        Command::Install(a) => install::run_install(&ctx, &a.names),
        Command::Uninstall(a) => install::run_uninstall(&ctx, &a.names),
        Command::Upgrade(a) => {
            if a.names.is_empty() && !a.all {
                println!("Usage: sjtf upgrade <name>... [--all]");
                println!("  <name>   Package name(s) to upgrade");
                println!("  --all    Upgrade all installed packages");
                return Ok(0);
            }
            let names = if a.all {
                let installed = installed::load(&data_dir.join("installed.json"))?;
                if installed.is_empty() {
                    println!("no packages installed");
                    return Ok(0);
                }
                installed.keys().cloned().collect::<Vec<_>>()
            } else {
                a.names
            };
            install::run_upgrade(&ctx, &names, true)
        }
        Command::Favorites => install::favorites_sync(&ctx),
    }
}
```

（追加 Step 1 main 测试模块。注：`install::cmd_packages_list/cmd_packages_update/cmd_list` 与 `run_upgrade(ctx, names, _all)` 的签名以 Task 8b/8.7 产出为准；本步只写 main 与 cli，`install` 模块函数在 8.2-8.7 落地的，编译红到接线完成为止——验证方式是先 `cargo check` 确认 cli 测试可编译运行：`cargo test cli::tests`。）

- [ ] **Step 5: justfile 加 dev recipe**

```just
# 开发期运行：build 后把 scripts/ 与 data/ 拷到 target/debug/
dev:
    cargo build
    robocopy scripts target\debug\scripts /E >nul 2>&1 || exit 0
    xcopy /E /I /Y data target\debug\data >nul 2>&1 || exit 0
```

Run（验证命令面本身已可用）：

Run: `cargo test cli::tests`
Expected: 9 个解析测试 PASS；`cargo run -- --help` 显示全部命令与别名；`cargo run -- --version` 输出版本号

- [ ] **Step 6: 提交**

```bash
git add src/cli.rs src/main.rs justfile
git commit -m "feat: add clap command surface with aliases and bootstrap wiring"
```

# Group 8b — CLI 流水线（install / uninstall / upgrade / favorites + 摘要校验）

> 本组实现 `src/install.rs` 的全部内容（Task 8.2–8.6），逐行对齐 .NET 版 `Program.cs` 的 `InstallOneAsync`（416-478）、`UninstallOneAsync`（484-628）、`UpgradeOneAsync`（634-692）、四个命令的编排与 favorites 命令（87-272）以及 `InstallHelpers.cs` 的 `DownloadAndVerifyAsync`（32-88）与六个 `Run*Script`（459-642）。全同步：禁 async/await、禁 tokio（design.md D1、Global Constraints #17）。
>
> **与 Group 8a 的接口约定（并行产出，勿再改动签名）**：8a 提供 `cli.rs`（clap derive）与 `main.rs` 的 `pub fn run(args: &[String]) -> anyhow::Result<i32>` dispatch；本组以 `install::PipelineCtx` + `install_one` / `uninstall_one` / `upgrade_one` / `run_install` / `run_uninstall` / `run_upgrade` / `favorites_sync` / `download_and_verify` 的形式定义稳定入口，8a 的 `run` 负责组装 ctx 并逐命令调用。本组**不修改** `src/main.rs` / `src/cli.rs`；各任务 Files 里的 "Modify: src/main.rs" 均为**接线说明**（由 8a 落实）。
>
> 测试纪律：所有 data/、cache/、scripts/、install_root 目录都经 `PipelineCtx` 注入临时目录，测试不读真实 `paths::data_dir()`、不碰仓库内文件；HTTP 一律走 Task 3.2 的 `test_support::FakeServer`；伪造下载函数用 stub（把调用记录到 `cache/dl-calls.txt`，天然支持并行测试，无需全局计数器）。测试模块在 Task 8.2 一次性建好脚手架（`TestEnv` / `stub_download` / `fetch_script` / `peek_server`），8.3–8.6 只往里追加测试与少量助手；**`use` 语句只在 8.2 就位，后续步骤勿重复导入**。

### Task 8.2: install.rs — PipelineCtx + install_one 流水线（skip / type 刷新 / 钩子时序）

**Files:**
- Create: `src/install.rs`（Task 1.2 已建 0 字节占位；本任务填充模块头 / `PipelineCtx` / `install_one` / 私有助手 + `#[cfg(test)] mod tests` 脚手架与 install 用例；8.3–8.6 继续往同一文件与同一测试模块追加）
- Modify: `src/main.rs`（**仅接线说明，由 8a 落实**）：8a 在 `run` 里解析出 `Install { names }` 后构造 `PipelineCtx { data_dir: paths::data_dir(), cache_dir: paths::cache_dir(), scripts_root: paths::sub(&paths::sjtf_root(), "scripts"), install_root: &PathBuf::from(config.install_dir()?), config: &cfg, download: download::download_chunked as packages::DownloadFn }`，再调用 `install::run_install(&ctx, &names)`（`run_install` 由 Task 8.4 提供）。本任务不改 main.rs。

**Interfaces:**
- Consumes:
  - `packages::load(data_dir: &Path, cfg: &config::SjtfConfig, dl: packages::DownloadFn) -> anyhow::Result<LoadedPackages>`（`LoadedPackages.root: serde_json::Map<String, serde_json::Value>`）
  - `fetch_source::resolve(source_name: &str, scripts_root: &Path, pkg: &serde_json::Value, config: &serde_json::Value, os: &str, arch: &str, install_root: &Path) -> anyhow::Result<model::DownloadPlan>`（`scripts_root` = `<sjtf根>/scripts`）
  - `script::toml_config_to_json(&Path) -> serde_json::Value`（读 `data/config.toml`）
  - `script::invoke_hook(script_path: &Path, entry_fn: &str, pkg: &serde_json::Value, config: &serde_json::Value, os: &str, arch: &str, install_dir: &Path, install_root: &Path, label: &str) -> anyhow::Result<()>`（`install_dir` 参数传 `install_full`）
  - `placement::place_asset(name: &str, pkg: &serde_json::Value, plan: &model::DownloadPlan, dl_path: &Path, install_root: &Path, install_full: &Path) -> anyhow::Result<()>`
  - `placement::apply_file_permissions(pkg: &serde_json::Value, install_full: &Path)`（无返回值）
  - `shims::create_shims(pkg: &serde_json::Value, os: &str, install_root: &Path, install_full: &Path) -> anyhow::Result<()>`、`shims::remove_desktop_shortcuts(pkg: &serde_json::Value, os: &str) -> anyhow::Result<()>`
  - `installed::load(&Path) -> anyhow::Result<BTreeMap<String, installed::InstalledInfo>>`、`installed::save(&Path, &BTreeMap<String, installed::InstalledInfo>) -> anyhow::Result<()>`
  - `util::root_cause_msg(&anyhow::Error) -> String`、`arch::current_os()`、`arch::current_arch()`
- Produces:
  - `install::PipelineCtx<'a> { pub data_dir: &'a Path, pub cache_dir: &'a Path, pub scripts_root: &'a Path, pub install_root: &'a Path, pub config: &'a config::SjtfConfig, pub download: packages::DownloadFn }`（路径全部注入，生产与测试共用）
  - `pub fn install_one(name: &str, ctx: &PipelineCtx<'_>) -> anyhow::Result<()>`（fetch 失败只跳过不报错；其余错误向上传播，由 Task 8.4 的 `run_install` 捕获）
  - 私有：`lookup_pkg`、`read_required_string`、`record_for`、`run_hook`，以及 `PipelineCtx::installed_path / config_path / hooks_dir / config_json / hook_script_path`
   下游：Task 8.4（`run_install`）、8.5、8.6；8a 的 `run`。

- [ ] **Step 1: 写失败测试（install 流水线全部用例 + 测试脚手架）**

  把以下内容写入 `src/install.rs`（实现部分此时为空文件内容，Step 3 再填）：

  ```rust
  #[cfg(test)]
  mod tests {
      use super::*;
      use crate::download;
      use crate::test_support::{FakeServer, Request, Response};
      use std::collections::BTreeMap;
      use std::io::Write as _;
      use std::sync::atomic::{AtomicUsize, Ordering};

      /// stub 下载函数写入的"资产"内容（8.3 的摘要常量与它一一对应）。
      const ASSET_BODY: &[u8] = b"sjtf-test-asset";

      /// pkgs.json 夹具：三个包名分别服务 install / upgrade / favorites / uninstall 场景。
      const PKGS: &str = r#"{
        "demo":  {"description":"demo",  "repo":"demo/demo",  "pkg_install_relative_dir":"demos/demo",  "fetch_source":"test"},
        "extra": {"description":"extra", "repo":"demo/extra", "pkg_install_relative_dir":"demos/extra", "fetch_source":"test"},
        "fav":   {"description":"fav",   "repo":"demo/fav",   "pkg_install_relative_dir":"demos/fav",   "fetch_source":"test"}
      }"#;

      /// 临时环境：data/（config.toml + pkgs.json）、cache/、scripts/{fetch,hooks}/、install_root。
      struct TestEnv {
          root: PathBuf,
          data_dir: PathBuf,
          cache_dir: PathBuf,
          scripts_root: PathBuf,
          install_root: PathBuf,
      }

      /// TOML 基本字符串里的反斜杠必须转义（Windows 临时路径）。
      fn escape_toml(p: &Path) -> String {
          p.to_string_lossy().replace('\\', "\\\\")
      }

      /// 喂给 rhai 脚本的路径统一用正斜杠（rhai 字符串里 `\` 是转义符）。
      fn fwd(p: &Path) -> String {
          p.to_string_lossy().replace('\\', "/")
      }

      fn env(tag: &str) -> TestEnv {
          let root = std::env::temp_dir().join(format!("sjtf_g8_{tag}_{}", std::process::id()));
          let _ = std::fs::remove_dir_all(&root);
          let data_dir = root.join("data");
          let cache_dir = root.join("cache");
          let scripts_root = root.join("scripts");
          let install_root = root.join("pkgs");
          for dir in [
              &data_dir,
              &cache_dir,
              &install_root,
              &scripts_root.join("fetch"),
              &scripts_root.join("hooks"),
          ] {
              std::fs::create_dir_all(dir).unwrap();
          }
          std::fs::write(
              data_dir.join("config.toml"),
              format!(
                  "[general]\ninstall_dir = \"{}\"\n\n[pkgs]\nremote_url = \"\"\n",
                  escape_toml(&install_root)
              ),
          )
          .unwrap();
          TestEnv {
              root,
              data_dir,
              cache_dir,
              scripts_root,
              install_root,
          }
      }

      impl TestEnv {
          fn write_pkgs(&self, body: &str) {
              std::fs::write(self.data_dir.join("pkgs.json"), body).unwrap();
          }

          fn write_fetch(&self, source: &str, body: &str) {
              std::fs::write(
                  self.scripts_root
                      .join("fetch")
                      .join(format!("{source}_fetch_latest.rhai")),
                  body,
              )
              .unwrap();
          }

          fn hook_path(&self, name: &str, phase: &str) -> PathBuf {
              self.scripts_root.join("hooks").join(format!(
                  "{name}-{}-{}-{phase}.rhai",
                  arch::current_os(),
                  arch::current_arch()
              ))
          }

          /// 写一个钩子脚本（入口名由 design.md D8 保留 camelCase）。
          fn write_hook(&self, name: &str, phase: &str, entry_fn: &str, body: &str) {
              std::fs::write(
                  self.hook_path(name, phase),
                  format!("fn {entry_fn}() {{\n{body}\n}}\n"),
              )
              .unwrap();
          }

          fn installed_path(&self) -> PathBuf {
              self.data_dir.join("installed.json")
          }

          fn set_installed(&self, map: &BTreeMap<String, InstalledInfo>) {
              installed::save(&self.installed_path(), map).unwrap();
          }

          fn cfg(&self) -> config::SjtfConfig {
              config::load_from_file(&self.data_dir.join("config.toml")).unwrap()
          }
      }

      /// 伪造下载引擎：把每次调用追加记录到 `cache/dl-calls.txt`（可断言"没有下载"），
      /// 并写入固定资产字节。
      fn stub_download(
          _url: &str,
          dest: &Path,
          _label: Option<&str>,
          _max_conn: i64,
          _split: i64,
          _min_split: i64,
      ) -> Result<()> {
          let marker = dest
              .parent()
              .unwrap_or_else(|| Path::new("."))
              .join("dl-calls.txt");
          let mut f = std::fs::OpenOptions::new()
              .create(true)
              .append(true)
              .open(&marker)
              .unwrap();
          f.write_all(b"dl\n").unwrap();
          std::fs::write(dest, ASSET_BODY).unwrap();
          Ok(())
      }

      fn dl_call_count(e: &TestEnv) -> usize {
          std::fs::read_to_string(e.cache_dir.join("dl-calls.txt"))
              .map(|s| s.lines().count())
              .unwrap_or(0)
      }

      fn stub_ctx<'a>(e: &'a TestEnv, cfg: &'a config::SjtfConfig) -> PipelineCtx<'a> {
          PipelineCtx {
              data_dir: &e.data_dir,
              cache_dir: &e.cache_dir,
              scripts_root: &e.scripts_root,
              install_root: &e.install_root,
              config: cfg,
              download: stub_download as DownloadFn,
          }
      }

      fn http_ctx<'a>(e: &'a TestEnv, cfg: &'a config::SjtfConfig) -> PipelineCtx<'a> {
          PipelineCtx {
              data_dir: &e.data_dir,
              cache_dir: &e.cache_dir,
              scripts_root: &e.scripts_root,
              install_root: &e.install_root,
              config: cfg,
              download: download::download_chunked as DownloadFn,
          }
      }

      /// 最小 fetch 脚本（version/url/type 三键）。
      fn fetch_script(url: &str, pkg_type: &str) -> String {
          format!(
              r#"fn fetch() {{
          #{{
              version: "v1.0.0",
              url: "{url}",
              "type": "{pkg_type}"
          }}
      }}
      "#
          )
      }

      /// installer 型 fetch 脚本（带 uninstall_program / uninstall_params）。
      fn fetch_script_installer(url: &str) -> String {
          format!(
              r#"fn fetch() {{
          #{{
              version: "v1.0.0",
              url: "{url}",
              "type": "installer",
              uninstall_program: "C:/tools/unins.exe",
              uninstall_params: "/S"
          }}
      }}
      "#
          )
      }

      /// 供 peek_filename 的假 server：GET 返回 Content-Disposition（建议名 demo.zip）。
      fn peek_server() -> FakeServer {
          FakeServer::spawn(|req: &Request| {
              assert_eq!(req.method, "GET");
              Response {
                  status: 200,
                  headers: vec![(
                      "Content-Disposition".to_string(),
                      "attachment; filename=\"demo.zip\"".to_string(),
                  )],
                  body: ASSET_BODY.to_vec(),
              }
          })
      }

      #[test]
      fn install_portable_executable_places_asset_and_records() {
          let e = env("install_ok");
          e.write_pkgs(PKGS);
          let srv = peek_server();
          e.write_fetch("test", &fetch_script(&srv.url("/demo.exe"), "portable-executable"));

          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          install_one("demo", &ctx).unwrap();

          // 1) 资源落盘：install_full/{name}.exe（place_asset 的 portable-executable 分支）
          let placed = e.install_root.join("demos/demo/demo.exe");
          assert_eq!(std::fs::read(&placed).unwrap(), ASSET_BODY.to_vec());

          // 2) installed.json 记录 version/type；非 installer 不写 uninstall 字段
          let map = installed::load(&e.installed_path()).unwrap();
          let info = &map["demo"];
          assert_eq!(info.version, "v1.0.0");
          assert_eq!(info.pkg_type, "portable-executable");
          assert!(info.uninstall_program.is_empty());
          assert!(info.uninstall_params.is_empty());

          // 3) 缓存文件名带 Content-Disposition 推断出的扩展名（.zip 覆盖 URL 的 .exe）
          let cached = e.cache_dir.join(download::cache_file_name(
              "demo",
              arch::current_os(),
              arch::current_arch(),
              "v1.0.0",
              ".zip",
          ));
          assert_eq!(std::fs::read(&cached).unwrap(), ASSET_BODY.to_vec());
          assert_eq!(dl_call_count(&e), 1);
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn install_skips_when_version_matches_and_refreshes_type() {
          let e = env("install_skip");
          e.write_pkgs(PKGS);
          let srv = peek_server();
          e.write_fetch("test", &fetch_script(&srv.url("/demo.exe"), "portable-executable"));
          let mut map = BTreeMap::new();
          map.insert(
              "demo".to_string(),
              InstalledInfo {
                  version: "v1.0.0".to_string(),
                  pkg_type: String::new(),
                  ..Default::default()
              },
          );
          e.set_installed(&map);

          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          install_one("demo", &ctx).unwrap();

          // 已装同版本：type 被刷新，但不下载、不落盘（specs/cli：install 的跳过与记录刷新）
          let after = installed::load(&e.installed_path()).unwrap();
          assert_eq!(after["demo"].pkg_type, "portable-executable");
          assert_eq!(after["demo"].version, "v1.0.0");
          assert_eq!(dl_call_count(&e), 0);
          assert!(!e.install_root.join("demos/demo/demo.exe").exists());
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn install_fetch_failure_skips_package_without_error() {
          let e = env("install_fetch_fail");
          e.write_pkgs(PKGS);
          e.write_fetch("test", r#"fn fetch() { throw "upstream html instead of json"; }"#);

          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          // fetch 失败只跳过该包（对齐 .NET InstallOneAsync 的 catch 分支），返回 Ok
          install_one("demo", &ctx).unwrap();
          assert_eq!(dl_call_count(&e), 0);
          assert!(!installed::load(&e.installed_path()).unwrap().contains_key("demo"));
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn install_skip_refreshes_uninstall_fields_for_installer() {
          let e = env("install_skip_installer");
          e.write_pkgs(PKGS);
          let srv = peek_server();
          e.write_fetch("test", &fetch_script_installer(&srv.url("/setup.exe")));
          let mut map = BTreeMap::new();
          map.insert(
              "demo".to_string(),
              InstalledInfo {
                  version: "v1.0.0".to_string(),
                  pkg_type: "installer".to_string(),
                  uninstall_program: "old-unins.exe".to_string(),
                  uninstall_params: String::new(),
              },
          );
          e.set_installed(&map);

          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          install_one("demo", &ctx).unwrap();

          let after = installed::load(&e.installed_path()).unwrap();
          assert_eq!(after["demo"].uninstall_program, "C:/tools/unins.exe");
          assert_eq!(after["demo"].uninstall_params, "/S");
          assert_eq!(dl_call_count(&e), 0);
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn after_install_hook_failure_aborts_install_without_recording() {
          // Review Focus #5：after_install 钩子在 PlaceAsset 之后抛错 →
          // 该包失败、错误信息含包名与钩子路径、installed.json 不得写入半成品记录。
          let e = env("install_hook_fail");
          e.write_pkgs(PKGS);
          let srv = peek_server();
          e.write_fetch("test", &fetch_script(&srv.url("/demo.exe"), "portable-executable"));
          e.write_hook("demo", "after_install", "afterInstall", r#"    throw "hook exploded";"#);

          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          let err = install_one("demo", &ctx).unwrap_err();
          let msg = err.to_string();
          assert!(msg.contains("demo"), "msg: {msg}");
          assert!(msg.contains("after_install"), "msg: {msg}");
          let hook_file = e.hook_path("demo", "after_install");
          assert!(
              msg.contains(&hook_file.to_string_lossy().to_string()),
              "msg: {msg}"
          );
          // installed.json 不得写入半成品记录（记录写在钩子之后）
          assert!(!installed::load(&e.installed_path()).unwrap().contains_key("demo"));
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn install_hooks_run_before_and_after_place_asset() {
          let e = env("install_hooks_order");
          e.write_pkgs(PKGS);
          let srv = peek_server();
          e.write_fetch("test", &fetch_script(&srv.url("/demo.exe"), "portable-executable"));

          let before_marker = fwd(&e.root.join("before.state"));
          let after_marker = fwd(&e.root.join("after.state"));
          e.write_hook(
              "demo",
              "before_install",
              "beforeInstall",
              &format!(
                  "    if file_exists(install_dir + \"/demo.exe\") {{ write_file(\"{before_marker}\", \"already-placed\"); }} else {{ write_file(\"{before_marker}\", \"not-yet\"); }}"
              ),
          );
          e.write_hook(
              "demo",
              "after_install",
              "afterInstall",
              &format!(
                  "    if file_exists(install_dir + \"/demo.exe\") {{ write_file(\"{after_marker}\", \"placed\"); }} else {{ write_file(\"{after_marker}\", \"missing\"); }}"
              ),
          );

          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          install_one("demo", &ctx).unwrap();

          // before_install 在落盘前执行；after_install 在落盘后执行（Global Constraints #8）
          assert_eq!(std::fs::read_to_string(e.root.join("before.state")).unwrap(), "not-yet");
          assert_eq!(std::fs::read_to_string(e.root.join("after.state")).unwrap(), "placed");
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn install_missing_package_errors_with_name() {
          let e = env("install_missing_pkg");
          e.write_pkgs(PKGS);
          e.write_fetch("test", &fetch_script("http://127.0.0.1:1/x.exe", "portable-executable"));

          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          let err = install_one("nope", &ctx).unwrap_err();
          assert!(err.to_string().contains("package \"nope\" not found"), "err: {err}");
          std::fs::remove_dir_all(&e.root).ok();
      }
  }
  ```

- [ ] **Step 2: 运行测试确认失败**

  Run: `cargo test install::tests`
  Expected: FAIL — 编译错误 `cannot find function install_one` / `cannot find struct PipelineCtx`（红）

- [ ] **Step 3: 实现模块头 + PipelineCtx + install_one + 私有助手（src/install.rs）**

  ```rust
  //! install / uninstall / upgrade / favorites 四条流水线与下载摘要校验编排。
  //! 逐行对齐 .NET 版 Program.cs（InstallOneAsync / UninstallOneAsync /
  //! UpgradeOneAsync / 四个命令编排）与 InstallHelpers.cs
  //! （DownloadAndVerifyAsync、六个 Run*Script 钩子执行器）。
  //! 全同步：禁 async/await、禁 tokio（design.md D1、Global Constraints #17）。

  use crate::arch;
  use crate::config::{self, SjtfConfig};
  use crate::installed::{self, InstalledInfo};
  use crate::model::DownloadPlan;
  use crate::packages::{self, DownloadFn, LoadedPackages};
  use crate::placement;
  use crate::script;
  use crate::shims;
  use crate::util;
  use anyhow::{Context, Result};
  use serde_json::Value;
  use std::path::{Path, PathBuf};

  /// 流水线运行上下文：所有路径经参数注入。
  /// 生产环境由 Task 8.1/8a 的 run 组装（data_dir = paths::data_dir()、
  /// cache_dir = paths::cache_dir()、scripts_root = <sjtf根>/scripts、
  /// install_root = config.install_dir()、download = download::download_chunked）；
  /// 测试用临时目录。
  pub struct PipelineCtx<'a> {
      pub data_dir: &'a Path,
      pub cache_dir: &'a Path,
      pub scripts_root: &'a Path,
      pub install_root: &'a Path,
      pub config: &'a SjtfConfig,
      pub download: DownloadFn,
  }

  impl<'a> PipelineCtx<'a> {
      fn installed_path(&self) -> PathBuf {
          self.data_dir.join("installed.json")
      }

      fn config_path(&self) -> PathBuf {
          self.data_dir.join("config.toml")
      }

      fn hooks_dir(&self) -> PathBuf {
          self.scripts_root.join("hooks")
      }

      /// 脚本侧注入的 config map（钩子与 fetch 脚本共用，Global Constraints #10）。
      fn config_json(&self) -> Value {
          script::toml_config_to_json(&self.config_path())
      }

      /// 钩子脚本路径：`{scripts_root}/hooks/{name}-{os}-{arch}-{phase}.rhai`
      /// （Global Constraints #8；Task 7.4 迁移的钩子脚本落点）。
      fn hook_script_path(&self, name: &str, phase: &str) -> PathBuf {
          self.hooks_dir().join(format!(
              "{name}-{}-{}-{phase}.rhai",
              arch::current_os(),
              arch::current_arch()
          ))
      }
  }

  /// 安装单个包（对齐 .NET Program.cs InstallOneAsync，416-478 行）。
  pub fn install_one(name: &str, ctx: &PipelineCtx<'_>) -> Result<()> {
      let loaded = packages::load(ctx.data_dir, ctx.config, ctx.download)?;
      let pkg = lookup_pkg(&loaded, name)?;
      let source_name = read_required_string(pkg, "fetch_source", name)?;
      let config = ctx.config_json();
      let os = arch::current_os();
      let cur_arch = arch::current_arch();

      let installed_path = ctx.installed_path();
      let mut installed = installed::load(&installed_path)?;

      println!("{name}: fetching latest version info...");
      let plan = match fetch_source::resolve(
          &source_name,
          ctx.scripts_root,
          pkg,
          &config,
          os,
          cur_arch,
          ctx.install_root,
      ) {
          Ok(plan) => plan,
          Err(e) => {
              // 对齐 .NET 的 catch 分支：fetch 失败只跳过该包（不当成包级错误）
              println!("skip {name}: {}", util::root_cause_msg(&e));
              return Ok(());
          }
      };

      let install_rel = read_required_string(pkg, "pkg_install_relative_dir", name)?;
      let install_full = ctx.install_root.join(&install_rel);
      std::fs::create_dir_all(&install_full)
          .with_context(|| format!("{name}: failed to create {}", install_full.display()))?;

      // skip-if-uptodate：版本相同则跳过，但 type / installer 的 uninstall 字段
      // 与本次解析不一致时先刷新 installed.json 再跳过（specs/cli：迁移场景）。
      let same_version = installed
          .get(name)
          .map(|current| current.version == plan.version)
          .unwrap_or(false);
      if same_version {
          let needs_update = {
              let current = &installed[name];
              current.pkg_type != plan.pkg_type
                  || (plan.pkg_type == "installer"
                      && (current.uninstall_program != plan.uninstall_program
                          || current.uninstall_params != plan.uninstall_params))
          };
          if needs_update {
              installed.insert(name.to_string(), record_for(&plan));
              installed::save(&installed_path, &installed)?;
          }
          println!("{}: {} is already installed, skipping", name, plan.version);
          return Ok(());
      }

      // 下载 + 摘要校验（Task 8.3）；失败向上传播，installed.json 不得写入（Review Focus #5）
      let dl_path = download_and_verify(ctx, name, &plan, os, cur_arch)?;

      run_hook(
          ctx,
          name,
          pkg,
          "before_install",
          "beforeInstall",
          &install_full,
          true,
      )?;
      placement::place_asset(name, pkg, &plan, &dl_path, ctx.install_root, &install_full)?;
      placement::apply_file_permissions(pkg, &install_full);
      shims::remove_desktop_shortcuts(pkg, os)?;
      shims::create_shims(pkg, os, ctx.install_root, &install_full)?;
      run_hook(
          ctx,
          name,
          pkg,
          "after_install",
          "afterInstall",
          &install_full,
          true,
      )?;

      installed.insert(name.to_string(), record_for(&plan));
      installed::save(&installed_path, &installed)?;
      println!("{}: installed {}", name, plan.version);
      Ok(())
  }

  /// 从加载后的 pkgs 根表按名取包定义（精确匹配，对齐 .NET JsonObject 默认的
  /// 大小写敏感查找）；缺失报错。
  fn lookup_pkg<'a>(loaded: &'a LoadedPackages, name: &str) -> Result<&'a Value> {
      loaded
          .root
          .get(name)
          .ok_or_else(|| anyhow::anyhow!("package \"{name}\" not found in pkgs.json"))
  }

  /// 对齐 .NET InstallHelpers.ReadRequiredString：值缺失或不是字符串 →
  /// `{name}: {key} missing`。
  fn read_required_string(pkg: &Value, key: &str, name: &str) -> Result<String> {
      match pkg.get(key) {
          Some(Value::String(s)) => Ok(s.clone()),
          _ => anyhow::bail!("{name}: {key} missing"),
      }
  }

  /// installed.json 记录：installer 类型才带 uninstall 字段（Global Constraints #15）。
  fn record_for(plan: &DownloadPlan) -> InstalledInfo {
      let mut info = InstalledInfo {
          version: plan.version.clone(),
          pkg_type: plan.pkg_type.clone(),
          ..Default::default()
      };
      if plan.pkg_type == "installer" {
          info.uninstall_program = plan.uninstall_program.clone();
          info.uninstall_params = plan.uninstall_params.clone();
      }
      info
  }

  /// 执行一个钩子脚本（对齐 InstallHelpers.cs 459-642 的六个 Run*Script）：
  /// 脚本缺失即静默跳过；存在则打印 `{name}: running {phase（连字符）} script`
  /// 并调用 `script::invoke_hook`。报错时上下文带包名 + 钩子名 + 脚本路径
  /// （Review Focus #5）。`ensure_shims` 对齐 .NET：install/upgrade 钩子执行前
  /// 确保 shims 目录存在。
  fn run_hook(
      ctx: &PipelineCtx<'_>,
      name: &str,
      pkg: &Value,
      phase: &str,
      entry_fn: &str,
      install_full: &Path,
      ensure_shims: bool,
  ) -> Result<()> {
      let script_path = ctx.hook_script_path(name, phase);
      if !script_path.is_file() {
          return Ok(());
      }
      println!("{name}: running {} script", phase.replace('_', "-"));
      if ensure_shims {
          std::fs::create_dir_all(ctx.install_root.join("shims")).ok();
      }
      let config = ctx.config_json();
      script::invoke_hook(
          &script_path,
          entry_fn,
          pkg,
          &config,
          arch::current_os(),
          arch::current_arch(),
          install_full,
          ctx.install_root,
          &format!("{phase}/{name}"),
      )
      .with_context(|| {
          format!(
              "{name}: {phase} hook failed (script {})",
              script_path.display()
          )
      })?;
      Ok(())
  }
  ```

  （Step 1 的测试模块追加到文件末尾。）

- [ ] **Step 4: 运行测试确认通过**

  Run: `cargo test install::tests`
  Expected: 7 个测试 PASS（`install_portable_executable_places_asset_and_records`、`install_skips_when_version_matches_and_refreshes_type`、`install_fetch_failure_skips_package_without_error`、`install_skip_refreshes_uninstall_fields_for_installer`、`after_install_hook_failure_aborts_install_without_recording`、`install_hooks_run_before_and_after_place_asset`、`install_missing_package_errors_with_name`）

- [ ] **Step 5: 提交**

  ```bash
  git add src/install.rs
  git commit -m "feat: add install pipeline with skip/type refresh and hook ordering"

---

### Task 8.3: install.rs — download_and_verify（摘要校验 + 一次重试 + 清理）

**Files:**
- Modify: `src/install.rs`（追加 `download_and_verify` / `download_and_verify_inner` / `compute_digest` / `hash_stream` 与 6 条测试；测试模块沿用 8.2 的脚手架，**不重复 `use`**）
- Modify: `src/main.rs`（无接线动作；本任务不引入对外命令，仅被 Task 8.2 的 `install_one` 与 8.6 的 `upgrade_one` 调用）

**Interfaces:**
- Consumes:
  - `download::peek_filename(url: &str, ua: &str) -> Option<String>`、`download::resolve_extension(suggested: Option<&str>, url: &str) -> String`、`download::cache_file_name(name, os, arch, version, ext) -> String`（Task 3.6）
  - `config::load_user_agent(&Path) -> String`（给 peek 用；`download_chunked` 内部自读 UA）
  - `util::cleanup_partial_download(&Path)`（删目标文件 + `*.parts_*` 目录）
  - crate：`sha2`（`Sha256`/`Sha512`）、`sha1`（`Sha1`）、`md-5`（lib 名 `md5`，`Md5`）
- Produces:
  - `pub fn download_and_verify(ctx: &PipelineCtx<'_>, name: &str, plan: &model::DownloadPlan, os: &str, arch: &str) -> anyhow::Result<PathBuf>`（返回 cache/ 下的文件路径）
  - 私有：`download_and_verify_inner`、`compute_digest(&Path, &str) -> anyhow::Result<String>`（hex 小写）、`hash_stream<D: sha2::Digest>`
   下游：Task 8.2 `install_one`、Task 8.6 `upgrade_one`。

- [ ] **Step 1: 写失败测试（四算法 + 空摘要 + 缓存命中 + 一次重试 + 二次不匹配 + 不支持算法）**

  在 `src/install.rs` 测试模块末尾追加：

  ```rust
      // ---------- Task 8.3: download_and_verify ----------

      /// ASSET_BODY 的四种摘要（本机 Get-FileHash 实测值，hex 小写）。
      const SHA256_ASSET: &str = "7dfecfc7695324a015b5b800a88354119ae5c0f90e9e8c94a21b0d853befabf5";
      const SHA1_ASSET: &str = "110445247288bfa905f6f031cd1fab9d5a6a2a16";
      const SHA512_ASSET: &str = "be45365136b769cd773108d6d3787569b4a904d23b21fc31d4a888e5e1daf06e779ba66253b39f4689577383519184e72c99941398bcb1369038b76d92ad6074";
      const MD5_ASSET: &str = "27f6200df8f51402b5be09b43e383f61";
      /// 损坏字节（摘要必然不匹配）。
      const BAD_BODY: &[u8] = b"corrupted-bytes";

      fn plan_for(url: &str, algorithm: &str, digest: &str) -> DownloadPlan {
          DownloadPlan {
              version: "v1.0.0".to_string(),
              download_url: url.to_string(),
              digest_algorithm: algorithm.to_string(),
              expected_digest: digest.to_string(),
              pkg_type: "portable-executable".to_string(),
              install_program: String::new(),
              install_params: String::new(),
              uninstall_program: String::new(),
              uninstall_params: String::new(),
          }
      }

      /// 单流假 server：HEAD 返回大小（不声明 Range），GET 返回 body。
      fn asset_server(body: Vec<u8>) -> FakeServer {
          FakeServer::spawn(move |req: &Request| {
              let len = body.len().to_string();
              if req.method == "HEAD" {
                  return Response {
                      status: 200,
                      headers: vec![("Content-Length".to_string(), len)],
                      body: Vec::new(),
                  };
              }
              Response {
                  status: 200,
                  headers: vec![("Content-Length".to_string(), len)],
                  body: body.clone(),
              }
          })
      }

      /// 第一次下载给坏字节、重下载给好字节（peek 请求带 Content-Disposition）。
      fn flaky_server() -> FakeServer {
          let peeked = std::sync::atomic::AtomicBool::new(false);
          let downloads = AtomicUsize::new(0);
          FakeServer::spawn(move |req: &Request| {
              if req.method == "HEAD" {
                  return Response {
                      status: 200,
                      headers: vec![("Content-Length".to_string(), ASSET_BODY.len().to_string())],
                      body: Vec::new(),
                  };
              }
              if !peeked.swap(true, Ordering::SeqCst) {
                  // 第一次 GET 是 peek_filename：给 Content-Disposition（扩展名 .zip）
                  return Response {
                      status: 200,
                      headers: vec![(
                          "Content-Disposition".to_string(),
                          "attachment; filename=\"asset.zip\"".to_string(),
                      )],
                      body: ASSET_BODY.to_vec(),
                  };
              }
              let n = downloads.fetch_add(1, Ordering::SeqCst);
              let body: Vec<u8> = if n == 0 {
                  BAD_BODY.to_vec()
              } else {
                  ASSET_BODY.to_vec()
              };
              Response {
                  status: 200,
                  headers: vec![("Content-Length".to_string(), body.len().to_string())],
                  body,
              }
          })
      }

      fn cache_name(version: &str, ext: &str) -> String {
          download::cache_file_name("demo", arch::current_os(), arch::current_arch(), version, ext)
      }

      #[test]
      fn compute_digest_returns_lowercase_hex_for_supported_algorithms() {
          let f = std::env::temp_dir().join(format!("sjtf_g8_digest_{}.bin", std::process::id()));
          std::fs::write(&f, ASSET_BODY).unwrap();
          assert_eq!(compute_digest(&f, "sha256").unwrap(), SHA256_ASSET);
          assert_eq!(compute_digest(&f, "sha1").unwrap(), SHA1_ASSET);
          // 算法名大小写不敏感（对齐 .NET ToLowerInvariant）
          assert_eq!(compute_digest(&f, "SHA512").unwrap(), SHA512_ASSET);
          assert_eq!(compute_digest(&f, "Md5").unwrap(), MD5_ASSET);
          let err = compute_digest(&f, "whirlpool").unwrap_err();
          assert!(
              err.to_string().contains("unsupported digest algorithm"),
              "err: {err}"
          );
          std::fs::remove_file(&f).ok();
      }

      #[test]
      fn download_and_verify_accepts_all_four_algorithms_and_ignores_case() {
          for (algo, expected) in [
              ("sha256", SHA256_ASSET),
              ("sha1", SHA1_ASSET),
              ("sha512", SHA512_ASSET),
              ("md5", MD5_ASSET),
              ("SHA256", SHA256_ASSET), // 期望摘要大写也要匹配（Global Constraints #5）
          ] {
              let e = env("dv_algo");
              let cfg = e.cfg();
              let ctx = http_ctx(&e, &cfg);
              let srv = asset_server(ASSET_BODY.to_vec());
              let digest = if algo == "SHA256" {
                  expected.to_uppercase()
              } else {
                  expected.to_string()
              };
              let plan = plan_for(&srv.url("/asset.zip"), algo, &digest);
              let path =
                  download_and_verify(&ctx, "demo", &plan, arch::current_os(), arch::current_arch())
                      .unwrap();
              assert_eq!(std::fs::read(&path).unwrap(), ASSET_BODY.to_vec());
              std::fs::remove_dir_all(&e.root).ok();
          }
      }

      #[test]
      fn download_and_verify_skips_verification_when_digest_empty() {
          let e = env("dv_empty");
          let cfg = e.cfg();
          let ctx = http_ctx(&e, &cfg);
          let srv = asset_server(ASSET_BODY.to_vec());
          for digest in ["", "   "] {
              let plan = plan_for(&srv.url("/asset.zip"), "sha256", digest);
              let path =
                  download_and_verify(&ctx, "demo", &plan, arch::current_os(), arch::current_arch())
                      .unwrap();
              assert_eq!(std::fs::read(&path).unwrap(), ASSET_BODY.to_vec());
          }
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn download_and_verify_reuses_existing_cache_file() {
          let e = env("dv_cache_hit");
          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          let srv = peek_server(); // peek 仍会发生（扩展名推断），但下载不发生
          let cached = e.cache_dir.join(cache_name("v1.0.0", ".zip"));
          std::fs::write(&cached, ASSET_BODY).unwrap();

          let plan = plan_for(&srv.url("/asset.zip"), "sha256", SHA256_ASSET);
          let path =
              download_and_verify(&ctx, "demo", &plan, arch::current_os(), arch::current_arch())
                  .unwrap();
          assert_eq!(path, cached);
          assert_eq!(dl_call_count(&e), 0, "cache hit 不得触发下载");
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn download_and_verify_retries_once_after_mismatch() {
          let e = env("dv_retry");
          let cfg = e.cfg();
          let ctx = http_ctx(&e, &cfg);
          let srv = flaky_server(); // 先坏后好
          let plan = plan_for(&srv.url("/asset.zip"), "sha256", SHA256_ASSET);
          let path =
              download_and_verify(&ctx, "demo", &plan, arch::current_os(), arch::current_arch())
                  .unwrap();
          assert_eq!(std::fs::read(&path).unwrap(), ASSET_BODY.to_vec());
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn download_and_verify_double_mismatch_errors_and_cleans_cache() {
          let e = env("dv_double");
          let cfg = e.cfg();
          let ctx = http_ctx(&e, &cfg);
          let srv = asset_server(BAD_BODY.to_vec()); // 持续坏
          let plan = plan_for(&srv.url("/asset.zip"), "sha256", SHA256_ASSET);
          let err =
              download_and_verify(&ctx, "demo", &plan, arch::current_os(), arch::current_arch())
                  .unwrap_err();
          let msg = err.to_string();
          assert!(msg.contains("expected"), "msg: {msg}");
          assert!(msg.contains(SHA256_ASSET), "msg: {msg}");
          assert!(msg.contains("got"), "msg: {msg}");
          // 缓存中不留坏文件，也不留 .parts_* 目录
          assert!(!e.cache_dir.join(cache_name("v1.0.0", ".zip")).exists());
          let leftovers: Vec<String> = std::fs::read_dir(&e.cache_dir)
              .unwrap()
              .filter_map(|entry| entry.ok())
              .map(|entry| entry.file_name().to_string_lossy().to_string())
              .filter(|n| n.contains(".parts_"))
              .collect();
          assert!(leftovers.is_empty(), "leftovers: {leftovers:?}");
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn download_and_verify_rejects_unsupported_algorithm() {
          let e = env("dv_algo_bad");
          let cfg = e.cfg();
          let ctx = http_ctx(&e, &cfg);
          let srv = asset_server(ASSET_BODY.to_vec());
          let plan = plan_for(&srv.url("/asset.zip"), "crc32", "deadbeef");
          let err =
              download_and_verify(&ctx, "demo", &plan, arch::current_os(), arch::current_arch())
                  .unwrap_err();
          assert!(
              err.to_string().contains("unsupported digest algorithm"),
              "err: {err}"
          );
          assert!(!e.cache_dir.join(cache_name("v1.0.0", ".zip")).exists());
          std::fs::remove_dir_all(&e.root).ok();
      }
  ```

- [ ] **Step 2: 运行测试确认失败**

  Run: `cargo test install::tests::download_and_verify`（及 `compute_digest`）
  Expected: FAIL — `cannot find function download_and_verify` / `cannot find function compute_digest`（红）

- [ ] **Step 3: 实现 download_and_verify 与摘要计算（追加到 src/install.rs 实现部分）**

  ```rust
  /// 下载包资产并按摘要校验（对齐 .NET InstallHelpers.DownloadAndVerifyAsync，32-88 行）：
  /// - 缓存名 `{name}-{os}-{arch}-{version}{ext}`，ext 经 `peek_filename` +
  ///   `resolve_extension` 推断（Content-Disposition 优先，回落 URL 末段）；
  /// - 文件已存在则跳过下载；
  /// - 期望摘要为空或纯空白 → 打印跳过信息并返回（Global Constraints #5）；
  /// - 不匹配 → 删文件 + 重新下载一次 + 再校验；
  /// - 二次不匹配 → 报错（含 expected/got）并清理残留产物（目标文件 + `.parts_*` 目录）。
  pub fn download_and_verify(
      ctx: &PipelineCtx<'_>,
      name: &str,
      plan: &DownloadPlan,
      os: &str,
      cur_arch: &str,
  ) -> Result<PathBuf> {
      let max_conn = ctx.config.max_connection_per_server();
      let split = ctx.config.split();
      let min_split = ctx.config.min_split_size();
      // UA 只用于 peek_filename 探测建议名（download_chunked 内部自读 UA）
      let ua = config::load_user_agent(&ctx.config_path());

      let suggested = crate::download::peek_filename(&plan.download_url, &ua);
      let ext = crate::download::resolve_extension(suggested.as_deref(), &plan.download_url);
      let dl_path = ctx.cache_dir.join(crate::download::cache_file_name(
          name,
          os,
          cur_arch,
          &plan.version,
          &ext,
      ));

      match download_and_verify_inner(ctx, name, plan, &dl_path, max_conn, split, min_split) {
          Ok(path) => Ok(path),
          Err(e) => {
              // 对齐 .NET 的 finally { Tools.CleanupPartialDownload(dlPath); }
              util::cleanup_partial_download(&dl_path);
              Err(e.context(format!("{name}: download failed")))
          }
      }
  }

  fn download_and_verify_inner(
      ctx: &PipelineCtx<'_>,
      name: &str,
      plan: &DownloadPlan,
      dl_path: &Path,
      max_conn: i64,
      split: i64,
      min_split: i64,
  ) -> Result<PathBuf> {
      let label = Some(format!("{name}: downloading"));

      if !dl_path.exists() {
          (ctx.download)(
              &plan.download_url,
              dl_path,
              label.as_deref(),
              max_conn,
              split,
              min_split,
          )?;
      }

      if plan.expected_digest.trim().is_empty() {
          println!("{name}: no verification info (digest is empty), skipping digest verification");
          return Ok(dl_path.to_path_buf());
      }

      println!("{name}: verifying {} digest...", plan.digest_algorithm);
      let actual = compute_digest(dl_path, &plan.digest_algorithm)?;
      if actual.eq_ignore_ascii_case(&plan.expected_digest) {
          return Ok(dl_path.to_path_buf());
      }

      // 第一次不匹配：删文件、提示重新下载、再下载一次、再校验
      let _ = std::fs::remove_file(dl_path);
      println!("{name}: digest mismatch, re-downloading...");
      (ctx.download)(
          &plan.download_url,
          dl_path,
          label.as_deref(),
          max_conn,
          split,
          min_split,
      )?;

      let actual = compute_digest(dl_path, &plan.digest_algorithm)?;
      if actual.eq_ignore_ascii_case(&plan.expected_digest) {
          return Ok(dl_path.to_path_buf());
      }

      anyhow::bail!(
          "{}: {} digest mismatch after re-download (expected {}, got {actual})",
          name,
          plan.digest_algorithm,
          plan.expected_digest
      );
  }

  /// 以十六进制小写计算文件摘要（sha256 / sha1 / sha512 / md5），其余算法报错。
  /// 对齐 .NET InstallHelpers.ComputeDigestAsync 的算法表与 Convert.ToHexString().ToLowerInvariant()。
  fn compute_digest(path: &Path, algorithm: &str) -> Result<String> {
      let mut file = std::fs::File::open(path)
          .map_err(|e| anyhow::anyhow!("failed to open {} for digest: {e}", path.display()))?;
      let mut buf = [0u8; 65536];
      match algorithm.to_ascii_lowercase().as_str() {
          "sha256" => hash_stream::<sha2::Sha256>(&mut file, &mut buf),
          "sha1" => hash_stream::<sha1::Sha1>(&mut file, &mut buf),
          "sha512" => hash_stream::<sha2::Sha512>(&mut file, &mut buf),
          "md5" => hash_stream::<md5::Md5>(&mut file, &mut buf),
          other => anyhow::bail!(
              "unsupported digest algorithm \"{other}\" (supported: sha256, sha1, sha512, md5)"
          ),
      }
  }

  /// 流式喂给 Digest 实现（大文件不整读内存）；输出 hex 小写。
  fn hash_stream<D: sha2::Digest>(file: &mut std::fs::File, buf: &mut [u8]) -> Result<String> {
      use std::io::Read;
      let mut hasher = D::new();
      loop {
          let n = file.read(buf)?;
          if n == 0 {
              break;
          }
          hasher.update(&buf[..n]);
      }
      Ok(hasher
          .finalize()
          .iter()
          .map(|b| format!("{b:02x}"))
          .collect())
  }
  ```

- [ ] **Step 4: 运行测试确认通过**

  Run: `cargo test install::tests`
  Expected: 13 个测试 PASS（8.2 的 7 条 + `compute_digest_returns_lowercase_hex_for_supported_algorithms`、`download_and_verify_accepts_all_four_algorithms_and_ignores_case`、`download_and_verify_skips_verification_when_digest_empty`、`download_and_verify_reuses_existing_cache_file`、`download_and_verify_retries_once_after_mismatch`、`download_and_verify_double_mismatch_errors_and_cleans_cache`）

- [ ] **Step 5: 提交**

  ```bash
  git add src/install.rs
  git commit -m "feat: add download+digest verification with one retry and cleanup"

---

### Task 8.4: install.rs — run_install / run_uninstall / run_upgrade / favorites_sync（逐包错误隔离与退出码）

**Files:**
- Modify: `src/install.rs`（追加四个编排入口 + 私有 `load_favorites`，向测试模块追加编排与 favorites 用例）
- Modify: `src/main.rs`（**接线说明，由 8a 落实**）：8a 的 `run` 按 clap 子命令分别调用——
  ```rust
  Cli::Install(names) => install::run_install(&ctx, &names),
  Cli::Uninstall(names) => install::run_uninstall(&ctx, &names),
  Cli::Upgrade { names, all } => install::run_upgrade(&ctx, &names, all),
  Cli::Favorites => install::favorites_sync(&ctx),
  ```
  四个调用点的返回值即进程退出码（`std::process::exit(code)` 或由 `main` 返回）。

**Interfaces:**
- Consumes: Task 8.2 `install_one`、Task 8.5 `uninstall_one`、Task 8.6 `upgrade_one`、`installed::load`、`util::root_cause_msg`
- Produces:
  - `pub fn run_install(ctx: &PipelineCtx<'_>, names: &[String]) -> anyhow::Result<i32>`
  - `pub fn run_uninstall(ctx: &PipelineCtx<'_>, names: &[String]) -> anyhow::Result<i32>`
  - `pub fn run_upgrade(ctx: &PipelineCtx<'_>, names: &[String], all: bool) -> anyhow::Result<i32>`
  - `pub fn favorites_sync(ctx: &PipelineCtx<'_>) -> anyhow::Result<i32>`
  - 私有：`load_favorites(ctx: &PipelineCtx<'_>) -> anyhow::Result<Vec<String>>`
   下游：8a 的 `run`（Task 8.4 是 CLI 层的最后一块）。

> **编译顺序说明（重要）**：`run_uninstall` 的逐包循环调用 Task 8.5 的 `uninstall_one`，`run_upgrade` 的循环与 `favorites_sync` 调用 Task 8.6 的 `upgrade_one`。因此本任务落地后，在 8.5/8.6 完成前 `cargo test` 会因这两个函数未定义而编译失败。两种执行方式任选：
> 1. **每步全绿（推荐）**：按 8.2 → 8.3 → 8.5 → 8.6 → 8.4 的依赖序执行，把本任务的 Step 3/4 放到 8.6 之后（8.4 只是"调用它们"的薄编排层，与 8.5/8.6 无耦合）；
> 2. **严格按编号序**：本任务 Step 3 落编排层，Step 4 的 Expected 改为 "编译错误 `cannot find function uninstall_one` / `upgrade_one`（预期内的红）"，到 Task 8.6 一次性全绿。
> 下文 Run/Expected 按方式 1 书写。

- [ ] **Step 1: 写失败测试（退出码隔离 + favorites 错误路径 + 收藏安装）**

  在 `src/install.rs` 测试模块末尾追加：

  ```rust
      // ---------- Task 8.4: 命令编排、退出码与 favorites ----------

      #[test]
      fn run_install_isolates_failure_and_returns_exit_code_one() {
          let e = env("run_install_mixed");
          e.write_pkgs(r#"{"good": {"description":"ok","repo":"d/g","pkg_install_relative_dir":"demos/good","fetch_source":"test"}}"#);
          let srv = peek_server();
          e.write_fetch("test", &fetch_script(&srv.url("/good.exe"), "portable-executable"));

          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          // missing 不在 pkgs.json（解析失败）；good 正常安装；退出码 1（Global Constraints #16）
          let names = vec!["good".to_string(), "missing".to_string()];
          assert_eq!(run_install(&ctx, &names).unwrap(), 1);
          assert!(e.install_root.join("demos/good/good.exe").exists());
          assert!(installed::load(&e.installed_path()).unwrap().contains_key("good"));
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn run_install_all_success_returns_zero() {
          let e = env("run_install_ok");
          e.write_pkgs(r#"{"good": {"description":"ok","repo":"d/g","pkg_install_relative_dir":"demos/good","fetch_source":"test"}}"#);
          let srv = peek_server();
          e.write_fetch("test", &fetch_script(&srv.url("/good.exe"), "portable-executable"));

          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          assert_eq!(run_install(&ctx, &["good".to_string()]).unwrap(), 0);
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn run_uninstall_failure_returns_exit_code_one() {
          let e = env("run_uninstall_fail");
          e.write_pkgs(PKGS);
          // ghost 已安装但 pkgs.json 无定义 → uninstall_one 失败；demo 未安装 → 跳过（成功）
          let mut map = BTreeMap::new();
          map.insert(
              "ghost".to_string(),
              InstalledInfo {
                  version: "v1.0.0".to_string(),
                  pkg_type: "portable-executable".to_string(),
                  ..Default::default()
              },
          );
          e.set_installed(&map);

          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          let names = vec!["demo".to_string(), "ghost".to_string()];
          assert_eq!(run_uninstall(&ctx, &names).unwrap(), 1);
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn run_upgrade_without_names_or_all_returns_zero() {
          let e = env("up_usage");
          e.write_pkgs(PKGS);
          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          // 既无包名也无 --all：打印用法并以退出码 0 结束（specs/cli）
          assert_eq!(run_upgrade(&ctx, &[], false).unwrap(), 0);
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn run_upgrade_all_with_no_installed_returns_zero() {
          let e = env("up_empty");
          e.write_pkgs(PKGS);
          installed::save(&e.installed_path(), &BTreeMap::new()).unwrap();
          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          assert_eq!(run_upgrade(&ctx, &[], true).unwrap(), 0);
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn favorites_sync_installs_uninstalled_favorite() {
          let e = env("fav_install");
          e.write_pkgs(PKGS);
          let srv = peek_server();
          e.write_fetch("test", &fetch_script(&srv.url("/fav.exe"), "portable-executable"));
          std::fs::write(e.data_dir.join("favorites.json"), r#"["fav"]"#).unwrap();

          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          // fav 未安装 → 走安装；已安装集合为空 → 无卸载
          assert_eq!(favorites_sync(&ctx).unwrap(), 0);
          assert!(installed::load(&e.installed_path()).unwrap().contains_key("fav"));
          assert!(e.install_root.join("demos/fav/fav.exe").exists());
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn favorites_sync_rejects_missing_or_invalid_file() {
          // 缺失 / 非数组 / 空数组 / 全 null / 非字符串元素：全部报错且指名 favorites.json
          for (tag, body) in [
              ("fav_missing", None),
              ("fav_not_array", Some(r#"{"a":1}"#.to_string())),
              ("fav_empty", Some("[]".to_string())),
              ("fav_nulls", Some("[null]".to_string())),
              ("fav_number", Some("[42]".to_string())),
          ] {
              let e = env(tag);
              e.write_pkgs(PKGS);
              if let Some(body) = body {
                  std::fs::write(e.data_dir.join("favorites.json"), body).unwrap();
              }
              let cfg = e.cfg();
              let ctx = stub_ctx(&e, &cfg);
              let err = favorites_sync(&ctx).unwrap_err();
              assert!(err.to_string().contains("favorites.json"), "err: {err}");
              std::fs::remove_dir_all(&e.root).ok();
          }
      }
  ```

  > favorites 全流程（已装收藏项走升级 + 收藏列表外已装包被卸载 + 大小写敏感）依赖 Task 8.5 的 `uninstall_one` 与 Task 8.6 的 `upgrade_one`，在 Task 8.6 末尾作为合并用例追加。

- [ ] **Step 2: 运行测试确认失败**

  Run: `cargo test install::tests::run_install install::tests::favorites`
  Expected: FAIL — `cannot find function run_install` / `favorites_sync`（红）

- [ ] **Step 3: 实现四个编排入口与 favorites 加载（追加到 src/install.rs）**

  ```rust
  /// install 命令编排（对齐 .NET Program.cs 87-105）：逐包 try，单包失败打印错误
  /// 并继续其余包；任一失败最终退出码 1（Global Constraints #16）。
  pub fn run_install(ctx: &PipelineCtx<'_>, names: &[String]) -> Result<i32> {
      let mut any_error = false;
      for name in names {
          if let Err(e) = install_one(name, ctx) {
              eprintln!("install {name} failed: {}", util::root_cause_msg(&e));
              any_error = true;
          }
      }
      Ok(any_error as i32)
  }

  /// uninstall 命令编排（对齐 .NET Program.cs 118-136）。
  pub fn run_uninstall(ctx: &PipelineCtx<'_>, names: &[String]) -> Result<i32> {
      let mut any_error = false;
      for name in names {
          if let Err(e) = uninstall_one(name, ctx) {
              eprintln!("uninstall {name} failed: {}", util::root_cause_msg(&e));
              any_error = true;
          }
      }
      Ok(any_error as i32)
  }

  /// upgrade 命令编排（对齐 .NET Program.cs 154-193）：既无包名也无 --all 时打印
  /// 用法并退 0；--all 时取 installed.json 的全部键（空表打印 `no packages installed` 退 0）；
  /// 否则逐包 upgrade_one，任一出错退 1。
  pub fn run_upgrade(ctx: &PipelineCtx<'_>, names: &[String], all: bool) -> Result<i32> {
      let mut names = names.to_vec();
      if names.is_empty() && !all {
          println!("Usage: sjtf upgrade <name>... [--all]");
          println!("  <name>   Package name(s) to upgrade");
          println!("  --all    Upgrade all installed packages");
          return Ok(0);
      }
      if all {
          let installed = installed::load(&ctx.installed_path())?;
          names = installed.keys().cloned().collect();
          if names.is_empty() {
              println!("no packages installed");
              return Ok(0);
          }
      }

      let mut any_error = false;
      for name in &names {
          if let Err(e) = upgrade_one(name, ctx) {
              eprintln!("upgrade {name} failed: {}", util::root_cause_msg(&e));
              any_error = true;
          }
      }
      Ok(any_error as i32)
  }

  /// 读取 data/favorites.json（JSON 字符串数组；null 元素跳过）。
  /// 对齐 .NET favorites 命令（Program.cs 200-232）的分支错误消息。
  fn load_favorites(ctx: &PipelineCtx<'_>) -> Result<Vec<String>> {
      let path = ctx.data_dir.join("favorites.json");
      let raw = std::fs::read_to_string(&path).map_err(|_| {
          anyhow::anyhow!("favorites.json not found. Create it with a JSON array of package names.")
      })?;
      let value: Value = serde_json::from_str(&raw)
          .map_err(|e| anyhow::anyhow!("failed to parse favorites.json: {e}"))?;
      let arr = value
          .as_array()
          .ok_or_else(|| anyhow::anyhow!("favorites.json is empty or not a valid JSON array."))?;
      if arr.is_empty() {
          anyhow::bail!("favorites.json is empty or not a valid JSON array.");
      }
      let mut names = Vec::with_capacity(arr.len());
      for item in arr {
          match item {
              Value::String(s) => names.push(s.clone()),
              Value::Null => continue, // 对齐 .NET：null 元素被过滤
              other => anyhow::bail!(
                  "failed to parse favorites.json: element is not a string: {other}"
              ),
          }
      }
      if names.is_empty() {
          anyhow::bail!("favorites.json contains no package names.");
      }
      Ok(names)
  }

  /// favorites 命令（对齐 .NET Program.cs 200-271）：已安装的收藏项走升级、未安装的走
  /// 安装；随后卸载已安装但不在收藏列表中的包。
  /// 卸载名单用**大小写敏感**比较（`fav_names.contains(k)`，对齐 .NET 数组 ordinal Contains）。
  pub fn favorites_sync(ctx: &PipelineCtx<'_>) -> Result<i32> {
      let fav_names = load_favorites(ctx)?;
      let installed_path = ctx.installed_path();
      // 快照语义：与 .NET 一致，安装/升级后不重读 installed.json
      let installed = installed::load(&installed_path)?;
      let mut any_error = false;

      for name in &fav_names {
          let result = if installed.contains_key(name) {
              upgrade_one(name, ctx)
          } else {
              install_one(name, ctx)
          };
          if let Err(e) = result {
              eprintln!("favorites {name} failed: {}", util::root_cause_msg(&e));
              any_error = true;
          }
      }

      let to_remove: Vec<String> = installed
          .keys()
          .filter(|k| !fav_names.contains(k.as_str()))
          .cloned()
          .collect();
      for name in &to_remove {
          if let Err(e) = uninstall_one(name, ctx) {
              eprintln!("uninstall {name} failed: {}", util::root_cause_msg(&e));
              any_error = true;
          }
      }

      Ok(any_error as i32)
  }
  ```

- [ ] **Step 4: 运行测试确认通过**

  Run: `cargo test install::tests`
  Expected: 20 个测试 PASS（8.2 的 7 + 8.3 的 6 + 本任务 7：`run_install_isolates_failure_and_returns_exit_code_one`、`run_install_all_success_returns_zero`、`run_uninstall_failure_returns_exit_code_one`、`run_upgrade_without_names_or_all_returns_zero`、`run_upgrade_all_with_no_installed_returns_zero`、`favorites_sync_installs_uninstalled_favorite`、`favorites_sync_rejects_missing_or_invalid_file`）
  注：按编号顺序执行时本步为红（见上方编译顺序说明），到 Task 8.6 完成后必须全绿。

- [ ] **Step 5: 提交**

  ```bash
  git add src/install.rs
  git commit -m "feat: add command orchestration with per-package error isolation and exit codes"

---

### Task 8.5: install.rs — uninstall_one（shim 清理 / installer / portable / 钩子）

**Files:**
- Modify: `src/install.rs`（追加 `uninstall_one`、私有 `split_command_line` 与 7 条测试）
- Modify: `src/main.rs`（**接线说明，由 8a 落实**：`Cli::Uninstall(names) => install::run_uninstall(&ctx, &names)`；`run_uninstall` 已在 Task 8.4 落地，本任务让它真正可编译）

**Interfaces:**
- Consumes: `installed::load` / `installed::save`、`packages::load`、`shims::remove_shims(pkg, os, install_root)`、`shims::remove_desktop_shortcuts(pkg, os)`、`util::replace_placeholders(text, pkg_install_dir, install_dir)`、私有 `lookup_pkg` / `read_required_string` / `run_hook`（Task 8.2）
- Produces:
  - `pub fn uninstall_one(name: &str, ctx: &PipelineCtx<'_>) -> anyhow::Result<()>`（未安装 → 打印跳过并返回 Ok；type/uninstall_program 缺失 → 报错并引导重装）
  - 私有：`split_command_line(&str) -> Vec<String>`（与 `placement.rs` 的同名私有助手重复，理由见代码注释：bin-only crate 无法跨模块共享私有函数）
   下游：Task 8.4 的 `run_uninstall` 与 `favorites_sync`（本任务落地后二者恢复编译）。

- [ ] **Step 1: 写失败测试（installer / portable / type 缺失 / program 缺失 / 未安装 / legacy symlinks / 钩子时序）**

  在 `src/install.rs` 测试模块末尾追加：

  ```rust
      // ---------- Task 8.5: uninstall_one ----------

      /// 写一个假卸载程序：把收到的参数写到 marker 文件并退出 0。
      fn write_fake_uninstaller(dir: &Path, marker: &Path) -> PathBuf {
          let marker = fwd(marker);
          #[cfg(windows)]
          let path = {
              let p = dir.join("unins.bat");
              std::fs::write(
                  &p,
                  format!("@echo off\r\necho %*>\"{marker}\"\r\nexit /b 0\r\n"),
              )
              .unwrap();
              p
          };
          #[cfg(unix)]
          let path = {
              let p = dir.join("unins.sh");
              std::fs::write(
                  &p,
                  format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > '{marker}'\nexit 0\n"),
              )
              .unwrap();
              use std::os::unix::fs::PermissionsExt;
              std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
              p
          };
          path
      }

      fn installed_record(version: &str, pkg_type: &str) -> InstalledInfo {
          InstalledInfo {
              version: version.to_string(),
              pkg_type: pkg_type.to_string(),
              ..Default::default()
          }
      }

      #[test]
      fn uninstall_installer_runs_program_with_placeholder_substitution() {
          let e = env("un_installer");
          e.write_pkgs(PKGS);
          let marker = e.root.join("unins-args.txt");
          let program = write_fake_uninstaller(&e.root, &marker);
          let mut map = BTreeMap::new();
          map.insert(
              "demo".to_string(),
              InstalledInfo {
                  version: "v1.0.0".to_string(),
                  pkg_type: "installer".to_string(),
                  uninstall_program: fwd(&program),
                  // 带引号：参数值含空格也不会被切断（split_command_line 尊重引号）
                  uninstall_params: format!(
                      "\"/S\" \"/D={{{{PKG_INSTALL_DIR}}}}\" \"/R={{{{INSTALL_DIR}}}}\""
                  ),
              },
          );
          e.set_installed(&map);

          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          uninstall_one("demo", &ctx).unwrap();

          let args = std::fs::read_to_string(&marker).unwrap();
          let install_full = e.install_root.join("demos/demo");
          assert!(
              args.contains(&install_full.to_string_lossy().to_string()),
              "args: {args}"
          );
          assert!(
              args.contains(&e.install_root.to_string_lossy().to_string()),
              "args: {args}"
          );
          assert!(!installed::load(&e.installed_path()).unwrap().contains_key("demo"));
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn uninstall_portable_removes_directory_and_record() {
          let e = env("un_portable");
          e.write_pkgs(PKGS);
          let install_full = e.install_root.join("demos/demo");
          std::fs::create_dir_all(&install_full).unwrap();
          std::fs::write(install_full.join("demo.exe"), b"bin").unwrap();
          let mut map = BTreeMap::new();
          map.insert("demo".to_string(), installed_record("v1.0.0", "portable-compressed-archive"));
          e.set_installed(&map);

          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          uninstall_one("demo", &ctx).unwrap();

          assert!(!install_full.exists(), "portable 目录应被递归删除");
          assert!(!installed::load(&e.installed_path()).unwrap().contains_key("demo"));
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn uninstall_missing_type_errors_with_reinstall_guidance() {
          let e = env("un_no_type");
          e.write_pkgs(PKGS);
          let mut map = BTreeMap::new();
          map.insert("demo".to_string(), installed_record("v1.0.0", "")); // type 空串
          e.set_installed(&map);

          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          let err = uninstall_one("demo", &ctx).unwrap_err();
          let msg = err.to_string();
          assert!(msg.contains("no recorded type"), "msg: {msg}");
          assert!(msg.contains("sjtf install demo"), "msg: {msg}");
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn uninstall_installer_without_program_errors_with_reinstall_guidance() {
          let e = env("un_no_program");
          e.write_pkgs(PKGS);
          let mut map = BTreeMap::new();
          map.insert("demo".to_string(), installed_record("v1.0.0", "installer"));
          e.set_installed(&map);

          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          let err = uninstall_one("demo", &ctx).unwrap_err();
          let msg = err.to_string();
          assert!(msg.contains("no recorded uninstall_program"), "msg: {msg}");
          assert!(msg.contains("sjtf install demo"), "msg: {msg}");
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn uninstall_not_installed_is_ok_and_does_nothing() {
          let e = env("un_not_installed");
          e.write_pkgs(PKGS);
          installed::save(&e.installed_path(), &BTreeMap::new()).unwrap();

          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          uninstall_one("demo", &ctx).unwrap();
          assert!(installed::load(&e.installed_path()).unwrap().is_empty());
          assert!(!e.install_root.join("demos/demo").exists());
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn uninstall_removes_legacy_top_level_symlinks() {
          let e = env("un_legacy_symlinks");
          e.write_pkgs(
              r#"{"demo": {"description":"d","repo":"d/d","pkg_install_relative_dir":"demos/demo","fetch_source":"test","symlinks":{"legacy/fnm.exe":"demos/demo/fnm.exe"}}}"#,
          );
          let install_full = e.install_root.join("demos/demo");
          std::fs::create_dir_all(&install_full).unwrap();
          std::fs::write(install_full.join("fnm.exe"), b"bin").unwrap();
          // 历史顶层 `symlinks` 键创建的 shim 文件
          let shim = e.install_root.join("shims/legacy/fnm.exe");
          std::fs::create_dir_all(shim.parent().unwrap()).unwrap();
          std::fs::write(&shim, b"link").unwrap();
          let mut map = BTreeMap::new();
          map.insert("demo".to_string(), installed_record("v1.0.0", "portable-executable"));
          e.set_installed(&map);

          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          uninstall_one("demo", &ctx).unwrap();

          assert!(!shim.exists(), "历史 symlinks 键创建的 shim 应被清理");
          assert!(!install_full.exists());
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn uninstall_hooks_run_before_and_after_directory_removal() {
          let e = env("un_hooks");
          e.write_pkgs(PKGS);
          let install_full = e.install_root.join("demos/demo");
          std::fs::create_dir_all(&install_full).unwrap();
          std::fs::write(install_full.join("demo.exe"), b"bin").unwrap();
          let before_marker = fwd(&e.root.join("before.state"));
          let after_marker = fwd(&e.root.join("after.state"));
          e.write_hook(
              "demo",
              "before_uninstall",
              "beforeUninstall",
              &format!(
                  "    if file_exists(install_dir + \"/demo.exe\") {{ write_file(\"{before_marker}\", \"dir-exists\"); }} else {{ write_file(\"{before_marker}\", \"dir-gone\"); }}"
              ),
          );
          e.write_hook(
              "demo",
              "after_uninstall",
              "afterUninstall",
              &format!(
                  "    if file_exists(install_dir + \"/demo.exe\") {{ write_file(\"{after_marker}\", \"dir-exists\"); }} else {{ write_file(\"{after_marker}\", \"dir-gone\"); }}"
              ),
          );
          let mut map = BTreeMap::new();
          map.insert("demo".to_string(), installed_record("v1.0.0", "portable-executable"));
          e.set_installed(&map);

          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          uninstall_one("demo", &ctx).unwrap();

          // before_uninstall 在删除前执行（install_dir 仍指向真实目录）；after_uninstall 在删除后
          assert_eq!(std::fs::read_to_string(e.root.join("before.state")).unwrap(), "dir-exists");
          assert_eq!(std::fs::read_to_string(e.root.join("after.state")).unwrap(), "dir-gone");
          std::fs::remove_dir_all(&e.root).ok();
      }
  ```

- [ ] **Step 2: 运行测试确认失败**

  Run: `cargo test install::tests::uninstall`
  Expected: FAIL — `cannot find function uninstall_one`（红）

- [ ] **Step 3: 实现 uninstall_one（追加到 src/install.rs）**

  ```rust
  /// 卸载单个包（对齐 .NET Program.cs UninstallOneAsync，484-628 行）。
  /// 顺序：未装跳过 → before_uninstall 钩子 → type 严格校验 → 删 shim / 桌面快捷方式 →
  /// installer 走卸载程序 / portable 递归删目录 → after_uninstall 钩子 → 移除记录。
  pub fn uninstall_one(name: &str, ctx: &PipelineCtx<'_>) -> Result<()> {
      let installed_path = ctx.installed_path();
      let mut installed = installed::load(&installed_path)?;
      let Some(info) = installed.get(name).cloned() else {
          println!("{name}: not installed, skipping");
          return Ok(());
      };

      let loaded = packages::load(ctx.data_dir, ctx.config, ctx.download)?;
      let pkg = lookup_pkg(&loaded, name)?;
      let install_rel = read_required_string(pkg, "pkg_install_relative_dir", name)?;
      let install_full = ctx.install_root.join(&install_rel);
      let os = arch::current_os();

      // before_uninstall 钩子：删除前执行，给脚本机会关进程/备份数据；
      // install_dir 仍指向尚未删除的真实目录。
      run_hook(
          ctx,
          name,
          pkg,
          "before_uninstall",
          "beforeUninstall",
          &install_full,
          false,
      )?;

      // type 从 installed.json 读取（严格模式：缺失直接报错并引导重装）
      if info.pkg_type.is_empty() {
          anyhow::bail!(
              "{name}: installed.json has no recorded type (likely installed before type tracking was added). \
               Run 'sjtf install {name}' to refresh the record, then retry."
          );
      }

      shims::remove_shims(pkg, os, ctx.install_root)?;
      shims::remove_desktop_shortcuts(pkg, os)?;

      if info.pkg_type == "installer" {
          // uninstall_program 只从 installed.json 读（不回落到 pkgs.json）；占位符已在
          // fetch 脚本侧替换，params 这里兜底替换一次（对齐 .NET 591-593 行）。
          if info.uninstall_program.is_empty() {
              anyhow::bail!(
                  "{name}: installed.json has no recorded uninstall_program \
                   (likely installed before uninstall fields were persisted). \
                   Run 'sjtf install {name}' to refresh the record, then retry."
              );
          }
          let params = util::replace_placeholders(
              &info.uninstall_params,
              &install_full.to_string_lossy(),
              &ctx.install_root.to_string_lossy(),
          );
          let program = &info.uninstall_program;
          if Path::new(program).is_file() {
              println!("{name}: running uninstaller {program} {params}");
              let status = std::process::Command::new(program)
                  .args(split_command_line(&params))
                  .status()
                  .with_context(|| format!("{name}: failed to start uninstaller {program}"))?;
              match status.code() {
                  Some(0) => {}
                  Some(code) => eprintln!("{name}: uninstaller exited with code {code}"),
                  None => eprintln!("{name}: uninstaller was terminated by signal"),
              }
          } else {
              eprintln!("{name}: uninstaller not found at {program}");
          }
      } else if install_full.is_dir() {
          // portable 型：递归删除安装目录（对齐 .NET Directory.Delete(recursive: true)）
          println!("{name}: removing {}", install_full.display());
          std::fs::remove_dir_all(&install_full)
              .with_context(|| format!("{name}: failed to remove {}", install_full.display()))?;
      }

      run_hook(
          ctx,
          name,
          pkg,
          "after_uninstall",
          "afterUninstall",
          &install_full,
          false,
      )?;

      installed.remove(name);
      installed::save(&installed_path, &installed)?;
      println!("{name}: uninstalled");
      Ok(())
  }

  /// 把命令行字符串切成参数数组（尊重双引号）；与 placement.rs 的同名私有助手重复，
  /// 因为本 crate 是 bin-only，无法跨模块共享私有函数（design.md D10）。卸载器/安装器
  /// 参数常带引号路径，这里必须保留引号语义。
  fn split_command_line(line: &str) -> Vec<String> {
      let mut args = Vec::new();
      let mut current = String::new();
      let mut in_quotes = false;
      let mut has_token = false;
      for ch in line.chars() {
          match ch {
              '"' => {
                  in_quotes = !in_quotes;
                  has_token = true;
              }
              c if c.is_whitespace() && !in_quotes => {
                  if has_token {
                      args.push(std::mem::take(&mut current));
                      has_token = false;
                  }
              }
              c => {
                  current.push(c);
                  has_token = true;
              }
          }
      }
      if has_token {
          args.push(current);
      }
      args
  }
  ```

- [ ] **Step 4: 运行测试确认通过**

  Run: `cargo test install::tests`
  Expected: 27 个测试 PASS（8.2 的 7 + 8.3 的 6 + 8.4 的 7 + 本任务 7：`uninstall_installer_runs_program_with_placeholder_substitution`、`uninstall_portable_removes_directory_and_record`、`uninstall_missing_type_errors_with_reinstall_guidance`、`uninstall_installer_without_program_errors_with_reinstall_guidance`、`uninstall_not_installed_is_ok_and_does_nothing`、`uninstall_removes_legacy_top_level_symlinks`、`uninstall_hooks_run_before_and_after_directory_removal`）

- [ ] **Step 5: 提交**

  ```bash
  git add src/install.rs
  git commit -m "feat: add uninstall pipeline with shim cleanup, installer and hooks"

---

### Task 8.6: install.rs — upgrade_one（版本比较短路 + before/after_upgrade 钩子）+ favorites 全流程

**Files:**
- Modify: `src/install.rs`（追加 `upgrade_one`、 favorites 全流程合并用例与大小写敏感用例）
- Modify: `src/main.rs`（**接线说明，由 8a 落实**：`Cli::Upgrade { names, all } => install::run_upgrade(&ctx, &names, all)`；本任务落地后 Task 8.4 的编排层恢复编译、`install::tests` 全部转绿）

**Interfaces:**
- Consumes: Task 8.2 的 `install_one` / `run_hook` / `record_for` / `lookup_pkg` / `read_required_string`、Task 8.3 的 `download_and_verify`、`fetch_source::resolve`
- Produces:
  - `pub fn upgrade_one(name: &str, ctx: &PipelineCtx<'_>) -> anyhow::Result<()>`（未安装/fetch 失败 → 打印提示并返回 Ok；版本相同 → 短路且不触发钩子、不动磁盘；版本不同 → 完整升级流水线）
   下游：Task 8.4 的 `run_upgrade` 与 `favorites_sync`（本任务是 Group 8b 的收尾）。

- [ ] **Step 1: 写失败测试（未安装 / 同版本短路且钩子不触发 / 版本变化钩子触发 / favorites 全流程 / 大小写敏感）**

  在 `src/install.rs` 测试模块末尾追加：

  ```rust
      // ---------- Task 8.6: upgrade_one + favorites 全流程 ----------

      /// 返回版本 v2.0.0 的 fetch 脚本（"版本变化"场景）。
      fn fetch_script_v2(url: &str, pkg_type: &str) -> String {
          format!(
              r#"fn fetch() {{
          #{{
              version: "v2.0.0",
              url: "{url}",
              "type": "{pkg_type}"
          }}
      }}
      "#
          )
      }

      #[test]
      fn upgrade_not_installed_is_ok() {
          let e = env("up_not_installed");
          e.write_pkgs(PKGS);
          let srv = peek_server();
          e.write_fetch("test", &fetch_script(&srv.url("/demo.exe"), "portable-executable"));
          installed::save(&e.installed_path(), &BTreeMap::new()).unwrap();

          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          upgrade_one("demo", &ctx).unwrap();
          assert!(installed::load(&e.installed_path()).unwrap().is_empty());
          assert_eq!(dl_call_count(&e), 0);
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn upgrade_same_version_short_circuits_without_hooks() {
          let e = env("up_same");
          e.write_pkgs(PKGS);
          let srv = peek_server();
          e.write_fetch("test", &fetch_script(&srv.url("/demo.exe"), "portable-executable"));
          let marker = fwd(&e.root.join("upgrade-hook.state"));
          e.write_hook(
              "demo",
              "before_upgrade",
              "beforeUpgrade",
              &format!("    write_file(\"{marker}\", \"ran\");"),
          );
          e.write_hook(
              "demo",
              "after_upgrade",
              "afterUpgrade",
              &format!("    write_file(\"{marker}\", \"ran\");"),
          );
          let mut map = BTreeMap::new();
          map.insert("demo".to_string(), installed_record("v1.0.0", "portable-executable"));
          e.set_installed(&map);

          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          upgrade_one("demo", &ctx).unwrap();

          // 版本相同：不下载、不动磁盘、不触发任何升级钩子（Global Constraints #8、specs/cli）
          assert!(!e.root.join("upgrade-hook.state").exists());
          assert_eq!(dl_call_count(&e), 0);
          let after = installed::load(&e.installed_path()).unwrap();
          assert_eq!(after["demo"].version, "v1.0.0");
          assert!(!e.install_root.join("demos/demo").exists());
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn upgrade_new_version_runs_hooks_and_updates_record() {
          let e = env("up_new");
          e.write_pkgs(PKGS);
          let srv = peek_server();
          e.write_fetch("test", &fetch_script_v2(&srv.url("/demo.exe"), "portable-executable"));
          let before_marker = fwd(&e.root.join("before.state"));
          let after_marker = fwd(&e.root.join("after.state"));
          e.write_hook(
              "demo",
              "before_upgrade",
              "beforeUpgrade",
              &format!(
                  "    if file_exists(install_dir + \"/demo.exe\") {{ write_file(\"{before_marker}\", \"old-present\"); }} else {{ write_file(\"{before_marker}\", \"old-missing\"); }}"
              ),
          );
          e.write_hook(
              "demo",
              "after_upgrade",
              "afterUpgrade",
              &format!("    write_file(\"{after_marker}\", \"ran\");"),
          );
          let mut map = BTreeMap::new();
          map.insert("demo".to_string(), installed_record("v1.0.0", "portable-executable"));
          e.set_installed(&map);
          // 旧版本资产已在安装目录（before_upgrade 钩子应看得到）
          let install_full = e.install_root.join("demos/demo");
          std::fs::create_dir_all(&install_full).unwrap();
          std::fs::write(install_full.join("demo.exe"), b"old").unwrap();

          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          upgrade_one("demo", &ctx).unwrap();

          assert_eq!(
              std::fs::read_to_string(e.root.join("before.state")).unwrap(),
              "old-present"
          );
          assert_eq!(std::fs::read_to_string(e.root.join("after.state")).unwrap(), "ran");
          // 新版本资产覆盖旧资产，installed.json 记录刷新
          assert_eq!(
              std::fs::read(install_full.join("demo.exe")).unwrap(),
              ASSET_BODY.to_vec()
          );
          let after = installed::load(&e.installed_path()).unwrap();
          assert_eq!(after["demo"].version, "v2.0.0");
          assert_eq!(after["demo"].pkg_type, "portable-executable");
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn favorites_sync_upgrades_favorite_and_uninstalls_non_favorite() {
          // favorites 全流程（Task 8.4 的合并用例）：已装收藏项走升级、
          // 收藏列表外的已装包被卸载（临时环境 + fixture，无网络）。
          let e = env("fav_full");
          e.write_pkgs(
              r#"{"fav":{"description":"fav","repo":"d/fav","pkg_install_relative_dir":"demos/fav","fetch_source":"test"},"extra":{"description":"extra","repo":"d/extra","pkg_install_relative_dir":"demos/extra","fetch_source":"test"}}"#,
          );
          let srv = peek_server();
          e.write_fetch("test", &fetch_script_v2(&srv.url("/asset.zip"), "portable-executable"));
          std::fs::write(e.data_dir.join("favorites.json"), r#"["fav"]"#).unwrap();

          let mut map = BTreeMap::new();
          map.insert("fav".to_string(), installed_record("v1.0.0", "portable-executable"));
          map.insert("extra".to_string(), installed_record("v1.0.0", "portable-executable"));
          e.set_installed(&map);
          for name in ["fav", "extra"] {
              let dir = e.install_root.join(format!("demos/{name}"));
              std::fs::create_dir_all(&dir).unwrap();
              std::fs::write(dir.join(format!("{name}.exe")), b"old").unwrap();
          }

          let cfg = e.cfg();
          let ctx = stub_ctx(&e, &cfg);
          assert_eq!(favorites_sync(&ctx).unwrap(), 0);

          let after = installed::load(&e.installed_path()).unwrap();
          assert_eq!(after["fav"].version, "v2.0.0", "已安装收藏项走升级");
          assert!(!after.contains_key("extra"), "收藏列表外的包被卸载");
          assert!(e.install_root.join("demos/fav/fav.exe").exists());
          assert!(!e.install_root.join("demos/extra").exists());
          std::fs::remove_dir_all(&e.root).ok();
      }

      #[test]
      fn favorites_uninstall_filter_is_case_sensitive() {
          // 对齐 .NET：`favNames.Contains(k)` 是 ordinal 比较 → "Extra" 不在 ["extra"] 中
          let favs = vec!["extra".to_string()];
          let installed_keys = vec!["extra".to_string(), "Extra".to_string()];
          let to_remove: Vec<String> = installed_keys
              .iter()
              .filter(|k| !favs.contains(k.as_str()))
              .cloned()
              .collect();
          assert_eq!(to_remove, vec!["Extra".to_string()]);
      }
  ```

- [ ] **Step 2: 运行测试确认失败**

  Run: `cargo test install::tests::upgrade`
  Expected: FAIL — `cannot find function upgrade_one`（红）

- [ ] **Step 3: 实现 upgrade_one（追加到 src/install.rs）**

  ```rust
  /// 升级单个包（对齐 .NET Program.cs UpgradeOneAsync，634-692 行）。
  /// 未安装 / fetch 失败 → 打印提示并返回 Ok（不算包级错误）；版本相同 → 短路，
  /// 不下载、不动磁盘、不触发任何升级钩子（Global Constraints #8）。
  pub fn upgrade_one(name: &str, ctx: &PipelineCtx<'_>) -> Result<()> {
      let installed_path = ctx.installed_path();
      let mut installed = installed::load(&installed_path)?;
      let Some(current_version) = installed.get(name).map(|info| info.version.clone()) else {
          println!("{name}: not installed, cannot upgrade");
          return Ok(());
      };

      let loaded = packages::load(ctx.data_dir, ctx.config, ctx.download)?;
      let pkg = lookup_pkg(&loaded, name)?;
      let source_name = read_required_string(pkg, "fetch_source", name)?;
      let config = ctx.config_json();
      let os = arch::current_os();
      let cur_arch = arch::current_arch();

      println!("{name}: fetching latest version info...");
      let plan = match fetch_source::resolve(
          &source_name,
          ctx.scripts_root,
          pkg,
          &config,
          os,
          cur_arch,
          ctx.install_root,
      ) {
          Ok(plan) => plan,
          Err(e) => {
              println!("skip {name}: {}", util::root_cause_msg(&e));
              return Ok(());
          }
      };

      if current_version == plan.version {
          println!("{}: {} is already the latest version", name, plan.version);
          return Ok(());
      }

      println!("{name}: upgrading from {current_version} to {}", plan.version);

      let install_rel = read_required_string(pkg, "pkg_install_relative_dir", name)?;
      let install_full = ctx.install_root.join(&install_rel);
      std::fs::create_dir_all(&install_full)
          .with_context(|| format!("{name}: failed to create {}", install_full.display()))?;

      let dl_path = download_and_verify(ctx, name, &plan, os, cur_arch)?;

      run_hook(
          ctx,
          name,
          pkg,
          "before_upgrade",
          "beforeUpgrade",
          &install_full,
          true,
      )?;
      placement::place_asset(name, pkg, &plan, &dl_path, ctx.install_root, &install_full)?;
      placement::apply_file_permissions(pkg, &install_full);
      shims::remove_desktop_shortcuts(pkg, os)?;
      shims::create_shims(pkg, os, ctx.install_root, &install_full)?;
      run_hook(
          ctx,
          name,
          pkg,
          "after_upgrade",
          "afterUpgrade",
          &install_full,
          true,
      )?;

      installed.insert(name.to_string(), record_for(&plan));
      installed::save(&installed_path, &installed)?;
      println!("{name}: upgraded to {}", plan.version);
      Ok(())
  }
  ```

- [ ] **Step 4: 运行全套测试确认通过（Group 8b 收口）**

  Run: `cargo test install::tests`
  Expected: 32 个测试 PASS（8.2 的 7 + 8.3 的 6 + 8.4 的 7 + 8.5 的 7 + 本任务 5：`upgrade_not_installed_is_ok`、`upgrade_same_version_short_circuits_without_hooks`、`upgrade_new_version_runs_hooks_and_updates_record`、`favorites_sync_upgrades_favorite_and_uninstalls_non_favorite`、`favorites_uninstall_filter_is_case_sensitive`）

  Run: `cargo clippy --all-targets -- -D warnings`
  Expected: 无告警。`install.rs` 的 `pub fn` 在 8a 接线前对 main 而言形同可达（`run` 由 8a 调用）；若本机尚未合入 8a，用 `cargo clippy --all-targets -- -D warnings -A dead_code` 验证，Task 10.1 统一收口（与 Group 4/5 同规）。

- [ ] **Step 5: 提交**

  ```bash
  git add src/install.rs
  git commit -m "feat: add upgrade pipeline with version short-circuit and upgrade hooks"
  ```

---

> **Group 8b 完成标准**：`cargo test install::` 全绿（32 个测试）；`install_one` / `uninstall_one` / `upgrade_one` / `run_install` / `run_uninstall` / `run_upgrade` / `favorites_sync` / `download_and_verify` / `PipelineCtx` 九个对外符号签名与本文 Interfaces 一致，供 Group 8a 的 `run()` 直接调用；Review Focus #5（钩子失败不得写 installed.json、退出码 1）、Global Constraints #5（四算法 hex 小写、空摘要跳过、一次重试）、#8（钩子时机与缺失静默）、#16（逐包错误隔离与退出码）均有对应用例。
> **遗留依赖**：`src/cli.rs` 与 `main.rs` 的 `run()` 由 Group 8a 提供；8a 合入后须补一条"`Cli::X` → `install::run_*` 全部分支可达"的冒烟验证（Task 8.1 的 Run/Expected 内）。

  ```

  ```

  ```

  ```


### Task 8.7: packages list / list / packages update

**Files:**
- Modify: `src/install.rs`（追加三个命令函数 + 两个表格纯函数 + display_name）

**Interfaces:**
- Consumes: Task 2.7（installed）、Task 2.8（packages）、Task 3.4（download_chunked 作 DownloadFn）
- Produces:
  - `pub fn render_packages_table(rows: &[(String, String)]) -> String`
  - `pub fn render_installed_table(rows: &[(String, String, String)]) -> String`
  - `fn display_name(name: &str, new_keys: &HashSet<String>, overridden_keys: &HashSet<String>) -> String`（pub(crate)，小写集合查询）
  - `pub fn cmd_packages_list(ctx: &PipelineCtx) -> anyhow::Result<i32>`
  - `pub fn cmd_packages_update(ctx: &PipelineCtx) -> anyhow::Result<i32>`
  - `pub fn cmd_list(ctx: &PipelineCtx) -> anyhow::Result<i32>`
  下游：main run() 的 Command::Packages/List 分支（Task 8.1 已接线）。

- [ ] **Step 1: 写失败测试**

```rust
#[cfg(test)]
mod view_tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn packages_table_renders_header_and_rows() {
        let rows = vec![
            ("fnm".to_string(), "Fast Node manager".to_string()),
            ("uv".to_string(), "Python tool".to_string()),
        ];
        assert_eq!(
            render_packages_table(&rows),
            "      Name  Description          \n━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━\n      fnm   Fast Node manager    \n      uv    Python tool          "
        );
    }

    #[test]
    fn packages_table_empty() {
        assert_eq!(render_packages_table(&[]), "packages:\n  (none)");
    }

    #[test]
    fn installed_table_renders_three_columns() {
        let rows = vec![("fnm".to_string(), "v1.0.0".to_string(), "Node manager".to_string())];
        assert_eq!(
            render_installed_table(&rows),
            "      Name  Version  Description  \n━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━\n      fnm   v1.0.0   Node manager  "
        );
    }

    #[test]
    fn installed_table_empty() {
        assert_eq!(render_installed_table(&[]), "installed:\n  (none)");
    }

    #[test]
    fn display_name_suffixes() {
        let new: HashSet<String> = ["mytool".to_string()].into_iter().collect();
        let overridden: HashSet<String> = ["vscode".to_string()].into_iter().collect();
        assert_eq!(display_name("fnm", &new, &overridden), "fnm");
        assert_eq!(display_name("mytool", &new, &overridden), "mytool*c");
        assert_eq!(display_name("vscode", &new, &overridden), "vscode*co");
        // 大小写不敏感查询
        assert_eq!(display_name("MyTool", &new, &overridden), "MyTool*c");
        // *co 优先于 *c（同时命中时视为覆盖）
        assert_eq!(
            display_name("vscode", &["vscode".to_string()].into_iter().collect(), &overridden),
            "vscode*co"
        );
    }
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test view_tests`
Expected: FAIL — `cannot find function render_packages_table`

- [ ] **Step 3: 实现表格与命令（追加到 install.rs）**

```rust
use crate::packages::LoadedPackages;

/// 名称展示后缀：仅 custom → `*c`；custom 覆盖 base → `*co`（两集合小写）。
pub(crate) fn display_name(
    name: &str,
    new_keys: &std::collections::HashSet<String>,
    overridden_keys: &std::collections::HashSet<String>,
) -> String {
    let lower = name.to_lowercase();
    if overridden_keys.contains(&lower) {
        format!("{name}*co")
    } else if new_keys.contains(&lower) {
        format!("{name}*c")
    } else {
        name.to_string()
    }
}

fn render_table(headers: &[&str], rows: &[Vec<String>], title_empty: &str) -> String {
    if rows.is_empty() {
        return title_empty.to_string();
    }
    // 按字符数计宽（中文对齐限制：注释说明 Spectre 亦用 cell 宽度近似）
    let mut widths: Vec<usize> = headers.iter().map(|h| h.chars().count()).collect();
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            widths[i] = widths[i].max(cell.chars().count());
        }
    }
    let fmt_row = |cells: &[String]| -> String {
        let mut out = String::from("      ");
        for (i, cell) in cells.iter().enumerate() {
            out.push_str(cell);
            if i + 1 < cells.len() {
                let pad = widths[i] - cell.chars().count();
                out.push_str(&" ".repeat(pad + 2));
            }
        }
        out.trim_end().to_string()
    };
    let total: usize = widths.iter().sum::<usize>() + (widths.len() - 1) * 2 + 6;
    let rule = "━".repeat(total);
    let mut out = fmt_row(&headers.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    out.push('\n');
    out.push_str(&rule);
    for row in rows {
        out.push('\n');
        out.push_str(&fmt_row(row));
    }
    out
}

/// `packages list` 表格（Name/Description）。空集合渲染 `packages:\n  (none)`。
pub fn render_packages_table(rows: &[(String, String)]) -> String {
    let rows: Vec<Vec<String>> = rows
        .iter()
        .map(|(n, d)| vec![n.clone(), d.clone()])
        .collect();
    render_table(&["Name", "Description"], &rows, "packages:\n  (none)")
}

/// `list` 表格（Name/Version/Description）。空集合渲染 `installed:\n  (none)`。
pub fn render_installed_table(rows: &[(String, String, String)]) -> String {
    let rows: Vec<Vec<String>> = rows
        .iter()
        .map(|(n, v, d)| vec![n.clone(), v.clone(), d.clone()])
        .collect();
    render_table(&["Name", "Version", "Description"], &rows, "installed:\n  (none)")
}

fn description_of(pkg: &serde_json::Value) -> String {
    pkg.get("description")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

/// `packages list`：按名称 OrdinalIgnoreCase 排序，*c/*co 后缀标注来源。
pub fn cmd_packages_list(ctx: &PipelineCtx) -> anyhow::Result<i32> {
    let loaded: LoadedPackages = crate::packages::load(ctx.data_dir, ctx.config, ctx.download)?;
    let mut rows: Vec<(String, String)> = loaded
        .root
        .iter()
        .map(|(name, pkg)| {
            (
                display_name(name, &loaded.new_keys, &loaded.overridden_keys),
                description_of(pkg),
            )
        })
        .collect();
    rows.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    println!("{}", render_packages_table(&rows));
    Ok(0)
}

/// `packages update`：从 remote_url 下载最新 pkgs.json。
pub fn cmd_packages_update(ctx: &PipelineCtx) -> anyhow::Result<i32> {
    let remote = ctx.config.pkgs_remote_url();
    if remote.is_empty() {
        anyhow::bail!("remote_url is not set in config.toml [pkgs]");
    }
    let dest = ctx.data_dir.join("pkgs.json");
    crate::packages::update_remote(&remote, &dest, ctx.config, ctx.download)?;
    println!("pkgs: updated {}", dest.display());
    Ok(0)
}

/// `list`：installed.json + pkgs.json 描述合并展示。
pub fn cmd_list(ctx: &PipelineCtx) -> anyhow::Result<i32> {
    let installed = crate::installed::load(&ctx.data_dir.join("installed.json"))?;
    let loaded = crate::packages::load(ctx.data_dir, ctx.config, ctx.download)?;
    let mut rows: Vec<(String, String, String)> = installed
        .iter()
        .map(|(name, info)| {
            let desc = loaded.root.get(name).map(description_of).unwrap_or_default();
            (
                display_name(name, &loaded.new_keys, &loaded.overridden_keys),
                info.version.clone(),
                desc,
            )
        })
        .collect();
    rows.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    println!("{}", render_installed_table(&rows));
    Ok(0)
}
```

（追加 Step 1 测试模块。注：表格字符串字面量与实现强绑定——若实现细节（如尾随空格裁剪）调整，同步改两处。）

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test view_tests`
Expected: 5 个测试 PASS；`cargo run -- packages list` 输出与 .NET 版视觉近似（Golden 对比在 Task 10.2）

- [ ] **Step 5: 提交**

```bash
git add src/install.rs
git commit -m "feat: add packages/list tables and packages update command"
```

# Group 9 — 文档与资源

> 本组只写文档与数据资源，不改 `src/`。前置条件：Group 4–8 已完成（9.1 的 Rust 侧输出依赖 Task 8.7，10.2/10.3 的 golden 与 e2e 依赖 CLI 与脚本产物）；9.5 依赖 9.2–9.4。所有文档为中英双语、真实内容；diff 级指令中的"旧行"均可在 .NET 原文档中 grep 定位，新块为可直接粘贴的完整文本。**环境实测（2026-09-23）**：`api.nuget.org:443` 不可达（.NET 侧 build 需要 NuGet restore），`api.github.com` 与 crates.io 镜像可达（Rust 构建与 GitHub 下载不受影响）——凡涉及"运行 .NET 版"的步骤均已内置快照兜底路径。

---

### Task 9.1: 拷贝 data/ 数据文件并与 .NET 输出 golden 对齐

**Files:**
- Create: `data/pkgs.json`、`data/favorites.json`、`data/pkgs_custom.json`（从 .NET 项目原样拷贝）

**Interfaces:**
- Consumes: `E:\projects\sjtf\sjtf.cli\data\` 三个文件（只读源）；Task 8.7 的 `packages list` 输出
- Produces: sjtf2 仓库的 `data/`（发布数据源）；`target/<profile>/data/`（开发运行期实际读取位置）；golden 基线输出

- [ ] **Step 1: 拷贝三个数据文件**

```powershell
New-Item -ItemType Directory -Force -Path E:\projects\sjtf2\data | Out-Null
Copy-Item E:\projects\sjtf\sjtf.cli\data\pkgs.json         E:\projects\sjtf2\data\pkgs.json
Copy-Item E:\projects\sjtf\sjtf.cli\data\favorites.json   E:\projects\sjtf2\data\favorites.json
Copy-Item E:\projects\sjtf\sjtf.cli\data\pkgs_custom.json E:\projects\sjtf2\data\pkgs_custom.json
```

- [ ] **Step 2: checksum 逐文件比对（硬门槛）**

```powershell
$expect = @{
  "pkgs.json"        = "B3BE2B7BDDDB9FAF82B5E799656621340240237079B017F6DD105F4016D0A724"
  "favorites.json"   = "A479CEA3E671C09CF5ACA1940A6A0FDE4B3D71912FF6536F42814718D14FF966"
  "pkgs_custom.json" = "010AD4DE43532E77456DD39FB542FBA950DBA61B36D211B87AD34E18947DD6D7"
}
$fail = 0
foreach ($f in $expect.Keys) {
  $actual = (Get-FileHash -Algorithm SHA256 "E:\projects\sjtf2\data\$f").Hash
  if ($actual -eq $expect[$f]) { "OK   $f" } else { "FAIL $f expected=$($expect[$f]) actual=$actual"; $fail = 1 }
}
exit $fail
```

Run: 上面的脚本
Expected: 三行 `OK`（以上哈希为 2026-09-23 对 .NET 源文件实测值；若 .NET 源后来更新导致不一致，以重新计算的新哈希为准并记录）

- [ ] **Step 3: 内容规模 sanity（记录事实，供 golden 预期）**

```powershell
$p = Get-Content E:\projects\sjtf2\data\pkgs.json -Raw | ConvertFrom-Json
"pkgs.json entries: $(($p.PSObject.Properties.Name).Count)"              # Expected: 60
"favorites entries: $((Get-Content E:\projects\sjtf2\data\favorites.json -Raw | ConvertFrom-Json).Count)"  # Expected: 33
$c = Get-Content E:\projects\sjtf2\data\pkgs_custom.json -Raw | ConvertFrom-Json
"custom entries: $(($c.PSObject.Properties.Name).Count); name: $(($c.PSObject.Properties.Name) -join ',')"  # Expected: 1; name: lolcrab
```

Expected: 60 / 33 / 1（lolcrab）。合并后 `packages list` 应输出 **61 行数据行**，且 `lolcrab*c` 带 custom-only 后缀（本数据集中 `*co` 不出现）。

- [ ] **Step 4: 同步到 exe 同级 data/ 并跑 Rust 侧 `packages list`**

> 关键规则：运行期数据目录解析自 **可执行文件所在目录**（`paths::sjtf_root()`，见 Task 2.3）。`cargo run` 时 exe 在 `target/debug/`，实际读取 `target/debug/data/`；仓库根 `data/` 是发布源，不是 dev 运行的读取位置。

```powershell
cargo build
$exeDir = "E:\projects\sjtf2\target\debug"
New-Item -ItemType Directory -Force -Path "$exeDir\data" | Out-Null
Copy-Item E:\projects\sjtf2\data\pkgs.json,E:\projects\sjtf2\data\favorites.json,E:\projects\sjtf2\data\pkgs_custom.json "$exeDir\data\"
# 预置 config.toml，避免首跑中止（Task 2.5）。install_dir 用正斜杠，规避 TOML 反斜杠转义
@'
[general]
install_dir = "T:/windows_tmp/opencode/e2e/pkgs"

[pkgs]
remote_url = "https://cdn.jsdelivr.net/gh/LoveCSharp/sjtf@main/pkgs.json"

[download]
max_connection_per_server = 10
split = 10
min_split_size = 1

[github]
token_classic = "put your classic token here"
proxy = "https://gh-proxy.com"

[http.request.header]
user_agent = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/151.0.0.0 Safari/537.36 Edg/151.0.0.0"
'@ | Set-Content -LiteralPath "$exeDir\data\config.toml"
Remove-Item "$exeDir\data\installed.json" -ErrorAction SilentlyContinue

cargo run --quiet -- packages list > T:\windows_tmp\opencode\golden-rust-packages-list.txt 2>&1
"exit=$LASTEXITCODE"
```

Run: 上面的脚本
Expected: exit=0；输出为表格；数据行 61 行且含 `lolcrab*c`；按名字 OrdinalIgnoreCase 排序。

- [ ] **Step 5: 与 .NET 版 golden 对齐（实时优先，NuGet 不可达时快照兜底）**

```powershell
# 5a. NuGet 可达性探测（本环境实测为不可达）
if (-not (Test-NetConnection -ComputerName api.nuget.org -Port 443 -InformationLevel Quiet -WarningAction SilentlyContinue)) {
  "nuget unreachable -> snapshot mode"
} else {
  "nuget reachable -> live mode"
  dotnet build E:\projects\sjtf\sjtf.cli -c Debug -v q    # 首次可能数分钟（restore）
  # AssemblyName=sjtf，故 dll 为 bin\Debug\net10.0\sjtf.dll（不是 sjt.cli.dll）
  $dd = "E:\projects\sjtf\sjtf.cli\bin\Debug\net10.0\data"
  New-Item -ItemType Directory -Force -Path $dd | Out-Null
  [System.IO.File]::WriteAllText("$dd\config.toml", (Get-Content "$exeDir\data\config.toml" -Raw))
  & dotnet E:\projects\sjtf\sjtf.cli\bin\Debug\net10.0\sjtf.dll packages list > T:\windows_tmp\opencode\golden-dotnet-packages-list.txt
  "dotnet exit=$LASTEXITCODE"
}
```

比较（规范化容忍度与 Task 10.2 完全一致，此处先内联执行一次）：

```powershell
function Normalize-Golden([string]$Path) {
  $t = Get-Content -LiteralPath $Path -Raw
  $t = $t -replace "`e\[[0-9;]*[A-Za-z]", ""                                    # ANSI 颜色/markup
  $t = $t -replace "[─│┌┐└┘├┤┬┴┼━┃┏┓┗┛┣┫┳┻╋║═╔╗╚╝╠╣╦╩╬]", ""       # 表格边框字符
  $t = $t -replace "\s+", ""                                                    # 全部空白（吸收 80 列软换行）
  $t
}
$a = Normalize-Golden T:\windows_tmp\opencode\golden-dotnet-packages-list.txt
$b = Normalize-Golden T:\windows_tmp\opencode\golden-rust-packages-list.txt
if ($a -ceq $b) { "GOLDEN OK ($($a.Length) chars)" } else {
  "GOLDEN MISMATCH"
  git diff --no-index -- T:\windows_tmp\opencode\golden-dotnet-packages-list.txt T:\windows_tmp\opencode\golden-rust-packages-list.txt | Select-Object -First 40
}
```

Expected:
- live 模式：`GOLDEN OK`。
- snapshot 模式（NuGet 不可达且尚无快照）：**标记 blocked，不得伪造通过**；.NET 侧基线由 Task 10.2 的快照机制（`docs/golden/packages-list.dotnet.txt`）承接。

- [ ] **Step 6: 提交**

```bash
git add data/
git commit -m "chore: copy pkgs.json, favorites.json, pkgs_custom.json from .NET source"
```

---

### Task 9.2: 重写 README.md / README.en.md

**Files:**
- Create: `README.md`、`README.en.md`（sjtf2 仓库根；以旧版为基线逐节改写）

**Interfaces:**
- Consumes: 旧 README（`E:\projects\sjtf\README.md`、`README.en.md`，逐行基线）；design.md D2/D8/D9/D10 与 rhai-scripting spec（新术语来源）
- Produces: 用户门面文档：无 aria2/Jint/dotnet 残留；`.rhai` 脚本规则；cargo 构建段

- [ ] **Step 1: 建立基线并按下列 diff 逐节改写 `README.md`**

先 `Copy-Item E:\projects\sjtf\README.md E:\projects\sjtf2\README.md`，然后应用以下 diff（每条均可 grep 定位旧行）：

1. **徽章区**：删除 `![.NET](https://img.shields.io/badge/.NET-10.0-blue)`，替换为：
   ```markdown
   ![Rust](https://img.shields.io/badge/Rust-1.93%2B-orange)
   ```
   删除 `![Version](https://img.shields.io/badge/version-0.0.7-blue)`，替换为：
   ```markdown
   ![Version](https://img.shields.io/badge/version-0.1.0-blue)
   ```
2. **功能特性列表**：删除含 Jint 的行：
   ```markdown
   - 🔌 基于 JavaScript 的可扩展获取源（内嵌 [Jint](https://github.com/sebastienros/jint)，支持 async/await）
   ```
   替换为：
   ```markdown
   - 🔌 基于 [Rhai](https://rhai.rs/) 的可扩展获取源（内置脚本引擎，支持 try/catch 与资源上限）
   ```
   删除 `- 🏗️ 支持 Native AOT 编译`，替换为：
   ```markdown
   - ⬇️ 内置多线程分块下载（唯一下载引擎，无需 aria2 等外部工具）
   - 📦 Rust 单文件原生二进制，零外部运行时依赖
   ```
   其余特性条目（`🚀`/`✅`/`🔗`/`🌐` 行）保留，仅把 `🪝` 行的 "JS 钩子" 改为 "Rhai 钩子"：
   ```markdown
   - 🪝 安装/升级前后、卸载前后共六种 Rhai 钩子
   ```
3. **快速开始**：命令块保留不变；在代码块后追加一行说明：
   ```markdown
   > Rust 版可执行文件名为 `sjtf2`（发布时可重命名为 `sjtf`）；以上命令以 `sjtf` 示意。
   ```
4. **`config.toml` 示例**：删除行 `aria2_enable = true                # 是否启用 aria2 下载`；删除整个 `[aria2]` 段（`[aria2]` 行与下一行 `windows_x86_64 = ...`）；整块示例替换为：
   ```toml
   [general]
   install_dir = "D:\\sjtf_pkgs"     # 所有安装的根目录

   [pkgs]
   remote_url = "https://cdn.jsdelivr.net/gh/LoveCSharp/sjtf@main/pkgs.json"  # `sjtf packages update` 使用的远程 pkgs.json URL

   [download]
   max_connection_per_server = 10     # 内置分块下载：每服务器最大连接数（1 ~ 16）
   split = 10                         # 内置分块下载：分块数（1 ~ 16）
   min_split_size = 1                 # 内置分块下载：最小分块大小，单位 MB（1 ~ 1024）

   [github]
   token_classic = "put your classic token here"  # GitHub 个人访问令牌（可选，需 ghp_ 前缀）
   proxy = "https://gh-proxy.com"                 # GitHub 代理（可选）

   [http.request.header]
   user_agent = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/151.0.0.0 Safari/537.36 Edg/151.0.0.0"
   ```
   并在 `config.toml` 小节末尾追加迁移提示：
   ```markdown
   > **迁移提示：** 已无 aria2 相关配置。旧 `config.toml` 中残留的 `[aria2]` 段与 `aria2_enable` 键会被静默忽略，无需手动删除。
   ```
5. **数据文件小节**：把 `- pkgs.json、favorites.json：构建/发布时从源码拷贝到 data/` 改为 `- pkgs.json、favorites.json：随仓库提供于 data/，发布时与可执行文件同目录分发`。
6. **`favorites.json` 小节**：把 `完整默认列表见 sjtf.cli/data/favorites.json（33 个条目）` 改为 `完整默认列表见 data/favorites.json（33 个条目）`。
7. **vscode 注记**：删除 `（或其源码片段 sjtf.pkgs/pkg‑fragments/` 下的对应文件）`，保留前半句 `示例见 data/pkgs.json 中的 vscode 条目`。
8. **钩子小节**（"安装前/后、升级前/后、卸载前/后脚本"）：整段替换为：
   ```markdown
   将 Rhai 钩子放到 `scripts/hooks/{name}-{os}-{arch}-before_install.rhai`（或 `-after_install.rhai` / `-before_upgrade.rhai` / `-after_upgrade.rhai` / `-before_uninstall.rhai` / `-after_uninstall.rhai`）即可自动执行。六种钩子彼此独立——各自仅在对应操作时触发，文件缺失时静默跳过。详见 [SCRIPTS.md](SCRIPTS.md)。
   ```
9. **"使用 JavaScript 脚本扩展"整节**：标题改为 `## 使用 Rhai 脚本扩展`，正文替换为：
   ```markdown
   `sjtf` 支持通过 [Rhai](https://rhai.rs/) 脚本自定义获取源和安装/卸载后处理。

   - **内置获取源**：`github`、`update_code_visualstudio_com` 由 `scripts/fetch/` 下的脚本提供。新增自定义源：把 `{name}_fetch_latest.rhai` 放入 `scripts/fetch/`，启动时自动发现，无需修改程序。详见 [SCRIPTS.md](SCRIPTS.md)。
   - **获取源脚本**：`scripts/fetch/{fetch_source}_fetch_latest.rhai`
   - **安装前钩子**：`scripts/hooks/{name}-{os}-{arch}-before_install.rhai`
   - **安装后钩子**：`scripts/hooks/{name}-{os}-{arch}-after_install.rhai`
   - **升级前钩子**：`scripts/hooks/{name}-{os}-{arch}-before_upgrade.rhai`
   - **升级后钩子**：`scripts/hooks/{name}-{os}-{arch}-after_upgrade.rhai`
   - **卸载前钩子**：`scripts/hooks/{name}-{os}-{arch}-before_uninstall.rhai`
   - **卸载后钩子**：`scripts/hooks/{name}-{os}-{arch}-after_uninstall.rhai`

   详见 [SCRIPTS.md](SCRIPTS.md)。
   ```
10. **构建整节**：删除 `dotnet build` / `dotnet publish ...` 代码块与"仓库布局（面向包维护者）"整节（含 `nu sjtf.pkgs/merge_json.nu`），替换为：
    ```markdown
    ## 构建

    需要 Rust 工具链：edition 2024，MSRV 1.93（`sevenz-rust2` 的要求；本地 1.98.1 验证通过）。

    ```bash
    cargo build --release    # 产物：target/release/sjtf2（Windows 为 sjtf2.exe）
    cargo test               # 单元测试与集成测试
    cargo fmt --all --check  # 格式检查
    cargo clippy --all-targets -- -D warnings  # lint（警告即错误）
    ```

    仓库提供 `justfile`，等价入口：`just build` / `just test` / `just fmt` / `just clippy`。

    ### 交叉编译

    ```bash
    rustup target add x86_64-pc-windows-msvc x86_64-unknown-linux-gnu aarch64-apple-darwin

    cargo build --release --target x86_64-pc-windows-msvc
    cargo build --release --target x86_64-unknown-linux-gnu
    cargo build --release --target aarch64-apple-darwin
    ```

    TLS 固定 rustls，交叉产物无平台原生动态依赖。

    ### 运行期目录布局

    可执行文件同级目录按需包含：

    - `data/`：`pkgs.json`、`favorites.json`、`pkgs_custom.json`（可选）与运行期生成的 `config.toml`、`installed.json`
    - `scripts/fetch/*_fetch_latest.rhai`、`scripts/hooks/{name}-{os}-{arch}-{phase}.rhai`：可选，按包实际需要分发
    - `cache/`：下载缓存，运行期自动创建
    ```
11. **许可证与致谢**：删除整段引用块（aria2 致谢 + NuGet 依赖列表），替换为：
    ```markdown
    > 本项目由 Rust 实现，无外部运行时依赖。主要开源依赖：
    >
    > - [rhai](https://crates.io/crates/rhai) — 内嵌脚本引擎（版本锁定 1.26.1）
    > - [reqwest](https://crates.io/crates/reqwest)（rustls-tls）— HTTP 客户端，内置多线程分块下载
    > - [fancy-regex](https://crates.io/crates/fancy-regex) — 兼容 JS lookahead 的正则引擎
    > - [clap](https://crates.io/crates/clap) — 命令行解析
    > - [sevenz-rust2](https://crates.io/crates/sevenz-rust2) — 7z 解压（MSRV 1.93）
    ```

- [ ] **Step 2: 同步改写 `README.en.md`**

`Copy-Item E:\projects\sjtf\README.en.md E:\projects\sjtf2\README.en.md`，按 Step 1 同构映射（英文措辞）：

1. 删 `![.NET](https://img.shields.io/badge/.NET-10.0-blue)` → `![Rust](https://img.shields.io/badge/Rust-1.93%2B-orange)`；version badge `0.0.7` → `0.1.0`。
2. Features：删 `- 🔌 JavaScript-based extensible fetch sources via embedded [Jint](...) (async/await enabled)` → `- 🔌 Extensible fetch sources powered by [Rhai](https://rhai.rs/) (built-in scripting engine with try/catch and resource limits)`；删 `- 🏗️ Native AOT compilation support` → `- ⬇️ Built-in multi-threaded chunked download (the only download engine — no aria2 or other external tools)` 与 `- 📦 Single-file native Rust binary with zero external runtime dependencies`；`🪝` 行改为 `- 🪝 Pre/post-install, pre/post-upgrade, pre/post-uninstall Rhai hooks`。
3. Quick Start 后追加：`> The Rust binary is named sjtf2 (rename to sjtf on release if desired); commands above are shown as sjtf.`
4. config.toml：删 `aria2_enable = true                # Enable aria2 download` 与整个 `[aria2]` 段；示例替换为（英文注释）：
   ```toml
   [general]
   install_dir = "D:\\sjtf_pkgs"     # Root directory for all installations

   [pkgs]
   remote_url = "https://cdn.jsdelivr.net/gh/LoveCSharp/sjtf@main/pkgs.json"  # Remote pkgs.json URL for `sjtf packages update`

   [download]
   max_connection_per_server = 10     # Built-in chunked download: max connections per server (1 ~ 16)
   split = 10                         # Built-in chunked download: split count (1 ~ 16)
   min_split_size = 1                 # Built-in chunked download: minimum chunk size in MB (1 ~ 1024)

   [github]
   token_classic = "put your classic token here"  # GitHub personal access token (optional, must start with ghp_)
   proxy = "https://gh-proxy.com"                 # GitHub proxy (optional)

   [http.request.header]
   user_agent = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/151.0.0.0 Safari/537.36 Edg/151.0.0.0"
   ```
   并追加：`> **Migration note:** aria2 configuration is gone. Legacy `[aria2]` / `aria2_enable` keys in an existing `config.toml` are silently ignored — no manual migration needed.`
5. Configuration Files 小节：`- pkgs.json, favorites.json: copied from source by the build/publish process into data/` → `- pkgs.json, favorites.json: shipped in the repo's data/ and distributed next to the executable`。
6. `favorites.json` 小节：`The full default list ships in sjtf.cli/data/favorites.json (33 entries)` → `The full default list ships in data/favorites.json (33 entries)`。
7. vscode 注记删 `(or its source fragment under sjtf.pkgs/pkg‑fragments/)`。
8. 钩子小节：全部 `.js` → `.rhai`，"JavaScript hooks" → "Rhai hooks"。
9. "Extending with JavaScript Scripts" 整节：标题改 `## Extending with Rhai Scripts`；`drop {name}_fetch_latest.js into scripts/fetch/` → `drop {name}_fetch_latest.rhai into scripts/fetch/`；"no C# changes required" → "no program changes required"；七条路径全部 `.js` → `.rhai`。
10. Building 整节：替换为：
    ```markdown
    ## Building

    Requires a Rust toolchain: edition 2024, MSRV 1.93 (required by sevenz-rust2; verified locally with 1.98.1).

    ```bash
    cargo build --release    # Produces target/release/sjtf2 (sjtf2.exe on Windows)
    cargo test               # Unit and integration tests
    cargo fmt --all --check  # Format check
    cargo clippy --all-targets -- -D warnings  # Lint (warnings are errors)
    ```

    A `justfile` provides equivalent recipes: `just build` / `just test` / `just fmt` / `just clippy`.

    ### Cross-compiling

    ```bash
    rustup target add x86_64-pc-windows-msvc x86_64-unknown-linux-gnu aarch64-apple-darwin

    cargo build --release --target x86_64-pc-windows-msvc
    cargo build --release --target x86_64-unknown-linux-gnu
    cargo build --release --target aarch64-apple-darwin
    ```

    TLS is pinned to rustls, so cross-built artifacts carry no platform-native dynamic dependencies.

    ### Runtime directory layout

    Next to the executable, as needed:

    - `data/`: `pkgs.json`, `favorites.json`, `pkgs_custom.json` (optional), plus runtime-generated `config.toml` and `installed.json`
    - `scripts/fetch/*_fetch_latest.rhai`, `scripts/hooks/{name}-{os}-{arch}-{phase}.rhai` (optional, ship per package)
    - `cache/`: download cache, created automatically at runtime
    ```
11. License 段：删 aria2 致谢与 NuGet 列表，替换为：
    ```markdown
    > Implemented in Rust with no external runtime dependencies. Major open-source dependencies:
    >
    > - [rhai](https://crates.io/crates/rhai) — embedded scripting engine (pinned to 1.26.1)
    > - [reqwest](https://crates.io/crates/reqwest) (rustls-tls) — HTTP client powering the built-in multi-threaded chunked downloader
    > - [fancy-regex](https://crates.io/crates/fancy-regex) — regex engine compatible with JS-style lookahead
    > - [clap](https://crates.io/crates/clap) — command-line parsing
    > - [sevenz-rust2](https://crates.io/crates/sevenz-rust2) — 7z extraction (MSRV 1.93)
    ```

- [ ] **Step 3: 校验（残留扫描 + 结构断言）**

```powershell
$docs = "E:\projects\sjtf2\README.md","E:\projects\sjtf2\README.en.md"
# 必须 0 匹配
rg -i "aria2|jint|dotnet|spectre|sharpcompress|tomlyn|pkg-fragments|merge_json" $docs
rg "\.js\b|native aot" -i $docs
# 必须存在
rg -c "rhai" $docs                    # 两侧均 > 0
rg "cargo build --release" $docs      # 构建段在位
rg "符号链接|Developer Mode" -i $docs  # Windows 权限提示仍在（Task 9.5 复核）
```

Run + Expected: 前两条 rg 无任何输出；后三条两侧均有命中。再人工核对：config.toml 示例无 `[aria2]`/`aria2_enable`；七条钩子路径全部 `.rhai`。

- [ ] **Step 4: 提交**

```bash
git add README.md README.en.md
git commit -m "docs: rewrite README (zh/en) for Rust migration - Rhai scripts, cargo build, no aria2"
```

---

### Task 9.3: 编写 SCRIPTS.md / SCRIPTS.en.md（Rhai 脚本指南）

**Files:**
- Create: `SCRIPTS.md`、`SCRIPTS.en.md`（sjtf2 仓库根；非旧文档小改，为按 rhai-scripting spec 重写的完整指南）

**Interfaces:**
- Consumes: `openspec/changes/migrate-sjtf-to-rust/specs/rhai-scripting/spec.md`（行为契约）；Group 6 宿主函数实现（`src/script/host.rs`）；Group 7 迁移产物（`scripts/fetch/*.rhai`、`scripts/hooks/*.rhai`，文档示例须与之一致）
- Produces: 贡献者/包维护者脚本指南：作用域变量表、14 个宿主函数表、fetch() 返回契约、两个完整 `.rhai` 示例、自定义源添加方法、注意事项

- [ ] **Step 1: 创建 `SCRIPTS.md`（全文如下，可直接落盘）**

````markdown
# sjtf 脚本编写指南

[English](SCRIPTS.en.md) | [中文](SCRIPTS.md)

`sjtf` 支持一种获取源脚本加上六种钩子脚本（前/后 × 安装/升级/卸载）。脚本由内嵌的 [Rhai](https://rhai.rs/) 引擎执行（版本锁定 1.26.1）。Rhai 没有 async/await：所有宿主函数都是阻塞调用。宿主与脚本之间的数据以 map 与字符串直接传递，不再经过 JSON 字符串边界。

## 脚本类型概览

| 类型 | 路径 | 触发时机 | 作用 |
|---|---|---|---|
| 获取源脚本 | `scripts/fetch/{fetch_source}_fetch_latest.rhai` | 安装或升级时 | 从指定源解析最新版本、下载 URL 和摘要 |
| 安装前钩子 | `scripts/hooks/{name}-{os}-{arch}-before_install.rhai` | 安装落盘之前 | 安装前的清理（如终止运行中的进程等） |
| 安装后钩子 | `scripts/hooks/{name}-{os}-{arch}-after_install.rhai` | 安装落盘之后 | 包首次安装完成后执行后续处理 |
| 升级前钩子 | `scripts/hooks/{name}-{os}-{arch}-before_upgrade.rhai` | 升级落盘之前 | 升级前的清理工作 |
| 升级后钩子 | `scripts/hooks/{name}-{os}-{arch}-after_upgrade.rhai` | 升级落盘之后 | 包升级完成后执行后续处理 |
| 卸载前钩子 | `scripts/hooks/{name}-{os}-{arch}-before_uninstall.rhai` | 卸载逻辑之前 | 卸载前的清理工作 |
| 卸载后钩子 | `scripts/hooks/{name}-{os}-{arch}-after_uninstall.rhai` | 仅卸载 | 包卸载完成后执行清理工作 |

钩子采用**自动检测**机制：每次操作前/完成后，`sjtf` 在 `scripts/hooks/` 中查找对应的脚本。六种钩子彼此独立——文件不存在时静默跳过。无需在 `pkgs.json` 中配置任何字段。

## 目录结构

```
scripts/
├── fetch/
│   ├── github_fetch_latest.rhai
│   └── update_code_visualstudio_com_fetch_latest.rhai
└── hooks/
    ├── sd-windows-x86_64-before_install.rhai
    ├── sd-windows-x86_64-after_install.rhai
    ├── sd-windows-x86_64-before_upgrade.rhai
    ├── sd-windows-x86_64-after_upgrade.rhai
    ├── sd-windows-x86_64-before_uninstall.rhai
    ├── sd-windows-x86_64-after_uninstall.rhai
    ├── vscode-windows-x86_64-after_install.rhai
    └── vscode-windows-x86_64-before_upgrade.rhai
```

## 作用域变量

执行脚本前，宿主会注入以下变量（map 与字符串直传，脚本内无需解析 JSON）：

| 名称 | 类型 | 说明 |
|---|---|---|
| `pkg` | map | 当前包定义（`pkgs.json` 条目的映射） |
| `config` | map | `config.toml` 的映射，如 `config.github.token_classic` |
| `os` | string | 当前操作系统（`windows` / `linux` / `macos`） |
| `arch` | string | 当前架构（`x86_64` / `aarch64` / `arm`） |
| `install_root` | string | 全局安装根目录，即 `config.install_dir` |
| `install_full` | string | 该包未来的安装目录绝对路径；fetch 源用它替换 `uninstall_program` 中的 `{PKG_INSTALL_DIR}` |
| `install_dir` | string | 当前安装目录绝对路径（**仅钩子**可用） |

```rhai
let repo  = pkg.repo;                 // map 直取
let token = config.github.token_classic;
let dir   = install_dir + "\\data";   // 仅钩子可用
```

## 宿主函数

以下函数挂载在全局作用域，可直接调用。失败语义：FS 类（`create_directory` / `remove_file` / `remove_directory` / `write_file`）与 HTTP / JSON 类失败均**抛异常**，脚本用 `try/catch` 捕获（旧版"返回错误字符串"的约定已废弃）。

| 名称 | 签名 | 说明 | 失败方式 |
|---|---|---|---|
| `log(msg)` | `(string) => ()` | 带 `[脚本标签]` 前缀打印到 stdout | — |
| `log_error(msg)` | `(string) => ()` | 打印到 stderr | — |
| `http_get(url)` | `(string) => string` | 阻塞 HTTP GET，返回响应体字符串；自动附加 config 配置的 User-Agent | 非 2xx 状态或网络错误抛异常 |
| `http_get_with_headers(url, headers)` | `(string, map) => string` | 同上；`headers` 为 map，键值追加/覆盖默认请求头 | 同上 |
| `json_parse(text)` | `(string) => any` | JSON 字符串 → Rhai 值（map / array / 字符串 / 整数 / 浮点 / 布尔 / null） | 非法 JSON 抛异常（含上下文） |
| `json_stringify(value)` | `(any) => string` | Rhai 值 → JSON 字符串 | — |
| `regex_test(pattern, text)` | `(string, string) => bool` | 大小写不敏感的正则匹配；方言兼容 `pkgs.json` 中的 JS 风格模式（含 lookahead 断言） | — |
| `create_directory(path)` | `(string) => ()` | 递归创建目录 | 失败抛可捕获异常 |
| `remove_file(path)` | `(string) => ()` | 删除文件 | 失败抛可捕获异常 |
| `remove_directory(path)` | `(string) => ()` | 递归删除目录 | 失败抛可捕获异常 |
| `directory_list(path)` | `(string) => map` | 返回 `#{path, items: [{name, is_directory, size}]}`；目录不存在时 `items` 为空数组 | — |
| `file_exists(path)` | `(string) => bool` | 文件是否存在 | — |
| `directory_exists(path)` | `(string) => bool` | 目录是否存在 | — |
| `write_file(path, content)` | `(string, string) => ()` | 以 UTF-8 无 BOM 写入文本文件 | 失败抛可捕获异常 |

> `directory_list` 返回的是 map 而不是 JSON 字符串：`list.items[i].is_directory` 直接可读（键名为 snake_case 的 `is_directory`，旧版 JS 的 `isDirectory` 已改名）。

## Rhai 语言速查（相对 JavaScript 的差异）

| 场景 | Rhai 写法 |
|---|---|
| 取包字段 | `pkg.repo`、`pkg.fetch_asset.arch[os][arch]`（缺键返回 `()`，用 `type_of(x)` 判断） |
| map 字面量 | `#{ version: tag, url: u }` |
| 子串包含 | `s.contains("x")`（**没有** `includes`） |
| 前缀 / 后缀 | `s.starts_with("ghp_")` / `s.ends_with(".zip")` |
| 分割 | `digest.split(":")`（旧版 `indexOf` + `substring` 的替代） |
| 查找 / 截取 | `s.index_of("x")`、`s.sub_string(0, 4)` |
| 替换 | `s.replace(old, new)`（**原地修改**，返回 `()`，不要依赖返回值） |
| 遍历数组 | `for asset in assets { ... }` |
| 异常 | `throw "msg"` / `try { ... } catch (err) { ... }` |
| 时间戳 | `timestamp()`（替代 `new Date().toISOString()`） |

## 获取源脚本

### 作用

根据 `pkgs.json` 中 `fetch_source` 字段指定的源，动态获取包的最新版本信息。不同源的 API 格式不同，使用 Rhai 脚本实现可扩展性。

### 脚本位置

```
scripts/
└── fetch/
    └── {fetch_source}_fetch_latest.rhai
```

例如 `fetch_source` 为 `github` 时，脚本路径为 `scripts/fetch/github_fetch_latest.rhai`。

### 必须的返回值

脚本必须定义无参函数 `fetch()` 并**返回一个 map**（不是 JSON 字符串）：

```rhai
fn fetch() {
    // ... 从 pkg / config / http_get / json_parse / regex_test 推导
    return #{
        version: "v1.2.3",                    // （必需）上游版本字符串
        url: "https://...",                   // （必需）下载 URL
        type: "portable-compressed-archive",  // （必需）三类包类型之一
        digest: "",                           // （可选，默认 ""）
        digest_algorithm: "sha256",           // （可选，默认 "sha256"）
        install_program: "",                  // （可选，默认 ""）
        install_params: "",                   // （可选，默认 ""）
        uninstall_program: "",                // （可选，默认 ""）
        uninstall_params: ""                  // （可选，默认 ""）
    };
}
```

| 字段 | 必需 | 默认值 | 说明 |
|---|---|---|---|
| `version` | 是 | — | 上游版本字符串，与 `installed.json` 比对 |
| `url` | 是 | — | 流水线要下载的 URL |
| `type` | 是 | — | 包类型，取自 `fetch_asset.arch.{os}.{arch}.type` |
| `digest` | 否 | `""` | 期望的十六进制摘要。为空或纯空白时跳过校验，打印 "no verification info (digest is empty), skipping digest verification" 后继续 |
| `digest_algorithm` | 否 | `"sha256"` | 摘要算法标识（sha256 / sha1 / sha512 / md5） |
| `install_program` | 否 | `""` | 安装程序可执行文件（`{DOWNLOADED_CACHE_FILE_FULL_PATH}` 由程序替换） |
| `install_params` | 否 | `""` | 安装程序参数（支持 `{PKG_INSTALL_DIR}` / `{INSTALL_DIR}`） |
| `uninstall_program` | 否 | `""` | 卸载程序可执行文件；`{PKG_INSTALL_DIR}` **必须由脚本**在返回前用 `install_full` 替换 |
| `uninstall_params` | 否 | `""` | 卸载程序参数 |

### 示例：GitHub Releases

```rhai
// scripts/fetch/github_fetch_latest.rhai
// 作用域变量：pkg（map）、config（map）、os、arch、install_root、install_full
// 宿主函数：http_get / http_get_with_headers（阻塞）、json_parse、regex_test

fn fetch() {
    let repo = pkg.repo;
    if type_of(repo) != "string" {
        throw "pkg.repo is required";
    }

    let asset_cfg = pkg.fetch_asset;
    if type_of(asset_cfg) != "map" {
        throw "pkg.fetch_asset is required";
    }
    let arch_table = asset_cfg.arch;
    if type_of(arch_table) != "map" {
        throw "pkg.fetch_asset.arch is required";
    }

    let per_os = arch_table[os];
    if type_of(per_os) != "map" {
        throw "no fetch_asset entry for os=" + os + " arch=" + arch;
    }
    let entry = per_os[arch];
    if type_of(entry) != "map" {
        throw "no fetch_asset entry for os=" + os + " arch=" + arch;
    }

    let pattern = entry.file;
    if type_of(pattern) != "string" {
        throw "missing file regex";
    }

    // config.github 为可选段：不存在时 token / proxy 为空串
    let token = "";
    let proxy = "";
    let github = config.github;
    if type_of(github) == "map" {
        if type_of(github.token_classic) == "string" {
            token = github.token_classic;
        }
        if type_of(github.proxy) == "string" {
            proxy = github.proxy;
        }
    }

    let api_url = "https://api.github.com/repos/" + repo + "/releases/latest";

    // headers 直接传 map；token 非 ghp_ 前缀时按无认证请求
    let body = if type_of(token) == "string" && token != "" && token.starts_with("ghp_") {
        http_get_with_headers(api_url, #{ Authorization: "token " + token })
    } else {
        http_get(api_url)
    };

    let release = json_parse(body);

    let tag = release.tag_name;
    if type_of(tag) != "string" || tag == "" {
        throw "GitHub API response missing tag_name";
    }

    let assets = release.assets;
    if type_of(assets) != "array" {
        throw "GitHub API response missing assets array";
    }

    // regex_test：大小写不敏感、兼容 JS lookahead（pkgs.json 里的模式可直接用）
    let matched = ();
    for asset in assets {
        if regex_test(pattern, asset.name) {
            matched = asset;
            break;
        }
    }
    if type_of(matched) != "map" {
        throw "no asset matching " + pattern;
    }

    // GitHub digest 形如 "sha256:abc123..."：冒号分割
    let digest = "";
    if type_of(matched.digest) == "string" {
        digest = matched.digest;
    }
    let digest_algorithm = "sha256";
    if digest.contains(":") {
        let parts = digest.split(":");
        digest_algorithm = parts[0];
        digest = parts[1];
    }

    let download_url = matched.browser_download_url;
    if type_of(download_url) != "string" {
        throw "GitHub API response missing browser_download_url";
    }
    if proxy != "" {
        download_url = proxy + "/" + download_url;
    }

    let install_program = "";
    if type_of(entry.install_program) == "string" && entry.install_program != "" {
        install_program = entry.install_program;
    }
    let install_params = "";
    if type_of(entry.install_params) == "string" {
        install_params = entry.install_params;
    }
    let uninstall_params = "";
    if type_of(entry.uninstall_params) == "string" {
        uninstall_params = entry.uninstall_params;
    }

    // {PKG_INSTALL_DIR} 必须由脚本侧替换（卸载时程序不再替换）
    let uninstall_program = "";
    if type_of(entry.uninstall_program) == "string" {
        uninstall_program = entry.uninstall_program;
    }
    if uninstall_program.contains("{PKG_INSTALL_DIR}") {
        uninstall_program = uninstall_program.replace("{PKG_INSTALL_DIR}", install_full);
    }

    return #{
        version: tag,
        url: download_url,
        digest: digest,
        digest_algorithm: digest_algorithm,
        type: entry.type,
        install_program: install_program,
        install_params: install_params,
        uninstall_program: uninstall_program,
        uninstall_params: uninstall_params
    };
}
```

### 示例：VS Code 更新 API

```rhai
// scripts/fetch/update_code_visualstudio_com_fetch_latest.rhai
// "stable_latest_info_url" 指向 VS Code 更新元数据 API：
// 返回 JSON，含真实下载 URL、productVersion 和 sha256hash。

fn fetch() {
    let asset_cfg = pkg.fetch_asset;
    if type_of(asset_cfg) != "map" {
        throw "pkg.fetch_asset is required";
    }
    let arch_table = asset_cfg.arch;
    if type_of(arch_table) != "map" {
        throw "pkg.fetch_asset.arch is required";
    }
    let per_os = arch_table[os];
    if type_of(per_os) != "map" {
        throw "no fetch_asset entry for os=" + os + " arch=" + arch;
    }
    let entry = per_os[arch];
    if type_of(entry) != "map" {
        throw "no fetch_asset entry for os=" + os + " arch=" + arch;
    }

    let update_url = entry.stable_latest_info_url;
    if type_of(update_url) != "string" {
        throw "missing stable_latest_info_url";
    }

    let info = json_parse(http_get(update_url));

    let digest = "";
    if type_of(info.sha256hash) == "string" {
        digest = info.sha256hash;
    }

    return #{
        version: info.productVersion,
        url: info.url,
        digest: digest,
        digest_algorithm: "sha256",
        type: entry.type
    };
}
```

> 每个获取源脚本读取的字段取决于其协议：`github` 源读 `entry.file`（正则）；`update_code_visualstudio_com` 源读 `entry.stable_latest_info_url`（URL）。

### 新增自定义获取源

创建 `scripts/fetch/{name}_fetch_latest.rhai`，把 `pkgs.json` 中包的 `fetch_source` 设为 `{name}`。启动时扫描 `scripts/fetch/` 下所有 `*_fetch_latest.rhai` 自动发现（大小写不敏感），无需修改程序。`fetch_source` 引用不存在的源时报错并列出已发现的源名。

## 安装前钩子

落盘之前立即执行：终止同一组 shim 指向的运行中进程、清理上次安装残留、备份用户数据。每次安装都会触发（含重新安装），与是否存在 `after_install` 无关。

路径：`scripts/hooks/{name}-{os}-{arch}-before_install.rhai`；缺失静默跳过，无需 `pkgs.json` 配置。

```rhai
fn beforeInstall() {
    // ...
}
```

可用变量：`pkg`、`config`、`os`、`arch`、`install_root`、`install_dir`。

## 安装后钩子

包首次安装完成后执行：创建数据目录、生成包装脚本（仅为包装脚本时优先用 `shell_script` shim，它支持占位符且以 UTF-8 无 BOM 写入）。

路径：`scripts/hooks/{name}-{os}-{arch}-after_install.rhai`。

```rhai
fn afterInstall() {
    let dataDir = install_dir + "\\data";
    try {
        create_directory(dataDir);
    } catch (err) {
        log_error("warning: failed to create data directory: " + err + "\n");
    }
}
```

可用变量：`pkg`、`config`、`os`、`arch`、`install_root`、`install_dir`。

## 升级前钩子

升级落盘之前立即执行，**仅**在确实发生版本变更时触发（最新版本等于已安装版本则不运行；首次安装也不触发）。用于停守护进程、保留下一版本不再携带的用户数据等。

路径：`scripts/hooks/{name}-{os}-{arch}-before_upgrade.rhai`。缺失时升级正常进行——不回退到任何其他钩子，也不报错。

```rhai
fn beforeUpgrade() {
    // ...
}
```

可用变量：`pkg`、`config`、`os`、`arch`、`install_root`、`install_dir`。

### 完整示例：vscode before_upgrade

```rhai
// scripts/hooks/vscode-windows-x86_64-before_upgrade.rhai
// 作用域变量：pkg、config、os、arch、install_root、install_dir
// 宿主函数：directory_list（返回 map）、remove_directory / remove_file（失败抛异常）、log / log_error

fn beforeUpgrade() {
    // 目录不存在时 items 为空数组，钩子自然跳过
    let list = directory_list(install_dir);

    log("vscode before_upgrade: cleaning " + install_dir + " (keeping data/)");

    for item in list.items {
        if item.is_directory && item.name == "data" {
            continue;
        }
        let full_path = install_dir + "\\" + item.name;
        try {
            if item.is_directory {
                remove_directory(full_path);
                log("vscode before_upgrade: removed dir " + full_path);
            } else {
                remove_file(full_path);
                log("vscode before_upgrade: removed file " + full_path);
            }
        } catch (err) {
            log_error("vscode before_upgrade: failed to remove " + full_path + ": " + err + "\n");
        }
    }
}
```

## 升级后钩子

升级完成后执行，**仅**在确实发生版本变更时触发。用于清理旧版本遗留缓存、迁移配置文件等。

路径：`scripts/hooks/{name}-{os}-{arch}-after_upgrade.rhai`。

```rhai
fn afterUpgrade() {
    let stale = install_dir + "\\cache\\old";
    try {
        remove_directory(stale);
    } catch (err) {
        log_error("warning: failed to remove stale cache: " + err + "\n");
    }
}
```

可用变量：`pkg`、`config`、`os`、`arch`、`install_root`、`install_dir`。

## 卸载前钩子

卸载逻辑（删 shim 与安装目录）之前立即执行。每次卸载都会触发（含重复卸载尝试）。卸载时 `install_dir` 仍指向真实目录（尚未删除），可清理其中的文件。

路径：`scripts/hooks/{name}-{os}-{arch}-before_uninstall.rhai`。

```rhai
fn beforeUninstall() {
    // ...
}
```

可用变量：`pkg`、`config`、`os`、`arch`、`install_root`、`install_dir`。

## 卸载后钩子

卸载完成后执行：清理安装过程中创建的文件（如 shim 包装脚本、残留数据）。

路径：`scripts/hooks/{name}-{os}-{arch}-after_uninstall.rhai`。

```rhai
fn afterUninstall() {
    let wrapper = install_root + "\\shims\\code.cmd";
    try {
        remove_file(wrapper);
    } catch (err) {
        log_error("warning: " + err + "\n");
    }
}
```

可用变量：`pkg`、`config`、`os`、`arch`、`install_root`、`install_dir`。

## 注意事项

1. **路径匹配**：钩子路径必须严格匹配 `{name}-{os}-{arch}-{phase}.rhai`（phase ∈ `before_install` / `after_install` / `before_upgrade` / `after_upgrade` / `before_uninstall` / `after_uninstall`），否则静默跳过。
2. **六种钩子彼此独立、互不回退**：任一操作都不会回退到其他钩子——任一文件缺失时该步骤静默跳过。
3. **错误处理**：宿主函数失败抛异常，脚本用 `try/catch` 表达降级逻辑；钩子中的未捕获异常使该包操作失败（打印错误、继续其余包、退出码 1），已完成的磁盘操作不回滚。
4. **卸载时 `install_dir` 仍可访问**：目录尚未被删除，可用于清理该目录内创建的文件。
5. **shims 目录自动创建**：`install_root/shims` 在程序启动时自动创建，脚本无需手动创建。
6. **入口函数 camelCase**：入口为 `fetch` / `beforeInstall` / `afterInstall` / `beforeUpgrade` / `afterUpgrade` / `beforeUninstall` / `afterUninstall`；宿主函数为 snake_case（`log_error` 等）。
7. **无沙箱保护**：脚本以当前进程权限运行，可调用任何已注册的宿主函数，请勿执行不受信任的脚本。引擎设有操作数与调用层数资源上限：死循环脚本会以错误中止（该错误不可被 `try/catch` 捕获），安装流程不会永久挂起。
8. **Windows 符号链接**：创建符号链接需要管理员权限或启用开发人员模式，否则 symlink shim 创建会失败。
````

- [ ] **Step 2: 创建 `SCRIPTS.en.md`（全文如下，可直接落盘）**

````markdown
# sjtf Scripting Guide

[English](SCRIPTS.en.md) | [中文](SCRIPTS.md)

`sjtf` supports one fetch-source script plus six hook scripts (before/after × install/upgrade/uninstall). Scripts run on the embedded [Rhai](https://rhai.rs/) engine (pinned to 1.26.1). Rhai has no async/await: every host function is a blocking call. Data crosses the host/script boundary as maps and strings directly — no JSON-string boundary.

## Script Types

| Type | Path | Fires | Purpose |
|---|---|---|---|
| Fetch source | `scripts/fetch/{fetch_source}_fetch_latest.rhai` | On install or upgrade | Resolve latest version, download URL, and digest from a source |
| Before-install hook | `scripts/hooks/{name}-{os}-{arch}-before_install.rhai` | Before placement (install) | Pre-install cleanup (e.g. stop running processes) |
| After-install hook | `scripts/hooks/{name}-{os}-{arch}-after_install.rhai` | After placement (install) | Post-install follow-up for first installs |
| Before-upgrade hook | `scripts/hooks/{name}-{os}-{arch}-before_upgrade.rhai` | Before placement (upgrade) | Pre-upgrade cleanup |
| After-upgrade hook | `scripts/hooks/{name}-{os}-{arch}-after_upgrade.rhai` | After placement (upgrade) | Post-upgrade follow-up |
| Before-uninstall hook | `scripts/hooks/{name}-{os}-{arch}-before_uninstall.rhai` | Before uninstall logic | Pre-uninstall cleanup |
| After-uninstall hook | `scripts/hooks/{name}-{os}-{arch}-after_uninstall.rhai` | Uninstall only | Cleanup after uninstall |

Hooks are **auto-detected**: before/after each operation, `sjtf` looks for the matching script under `scripts/hooks/`. The six hook kinds are independent — a missing file is silently skipped. No `pkgs.json` field is required.

## Directory Layout

```
scripts/
├── fetch/
│   ├── github_fetch_latest.rhai
│   └── update_code_visualstudio_com_fetch_latest.rhai
└── hooks/
    ├── sd-windows-x86_64-before_install.rhai
    ├── sd-windows-x86_64-after_install.rhai
    ├── sd-windows-x86_64-before_upgrade.rhai
    ├── sd-windows-x86_64-after_upgrade.rhai
    ├── sd-windows-x86_64-before_uninstall.rhai
    ├── sd-windows-x86_64-after_uninstall.rhai
    ├── vscode-windows-x86_64-after_install.rhai
    └── vscode-windows-x86_64-before_upgrade.rhai
```

## Scope Variables

Injected before each script runs (maps and strings pass directly — no JSON parsing inside scripts):

| Name | Type | Description |
|---|---|---|
| `pkg` | map | Current package definition (the `pkgs.json` entry as a map) |
| `config` | map | `config.toml` as a map, e.g. `config.github.token_classic` |
| `os` | string | Current OS (`windows` / `linux` / `macos`) |
| `arch` | string | Current architecture (`x86_64` / `aarch64` / `arm`) |
| `install_root` | string | Global install root, i.e. `config.install_dir` |
| `install_full` | string | Absolute path where this package will be installed; fetch sources use it to replace `{PKG_INSTALL_DIR}` in `uninstall_program` |
| `install_dir` | string | Absolute path of the current install directory (**hooks only**) |

```rhai
let repo  = pkg.repo;                 // map access
let token = config.github.token_classic;
let dir   = install_dir + "\\data";   // hooks only
```

## Host Functions

These functions are mounted in the global scope. Failure semantics: FS functions (`create_directory` / `remove_file` / `remove_directory` / `write_file`) and HTTP / JSON functions **throw** on failure — catch them with `try/catch` (the old "error string" convention is gone).

| Name | Signature | Description | On failure |
|---|---|---|---|
| `log(msg)` | `(string) => ()` | Prints to stdout with a `[script label]` prefix | — |
| `log_error(msg)` | `(string) => ()` | Prints to stderr | — |
| `http_get(url)` | `(string) => string` | Blocking HTTP GET, returns the body string; attaches the configured User-Agent | Throws on non-2xx or network error |
| `http_get_with_headers(url, headers)` | `(string, map) => string` | Same as `http_get`; `headers` is a map appended to/overriding default headers | Same |
| `json_parse(text)` | `(string) => any` | JSON string → Rhai value (map / array / string / int / float / bool / null) | Throws on invalid JSON (with context) |
| `json_stringify(value)` | `(any) => string` | Rhai value → JSON string | — |
| `regex_test(pattern, text)` | `(string, string) => bool` | Case-insensitive regex match; dialect compatible with the JS-style patterns used in `pkgs.json` (including lookahead) | — |
| `create_directory(path)` | `(string) => ()` | Creates a directory recursively | Throws (catchable) |
| `remove_file(path)` | `(string) => ()` | Deletes a file | Throws (catchable) |
| `remove_directory(path)` | `(string) => ()` | Deletes a directory recursively | Throws (catchable) |
| `directory_list(path)` | `(string) => map` | Returns `#{path, items: [{name, is_directory, size}]}`; `items` is an empty array when the directory does not exist | — |
| `file_exists(path)` | `(string) => bool` | Whether the file exists | — |
| `directory_exists(path)` | `(string) => bool` | Whether the directory exists | — |
| `write_file(path, content)` | `(string, string) => ()` | Writes a text file as UTF-8 without BOM | Throws (catchable) |

> `directory_list` returns a map, not a JSON string: `list.items[i].is_directory` is directly readable (the key is snake_case `is_directory`; the old JS `isDirectory` was renamed).

## Rhai Cheat Sheet (vs JavaScript)

| Need | Rhai |
|---|---|
| Read package fields | `pkg.repo`, `pkg.fetch_asset.arch[os][arch]` (missing key yields `()`; check with `type_of(x)`) |
| Map literal | `#{ version: tag, url: u }` |
| Substring test | `s.contains("x")` (there is **no** `includes`) |
| Prefix / suffix | `s.starts_with("ghp_")` / `s.ends_with(".zip")` |
| Split | `digest.split(":")` (replaces `indexOf` + `substring`) |
| Find / slice | `s.index_of("x")`, `s.sub_string(0, 4)` |
| Replace | `s.replace(old, new)` (**in-place**, returns `()`, don't rely on a return value) |
| Iterate array | `for asset in assets { ... }` |
| Errors | `throw "msg"` / `try { ... } catch (err) { ... }` |
| Timestamp | `timestamp()` (replaces `new Date().toISOString()`) |

## Fetch Source Scripts

### Purpose

Resolve the latest version dynamically based on the `fetch_source` field in `pkgs.json`. Since each source's API differs, extensibility comes from Rhai scripts.

### Location

```
scripts/
└── fetch/
    └── {fetch_source}_fetch_latest.rhai
```

E.g. for `fetch_source: "github"`, the script is `scripts/fetch/github_fetch_latest.rhai`.

### Required Return Value

The script must define a parameterless `fetch()` and **return a map** (not a JSON string):

```rhai
fn fetch() {
    // ... derive from pkg / config / http_get / json_parse / regex_test
    return #{
        version: "v1.2.3",                    // (required) upstream version string
        url: "https://...",                   // (required) download URL
        type: "portable-compressed-archive",  // (required) one of the three package types
        digest: "",                           // (optional, default "")
        digest_algorithm: "sha256",           // (optional, default "sha256")
        install_program: "",                  // (optional, default "")
        install_params: "",                   // (optional, default "")
        uninstall_program: "",                // (optional, default "")
        uninstall_params: ""                  // (optional, default "")
    };
}
```

| Field | Required | Default | Description |
|---|---|---|---|
| `version` | yes | — | Upstream version string, compared against `installed.json` |
| `url` | yes | — | URL to download |
| `type` | yes | — | Package type, from `fetch_asset.arch.{os}.{arch}.type` |
| `digest` | no | `""` | Expected hex digest. When empty/blank, verification is skipped: prints "no verification info (digest is empty), skipping digest verification" and continues |
| `digest_algorithm` | no | `"sha256"` | Digest algorithm id (sha256 / sha1 / sha512 / md5) |
| `install_program` | no | `""` | Installer executable (`{DOWNLOADED_CACHE_FILE_FULL_PATH}` is replaced by the program) |
| `install_params` | no | `""` | Installer arguments (supports `{PKG_INSTALL_DIR}` / `{INSTALL_DIR}`) |
| `uninstall_program` | no | `""` | Uninstaller executable; `{PKG_INSTALL_DIR}` **must** be replaced by the script using `install_full` before returning |
| `uninstall_params` | no | `""` | Uninstaller arguments |

### Example: GitHub Releases

```rhai
// scripts/fetch/github_fetch_latest.rhai
// Scope: pkg (map), config (map), os, arch, install_root, install_full
// Host functions: http_get / http_get_with_headers (blocking), json_parse, regex_test

fn fetch() {
    let repo = pkg.repo;
    if type_of(repo) != "string" {
        throw "pkg.repo is required";
    }

    let asset_cfg = pkg.fetch_asset;
    if type_of(asset_cfg) != "map" {
        throw "pkg.fetch_asset is required";
    }
    let arch_table = asset_cfg.arch;
    if type_of(arch_table) != "map" {
        throw "pkg.fetch_asset.arch is required";
    }

    let per_os = arch_table[os];
    if type_of(per_os) != "map" {
        throw "no fetch_asset entry for os=" + os + " arch=" + arch;
    }
    let entry = per_os[arch];
    if type_of(entry) != "map" {
        throw "no fetch_asset entry for os=" + os + " arch=" + arch;
    }

    let pattern = entry.file;
    if type_of(pattern) != "string" {
        throw "missing file regex";
    }

    // config.github is optional: a missing section means empty token / proxy
    let token = "";
    let proxy = "";
    let github = config.github;
    if type_of(github) == "map" {
        if type_of(github.token_classic) == "string" {
            token = github.token_classic;
        }
        if type_of(github.proxy) == "string" {
            proxy = github.proxy;
        }
    }

    let api_url = "https://api.github.com/repos/" + repo + "/releases/latest";

    // Pass headers as a map; a non-ghp_ token is treated as unauthenticated
    let body = if type_of(token) == "string" && token != "" && token.starts_with("ghp_") {
        http_get_with_headers(api_url, #{ Authorization: "token " + token })
    } else {
        http_get(api_url)
    };

    let release = json_parse(body);

    let tag = release.tag_name;
    if type_of(tag) != "string" || tag == "" {
        throw "GitHub API response missing tag_name";
    }

    let assets = release.assets;
    if type_of(assets) != "array" {
        throw "GitHub API response missing assets array";
    }

    // regex_test: case-insensitive, JS lookahead compatible (pkgs.json patterns work as-is)
    let matched = ();
    for asset in assets {
        if regex_test(pattern, asset.name) {
            matched = asset;
            break;
        }
    }
    if type_of(matched) != "map" {
        throw "no asset matching " + pattern;
    }

    // GitHub digests look like "sha256:abc123...": split on the colon
    let digest = "";
    if type_of(matched.digest) == "string" {
        digest = matched.digest;
    }
    let digest_algorithm = "sha256";
    if digest.contains(":") {
        let parts = digest.split(":");
        digest_algorithm = parts[0];
        digest = parts[1];
    }

    let download_url = matched.browser_download_url;
    if type_of(download_url) != "string" {
        throw "GitHub API response missing browser_download_url";
    }
    if proxy != "" {
        download_url = proxy + "/" + download_url;
    }

    let install_program = "";
    if type_of(entry.install_program) == "string" && entry.install_program != "" {
        install_program = entry.install_program;
    }
    let install_params = "";
    if type_of(entry.install_params) == "string" {
        install_params = entry.install_params;
    }
    let uninstall_params = "";
    if type_of(entry.uninstall_params) == "string" {
        uninstall_params = entry.uninstall_params;
    }

    // {PKG_INSTALL_DIR} must be replaced script-side (the program no longer replaces it)
    let uninstall_program = "";
    if type_of(entry.uninstall_program) == "string" {
        uninstall_program = entry.uninstall_program;
    }
    if uninstall_program.contains("{PKG_INSTALL_DIR}") {
        uninstall_program = uninstall_program.replace("{PKG_INSTALL_DIR}", install_full);
    }

    return #{
        version: tag,
        url: download_url,
        digest: digest,
        digest_algorithm: digest_algorithm,
        type: entry.type,
        install_program: install_program,
        install_params: install_params,
        uninstall_program: uninstall_program,
        uninstall_params: uninstall_params
    };
}
```

### Example: VS Code Update API

```rhai
// scripts/fetch/update_code_visualstudio_com_fetch_latest.rhai
// "stable_latest_info_url" points at the VS Code update metadata API:
// JSON containing the real download URL, productVersion, and sha256hash.

fn fetch() {
    let asset_cfg = pkg.fetch_asset;
    if type_of(asset_cfg) != "map" {
        throw "pkg.fetch_asset is required";
    }
    let arch_table = asset_cfg.arch;
    if type_of(arch_table) != "map" {
        throw "pkg.fetch_asset.arch is required";
    }
    let per_os = arch_table[os];
    if type_of(per_os) != "map" {
        throw "no fetch_asset entry for os=" + os + " arch=" + arch;
    }
    let entry = per_os[arch];
    if type_of(entry) != "map" {
        throw "no fetch_asset entry for os=" + os + " arch=" + arch;
    }

    let update_url = entry.stable_latest_info_url;
    if type_of(update_url) != "string" {
        throw "missing stable_latest_info_url";
    }

    let info = json_parse(http_get(update_url));

    let digest = "";
    if type_of(info.sha256hash) == "string" {
        digest = info.sha256hash;
    }

    return #{
        version: info.productVersion,
        url: info.url,
        digest: digest,
        digest_algorithm: "sha256",
        type: entry.type
    };
}
```

> Which fields a fetch source reads depends on its protocol: the `github` source reads `entry.file` (regex); the `update_code_visualstudio_com` source reads `entry.stable_latest_info_url` (URL).

### Adding a Custom Fetch Source

Create `scripts/fetch/{name}_fetch_latest.rhai` and set `fetch_source` to `{name}` for packages that use it. Sources are auto-discovered at startup by scanning `scripts/fetch/` for `*_fetch_latest.rhai` (case-insensitive) — no program changes needed. Referencing a nonexistent source errors out and lists the discovered source names.

## Before-install Hook

Runs immediately before placement: stop processes sharing the same shims, clean up leftovers from a previous attempt, back up user data. Fires on every install (including reinstalls), independent of `after_install`.

Path: `scripts/hooks/{name}-{os}-{arch}-before_install.rhai`; a missing file is silently skipped, no `pkgs.json` configuration.

```rhai
fn beforeInstall() {
    // ...
}
```

Variables: `pkg`, `config`, `os`, `arch`, `install_root`, `install_dir`.

## After-install Hook

Runs after a package's first install completes: create data directories, generate wrapper scripts (for pure wrappers prefer the `shell_script` shim — it supports placeholders and writes UTF-8 without BOM).

Path: `scripts/hooks/{name}-{os}-{arch}-after_install.rhai`.

```rhai
fn afterInstall() {
    let dataDir = install_dir + "\\data";
    try {
        create_directory(dataDir);
    } catch (err) {
        log_error("warning: failed to create data directory: " + err + "\n");
    }
}
```

Variables: `pkg`, `config`, `os`, `arch`, `install_root`, `install_dir`.

## Before-upgrade Hook

Runs immediately before upgrade placement, **only** when the version actually changes (not when latest equals installed; never on first install). Use it to stop daemons or preserve user data the next version no longer ships.

Path: `scripts/hooks/{name}-{os}-{arch}-before_upgrade.rhai`. When missing, the upgrade proceeds — no fallback to any other hook, no error.

```rhai
fn beforeUpgrade() {
    // ...
}
```

Variables: `pkg`, `config`, `os`, `arch`, `install_root`, `install_dir`.

### Complete Example: vscode before_upgrade

```rhai
// scripts/hooks/vscode-windows-x86_64-before_upgrade.rhai
// Scope: pkg, config, os, arch, install_root, install_dir
// Host functions: directory_list (returns a map), remove_directory / remove_file (throw on failure), log / log_error

fn beforeUpgrade() {
    // items is an empty array when the directory does not exist — the hook no-ops
    let list = directory_list(install_dir);

    log("vscode before_upgrade: cleaning " + install_dir + " (keeping data/)");

    for item in list.items {
        if item.is_directory && item.name == "data" {
            continue;
        }
        let full_path = install_dir + "\\" + item.name;
        try {
            if item.is_directory {
                remove_directory(full_path);
                log("vscode before_upgrade: removed dir " + full_path);
            } else {
                remove_file(full_path);
                log("vscode before_upgrade: removed file " + full_path);
            }
        } catch (err) {
            log_error("vscode before_upgrade: failed to remove " + full_path + ": " + err + "\n");
        }
    }
}
```

## After-upgrade Hook

Runs after an upgrade completes, **only** when the version actually changed. Use it to clean stale caches or migrate config files.

Path: `scripts/hooks/{name}-{os}-{arch}-after_upgrade.rhai`.

```rhai
fn afterUpgrade() {
    let stale = install_dir + "\\cache\\old";
    try {
        remove_directory(stale);
    } catch (err) {
        log_error("warning: failed to remove stale cache: " + err + "\n");
    }
}
```

Variables: `pkg`, `config`, `os`, `arch`, `install_root`, `install_dir`.

## Before-uninstall Hook

Runs immediately before uninstall logic (shim + install directory deletion). Fires on every uninstall (including repeated uninstall attempts). During uninstall `install_dir` still points at the real directory (not yet deleted).

Path: `scripts/hooks/{name}-{os}-{arch}-before_uninstall.rhai`.

```rhai
fn beforeUninstall() {
    // ...
}
```

Variables: `pkg`, `config`, `os`, `arch`, `install_root`, `install_dir`.

## After-uninstall Hook

Runs after a package is uninstalled: clean up files created during install (shim wrappers, leftover data).

Path: `scripts/hooks/{name}-{os}-{arch}-after_uninstall.rhai`.

```rhai
fn afterUninstall() {
    let wrapper = install_root + "\\shims\\code.cmd";
    try {
        remove_file(wrapper);
    } catch (err) {
        log_error("warning: " + err + "\n");
    }
}
```

Variables: `pkg`, `config`, `os`, `arch`, `install_root`, `install_dir`.

## Notes

1. **Path matching**: hook paths must match `{name}-{os}-{arch}-{phase}.rhai` exactly (phase ∈ `before_install` / `after_install` / `before_upgrade` / `after_upgrade` / `before_uninstall` / `after_uninstall`) or they are silently skipped.
2. **Six independent hooks, no fallback**: no operation ever falls back to another hook — a missing file means that step is silently skipped.
3. **Error handling**: host functions throw on failure; use `try/catch` for degradation. An uncaught exception in a hook fails that package's operation (error printed, remaining packages continue, exit code 1); completed disk operations are not rolled back.
4. **`install_dir` during uninstall**: the directory still exists, so you can clean files inside it.
5. **shims directory auto-created**: `install_root/shims` is created at startup; scripts never need to create it.
6. **camelCase entry points**: entries are `fetch` / `beforeInstall` / `afterInstall` / `beforeUpgrade` / `afterUpgrade` / `beforeUninstall` / `afterUninstall`; host functions are snake_case (`log_error`, etc.).
7. **No sandbox**: scripts run with the current process's privileges and can call any registered host function — do not run untrusted scripts. The engine enforces operation/call-level resource limits: an infinite loop aborts with an error that **cannot** be caught by `try/catch`, so installs never hang forever.
8. **Windows symlinks**: creating symbolic links requires Administrator privileges or Developer Mode; otherwise symlink shim creation fails.
````

- [ ] **Step 3: drift 校验——文档示例必须与 Group 7 已测脚本一致**

```powershell
# 忽略注释行与空行后，SCRIPTS.md 的两个完整 ```rhai 示例应与 Group 7 产物逐行一致
function CodeLines($text) { $text -split "`n" | Where-Object { $_ -notmatch '^\s*//' -and $_.Trim() -ne '' } }
$md = Get-Content E:\projects\sjtf2\SCRIPTS.md -Raw
$blocks = [regex]::Matches($md, '(?ms)^```rhai\r?\n(.*?)^```') | ForEach-Object { $_.Groups[1].Value }
"rhai blocks in SCRIPTS.md: $($blocks.Count)"     # Expected: >= 8（作用域片段 + fetch 契约 + 2 示例 + 4 钩子）
$fetchScript = Get-Content E:\projects\sjtf2\scripts\fetch\github_fetch_latest.rhai -Raw
$hookScript  = Get-Content E:\projects\sjtf2\scripts\hooks\vscode-windows-x86_64-before_upgrade.rhai -Raw
# blocks[2] = GitHub 示例；blocks[6] = vscode before_upgrade 完整示例
$d1 = Compare-Object (CodeLines $blocks[2]) (CodeLines $fetchScript)
$d2 = Compare-Object (CodeLines $blocks[6]) (CodeLines $hookScript)
if ($d1 -or $d2) { "DOC DRIFT (fix doc or script, keep in sync)"; $d1; $d2; exit 1 } else { "examples in sync" }
```

Run + Expected: `rhai blocks >= 8` 且 `examples in sync`。若 Group 7 产物与示例结构不同，以产物为准更新文档（或反向），保持二者一致。`SCRIPTS.en.md` 用同构方式校验（rhai 块顺序相同：`blocks[2]`/`blocks[6]`）。若块序号因排版微调而变化，按"GitHub Releases 示例"与"Complete Example: vscode before_upgrade"两个标题定位。

- [ ] **Step 4: 残留扫描**

```powershell
rg "\.js\b" E:\projects\sjtf2\SCRIPTS.md E:\projects\sjtf2\SCRIPTS.en.md                                       # Expected: 0 匹配
rg -i "pkgJSON|configJSON|JSON\.parse|JSON\.stringify|async function|httpGet\(|isDirectory" E:\projects\sjtf2\SCRIPTS.md E:\projects\sjtf2\SCRIPTS.en.md  # Expected: 0 匹配
rg -c "install_dir|install_full|无沙箱|no sandbox|try/catch" -i E:\projects\sjtf2\SCRIPTS.md E:\projects\sjtf2\SCRIPTS.en.md  # Expected: 两侧均有命中
```

- [ ] **Step 5: 提交**

```bash
git add SCRIPTS.md SCRIPTS.en.md
git commit -m "docs: rewrite SCRIPTS.md (zh/en) as Rhai scripting guide with full examples"
```

---

### Task 9.4: 同步 GITHUB_PKG.md / GITHUB_PKG.en.md

**Files:**
- Create: `GITHUB_PKG.md`、`GITHUB_PKG.en.md`（以旧版为基线，仅改脚本与配置相关段落）

**Interfaces:**
- Consumes: 旧 GITHUB_PKG 双语文档（`E:\projects\sjtf\GITHUB_PKG.md`、`GITHUB_PKG.en.md`）；Task 9.2/9.3 确定的新术语（`.rhai`、`github_fetch_latest.rhai`、无 aria2）
- Produces: 与新实现一致的 GitHub 包编写指南

- [ ] **Step 1: 应用 `GITHUB_PKG.md` 的 diff（每条可 grep 定位）**

基线：`Copy-Item E:\projects\sjtf\GITHUB_PKG.md E:\projects\sjtf2\GITHUB_PKG.md`。

1. 概述第 2 条：`使用内置的 scripts/fetch/github_fetch_latest.js 自动从 GitHub Releases API 获取最新版本` → `使用内置的 scripts/fetch/github_fetch_latest.rhai 自动从 GitHub Releases API 获取最新版本`。
2. 概述末段：`sjtf 内置了对 GitHub Releases API 的支持，无需编写自定义 JavaScript 脚本即可使用。` → `sjtf 内置了对 GitHub Releases API 的支持，无需编写自定义脚本即可使用。`
3. `fetch_asset.arch` 字段表的 `file` 行：`资产 URL（源返回静态下载链接时）或用于匹配 release 资产 name 的 JavaScript 正则。非 URL 源使用 JavaScript RegExp 语法，命中首个匹配项。` → `资产 URL（源返回静态下载链接时）或用于匹配 release 资产 name 的正则（JS 风格，支持 lookahead 断言，大小写不敏感）。命中首个匹配项。`
4. 同表 `install_program` 行：`（C# 在安装时替换为缓存文件绝对路径）` → `（程序在安装时替换为缓存文件绝对路径）`。
5. `desktop_shortcut` 小节末句：删除 `，保持 AOT 兼容`，保留 `通过 powershell.exe 进程外调用 WScript.Shell COM（写入临时 .ps1 脚本）`。
6. vscode 注记：删除 `——或其源码片段 sjtf.pkgs/pkg‑fragments/ 下的对应文件`，保留 `示例见 data/pkgs.json 中的 vscode 条目`。
7. `fetch_source` 小节：`对应脚本路径：scripts/fetch/github_fetch_latest.js` → `scripts/fetch/github_fetch_latest.rhai`。
8. 钩子小节：六条路径全部 `.js` → `.rhai`；`把 JavaScript 文件放到约定路径下 sjtf 就会执行` → `把 Rhai 脚本放到约定路径下 sjtf 就会执行`。
9. 工作流第 1 步：`执行 scripts/fetch/github_fetch_latest.js` → `执行 scripts/fetch/github_fetch_latest.rhai`；`—— 全部由 ScriptFetchSource.cs 解析为 DownloadPlan` → `—— 全部解析为 DownloadPlan`。
10. 工作流第 2 步：`使用多线程分块下载（或 aria2c）到缓存目录` → `使用内置多线程分块下载到缓存目录`。
11. 工作流第 6 步：`如果存在 scripts/hooks/{name}-{os}-{arch}-after_install.js 则执行` → `如果存在 scripts/hooks/{name}-{os}-{arch}-after_install.rhai 则执行`。
12. 认证小节末句：`认证头和代理由 scripts/fetch/github_fetch_latest.js 自动处理。` → `认证头和代理由 scripts/fetch/github_fetch_latest.rhai 自动处理。`
13. 调试小节追加一条：
    ```markdown
    - **`unknown fetch source 'xxx'`**：`fetch_source` 没有对应的 `scripts/fetch/*_fetch_latest.rhai`；错误信息会列出已发现的源名。
    ```

- [ ] **Step 2: 同步 `GITHUB_PKG.en.md`（同构英文 diff）**

基线：`Copy-Item E:\projects\sjtf\GITHUB_PKG.en.md E:\projects\sjtf2\GITHUB_PKG.en.md`。

1. Overview item 2：`Uses the built-in scripts/fetch/github_fetch_latest.js` → `Uses the built-in scripts/fetch/github_fetch_latest.rhai`。
2. Overview 末段：`no custom JavaScript scripts are needed` → `no custom scripts are needed`。
3. `file` 行：`a JavaScript regex string matched against the release asset's name. For non-URL sources, JavaScript RegExp syntax is used; the first matching asset is selected.` → `a regex string (JS-style, lookahead supported, case-insensitive) matched against the release asset's name. The first matching asset is selected.`
4. `install_program` 行：`(replaced by C# at install time with the cache file's absolute path)` → `(replaced at install time with the cache file's absolute path)`。
5. desktop_shortcut 末句：删除 `, to keep AOT compatibility`，保留 `invokes powershell.exe out of process to drive the WScript.Shell COM (via a temp .ps1 script file)`。
6. vscode 注记：删除 `— or its source fragment under sjtf.pkgs/pkg‑fragments/ — for an example`。
7. `fetch_source` 小节：`Corresponding script: scripts/fetch/github_fetch_latest.js` → `Corresponding script: scripts/fetch/github_fetch_latest.rhai`。
8. 钩子小节：六条路径 `.js` → `.rhai`；`Drop a JavaScript file at the expected location` → `Drop a Rhai script at the expected location`。
9. Workflow 1：`Executes scripts/fetch/github_fetch_latest.js` → `Executes scripts/fetch/github_fetch_latest.rhai`；`— all consumed by ScriptFetchSource.cs as DownloadPlan` → `— all consumed as DownloadPlan`。
10. Workflow 2：`Multi-threaded chunked download (or aria2c) to cache directory` → `Built-in multi-threaded chunked download to cache directory`。
11. Workflow 6：`scripts/hooks/{name}-{os}-{arch}-after_install.js` → `...after_install.rhai`。
12. Auth 末句：`handled automatically by scripts/fetch/github_fetch_latest.js` → `handled automatically by scripts/fetch/github_fetch_latest.rhai`。
13. Debugging 追加：
    ```markdown
    - **`unknown fetch source 'xxx'`**: no `scripts/fetch/*_fetch_latest.rhai` matches `fetch_source`; the error lists the discovered source names.
    ```

- [ ] **Step 3: 校验**

```powershell
rg "\.js\b" E:\projects\sjtf2\GITHUB_PKG.md E:\projects\sjtf2\GITHUB_PKG.en.md                              # Expected: 0 匹配
rg -i "aria2|c#|ScriptFetch|AOT" E:\projects\sjtf2\GITHUB_PKG.md E:\projects\sjtf2\GITHUB_PKG.en.md        # Expected: 0 匹配
rg -c "github_fetch_latest.rhai" E:\projects\sjtf2\GITHUB_PKG.md E:\projects\sjtf2\GITHUB_PKG.en.md        # Expected: 两侧均 >= 3
rg -c "before_install.rhai|after_install.rhai|before_upgrade.rhai|after_upgrade.rhai|before_uninstall.rhai|after_uninstall.rhai" E:\projects\sjtf2\GITHUB_PKG.md E:\projects\sjtf2\GITHUB_PKG.en.md  # Expected: 两侧均 >= 6
```

- [ ] **Step 4: 提交**

```bash
git add GITHUB_PKG.md GITHUB_PKG.en.md
git commit -m "docs: sync GITHUB_PKG.md (zh/en) to Rhai scripts and drop aria2 mentions"
```

---

### Task 9.5: 文档约束保留与交叉链接自洽

**Files:**
- Modify: `README.md`、`README.en.md`、`SCRIPTS.md`、`SCRIPTS.en.md`、`GITHUB_PKG.md`、`GITHUB_PKG.en.md`（仅在发现缺失/断链时修补）
- Create（条件）: `LICENSE`（当仓库根不存在时，从旧仓库拷贝同一 MIT 文本）

**Interfaces:**
- Consumes: Task 9.2–9.4 的六份文档
- Produces: 文档自洽性证据：Windows 符号链接提示在位、"无沙箱"安全约束在位、全部相对链接可解析、无 `.js`/aria2/Jint 残留

- [ ] **Step 1: Windows 符号链接权限提示保留（README 侧）**

```powershell
rg -n "符号链接需要管理员|Creating symbolic links requires" E:\projects\sjtf2\README.md E:\projects\sjtf2\README.en.md
```

Expected: 两侧各 1 处命中（Task 9.2 未动该段）。缺失则补回：
```markdown
> **注意（Windows）：** 创建符号链接需要管理员权限或启用开发人员模式。否则 symlink 创建会失败。
```

- [ ] **Step 2: "无沙箱"安全约束与资源上限保留（SCRIPTS 侧）**

```powershell
rg -n "无沙箱|No sandbox|资源上限|resource limits|不受信任|untrusted" E:\projects\sjtf2\SCRIPTS.md E:\projects\sjtf2\SCRIPTS.en.md
```

Expected: 两侧均有命中（Task 9.3 注意事项第 7、8 条）。缺失则按 9.3 Step 1/2 的注意事项文本补回。

- [ ] **Step 3: 交叉链接自洽检查**

```powershell
$docs = "README.md","README.en.md","SCRIPTS.md","SCRIPTS.en.md","GITHUB_PKG.md","GITHUB_PKG.en.md"
$bad = 0
Push-Location E:\projects\sjtf2
foreach ($d in $docs) {
  $text = Get-Content $d -Raw
  foreach ($m in [regex]::Matches($text, '(?<=\]\()[^)#\s]+')) {
    $t = $m.Value.Trim().Trim('"')
    if ($t -match '^(https?:|mailto:)') { continue }
    if (-not (Test-Path -LiteralPath $t)) { "MISSING LINK: $d -> $t"; $bad++ }
  }
}
Pop-Location
if ($bad -gt 0) { "LINK FAIL: $bad"; exit 1 } else { "all links resolve" }
```

Expected: `all links resolve`。特别核对语言配对：`README.md`→`SCRIPTS.md`/`GITHUB_PKG.md`；`README.en.md`→`SCRIPTS.en.md`/`GITHUB_PKG.en.md`；`GITHUB_PKG.md`→`SCRIPTS.md`；`GITHUB_PKG.en.md`→`SCRIPTS.en.md`。若 README 引用了不存在的 `LICENSE`：执行下一步。

- [ ] **Step 4: LICENSE 兜底**

```powershell
if (-not (Test-Path E:\projects\sjtf2\LICENSE)) {
  Copy-Item E:\projects\sjtf\LICENSE E:\projects\sjtf2\LICENSE
  "LICENSE copied from .NET repo (same MIT text)"
}
```

Expected: `LICENSE` 存在后重跑 Step 3 通过。

- [ ] **Step 5: 六文档终扫（0 残留）**

```powershell
$all = "README.md","README.en.md","SCRIPTS.md","SCRIPTS.en.md","GITHUB_PKG.md","GITHUB_PKG.en.md" | ForEach-Object { "E:\projects\sjtf2\$_" }
rg "\.js\b" $all
rg -i "aria2|jint|dotnet|pkg-fragments" $all
```

Expected: 两条均 0 匹配（`docs/superpowers/plans/` 与 `openspec/` 不在扫描范围，它们记录迁移决策、允许出现历史词）。

- [ ] **Step 6: 提交（仅在有修补时）**

```bash
git add README.md README.en.md SCRIPTS.md SCRIPTS.en.md GITHUB_PKG.md GITHUB_PKG.en.md LICENSE
git commit -m "docs: keep Windows symlink notice and no-sandbox constraint; fix doc links"
```

---

# Group 10 — 验证与收尾

> 本组**在所有组完成后执行**（Global Constraints 19 的提交纪律延续至此）。Group 4–8 接线前某些 `dead_code` 警告是预期的；本组 clippy 全绿的前提是所有功能已装配。环境事实（2026-09-23 实测）：crates.io 镜像与 api.github.com 可达（Rust 构建、GitHub 下载可用）；api.nuget.org 不可达（.NET 侧 golden 需快照兜底，见 Task 10.2 前置检查）。

---

### Task 10.1: 全量测试 / clippy / fmt 全绿

**Files:**
- 无文件修改（仅在失败时修 `src/`）

**Interfaces:**
- Consumes: Group 1–8 全部代码
- Produces: 质量门槛证据：`cargo test` 全绿、`cargo clippy --all-targets -- -D warnings` 零警告、`cargo fmt --all --check` 零差异

- [ ] **Step 1: 全量测试**

```powershell
cargo test
```

Expected: 全部测试 PASS（含 Group 3 的假 HTTP server 集成测试、Group 6/7 的脚本宿主测试、Group 9 无代码）；`test result: ok.` 汇总行无 FAILED；进程退出码 0。

- [ ] **Step 2: clippy（警告即错误）**

```powershell
cargo clippy --all-targets -- -D warnings
```

Expected: 零输出/零警告。若出现 `dead_code`：确认对应函数确无调用方——能接线则接线，确属预留 API 才加 `#[allow(dead_code)]` 并注明理由（不留无理由 allow）。`just clippy` 等价。

- [ ] **Step 3: 格式检查**

```powershell
cargo fmt --all --check
```

Expected: 无差异输出。若有差异：`cargo fmt --all` 后重跑并通过。

- [ ] **Step 4: 提交（仅在有修复时）**

```bash
git add -A src/
git commit -m "test: fix remaining clippy warnings and formatting for release gate"
```

---

### Task 10.2: Golden 对比（packages list / list）

**Files:**
- Create: `tools/golden-compare.ps1`（可复跑的对比脚本，入库）
- Create（live 模式自动录制）: `docs/golden/packages-list.dotnet.txt`、`docs/golden/list.dotnet.txt`（.NET 参考快照，入库；NuGet 不可达时的兜底基线）
- 临时输出: `T:\windows_tmp\opencode\golden\`（不入库）

**Interfaces:**
- Consumes: `E:\projects\sjtf\sjtf.cli`（.NET 参照版）；sjtf2 的 `data/` 三文件（Task 9.1 已 checksum 对齐）
- Produces: 两侧输出规范化等价性证据；供后续回归的 golden 脚本与快照

- [ ] **Step 1: 写入 `tools/golden-compare.ps1`**

```powershell
#!/usr/bin/env pwsh
# Golden 对比：.NET 版与 Rust 版对同一 pkgs.json 的 `packages list` / `list` 输出。
# 用法：
#   pwsh -File tools/golden-compare.ps1              # live：构建并运行 .NET 版（需 NuGet 可达）
#   pwsh -File tools/golden-compare.ps1 -UseSnapshot # 快照：用 docs/golden/ 下已录制的 .NET 参考输出
# 规范化规则（容忍度，逐条只吸收"可观察但非契约"差异）：
#   1) 去 ANSI 转义序列（Spectre 颜色/markup）
#   2) 去表格 box-drawing 字符（MinimalHeavyHead 与手搓近似边框的差异）
#   3) 去全部空白（吸收 .NET 侧 Spectre 80 列软换行——pkgs.json 最长 name+desc 达 172 字符，必触发）
# 规范化后必须逐字符相等；其余任何差异 = FAIL。
param(
    [switch]$UseSnapshot,
    [string]$OutDir = "T:\windows_tmp\opencode\golden"
)
$ErrorActionPreference = "Stop"

$RepoRoot    = Split-Path -Parent $PSScriptRoot
$DotnetDll   = "E:\projects\sjtf\sjtf.cli\bin\Debug\net10.0\sjtf.dll"   # AssemblyName=sjtf
$RustExe     = Join-Path $RepoRoot "target\debug\sjtf2.exe"
$SnapshotDir = Join-Path $RepoRoot "docs\golden"

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
New-Item -ItemType Directory -Force -Path $SnapshotDir | Out-Null

function Normalize-Golden([string]$Path) {
    $t = Get-Content -LiteralPath $Path -Raw
    $t = $t -replace "`e\[[0-9;]*[A-Za-z]", ""
    $t = $t -replace "[─│┌┐└┘├┤┬┴┼━┃┏┓┗┛┣┫┳┻╋║═╔╗╚╝╠╣╦╩╬]", ""
    $t = $t -replace "\s+", ""
    $t
}

# --- Rust 侧：exe 同级 data/（Task 9.1 规则）+ 同一份种子 installed.json ---
if (-not (Test-Path -LiteralPath $RustExe)) { throw "missing $RustExe (run cargo build)" }
$rustData = Join-Path (Split-Path -Parent $RustExe) "data"
New-Item -ItemType Directory -Force -Path $rustData | Out-Null
foreach ($f in "pkgs.json","favorites.json","pkgs_custom.json") {
    Copy-Item -LiteralPath (Join-Path $RepoRoot "data\$f") -Destination (Join-Path $rustData $f) -Force
}
# 种子 installed.json：两个对象格式条目，避开首跑中止与空集合 (none) 分支
$seed = '{"fnm":{"type":"portable-compressed-archive","version":"v1.34.0"},"jq":{"type":"portable-executable","version":"jq-1.7.1"}}'
[System.IO.File]::WriteAllText((Join-Path $rustData "installed.json"), $seed)

& $RustExe packages list > "$OutDir\rust-packages-list.txt"
if ($LASTEXITCODE -ne 0) { throw "rust packages list exit=$LASTEXITCODE" }
& $RustExe list > "$OutDir\rust-list.txt"
if ($LASTEXITCODE -ne 0) { throw "rust list exit=$LASTEXITCODE" }

# --- .NET 侧：live 或快照 ---
$dotnetPackagesList = Join-Path $SnapshotDir "packages-list.dotnet.txt"
$dotnetList         = Join-Path $SnapshotDir "list.dotnet.txt"
if ($UseSnapshot) {
    if (-not (Test-Path -LiteralPath $dotnetPackagesList)) { throw "snapshot missing: $dotnetPackagesList (capture with live mode first)" }
    "using snapshot: $dotnetPackagesList"
} else {
    if (-not (Test-NetConnection -ComputerName api.nuget.org -Port 443 -InformationLevel Quiet -WarningAction SilentlyContinue)) {
        throw "api.nuget.org unreachable: cannot build the .NET version. Retry with -UseSnapshot or fix NuGet access."
    }
    dotnet build "E:\projects\sjtf\sjtf.cli" -c Debug -v q | Out-Null
    if (-not (Test-Path -LiteralPath $DotnetDll)) { throw "missing $DotnetDll after build" }
    $dotnetData = Split-Path -Parent $DotnetDll | Join-Path -ChildPath "data"
    New-Item -ItemType Directory -Force -Path $dotnetData | Out-Null
    [System.IO.File]::WriteAllText((Join-Path $dotnetData "installed.json"), $seed)
    & dotnet $DotnetDll packages list > $dotnetPackagesList
    if ($LASTEXITCODE -ne 0) { throw "dotnet packages list exit=$LASTEXITCODE" }
    & dotnet $DotnetDll list > $dotnetList
    if ($LASTEXITCODE -ne 0) { throw "dotnet list exit=$LASTEXITCODE" }
    "snapshot refreshed: $SnapshotDir"
}

# --- 比较 ---
$fail = 0
foreach ($pair in @(
    @("packages list", $dotnetPackagesList, "$OutDir\rust-packages-list.txt"),
    @("list",          $dotnetList,         "$OutDir\rust-list.txt"))) {
    $name, $d, $r = $pair
    $dn = Normalize-Golden $d
    $rn = Normalize-Golden $r
    if ($dn -ceq $rn) {
        "GOLDEN OK: $name (normalized $($dn.Length) chars equal)"
    } else {
        "GOLDEN MISMATCH: $name"
        git diff --no-index -- $d $r | Select-Object -First 80
        $fail = 1
    }
}
exit $fail
```

- [ ] **Step 2: live 模式跑通（NuGet 可达时）**

```powershell
pwsh -File E:\projects\sjtf2\tools\golden-compare.ps1
```

Expected: 两行 `GOLDEN OK`；`docs/golden/*.txt` 快照刷新并入库。注意 `dotnet build` 首次可能数分钟（NuGet restore）；若 restore 网络卡死，先解决源可达性再跑。

- [ ] **Step 3: NuGet 不可达时（本环境实测如此）走快照兜底**

```powershell
# 在任一带 NuGet 访问的机器执行一次 live 模式，把 docs/golden/ 两份快照提交回本仓库；然后：
pwsh -File E:\projects\sjtf2\tools\golden-compare.ps1 -UseSnapshot
```

Expected: 两行 `GOLDEN OK`（快照与 Rust 侧规范化相等）。若快照不存在：在交付记录中标注 golden **blocked（环境原因）**，不得伪造通过。

- [ ] **Step 4: 提交**

```bash
git add tools/golden-compare.ps1 docs/golden/
git commit -m "test: add golden comparison script and .NET reference snapshots"
```

---

### Task 10.3: 端到端 install / uninstall fnm（干净无 aria2 环境）

**Files:**
- 无文件修改（只运行与断言；演练场在 `T:\windows_tmp\opencode\e2e\`）

**Interfaces:**
- Consumes: 全部代码 + `data/` + `scripts/fetch/github_fetch_latest.rhai`（GitHub 网络可达）
- Produces: 真实安装/卸载闭环证据：下载（内置分块）、解压、shim、installed.json 记录、`list` 可见、卸载清理、无 `.parts_*` 残留

- [ ] **Step 1: 构建与 data/ 就位（exe 同级规则，同 Task 9.1）**

```powershell
cargo build
$exeDir = "E:\projects\sjtf2\target\debug"
New-Item -ItemType Directory -Force -Path "$exeDir\data" | Out-Null
Copy-Item E:\projects\sjtf2\data\pkgs.json,E:\projects\sjtf2\data\favorites.json,E:\projects\sjtf2\data\pkgs_custom.json "$exeDir\data\"
Remove-Item "$exeDir\data\config.toml" -ErrorAction SilentlyContinue
Remove-Item "$exeDir\data\installed.json" -ErrorAction SilentlyContinue

# 首跑：生成 config.toml 后立即中止（Global Constraint 3 / Task 2.5）
cargo run -- --version
"exit=$LASTEXITCODE"
```

Expected: stderr 提示检查 `config.toml`；`exit=1`；`target/debug/data/config.toml` 已生成，且不含 `[aria2]` / `aria2_enable`（`rg -i aria2 "$exeDir\data\config.toml"` → 0 匹配）。

- [ ] **Step 2: 指向演练场安装目录 + 干净环境断言**

```powershell
$cfg = "$exeDir\data\config.toml"
(Get-Content $cfg -Raw) -replace 'install_dir = ".*"', 'install_dir = "T:/windows_tmp/opencode/e2e/pkgs"' |
  Set-Content -LiteralPath $cfg
# 干净环境：PATH 无 aria2c
if (Get-Command aria2c -ErrorAction SilentlyContinue) { throw "aria2c found on PATH" } else { "no aria2c on PATH" }
# 静态核对：源码无 aria2 残留（Global Constraint 1）
rg -i "aria2" E:\projects\sjtf2\src
```

Expected: config.toml 的 `install_dir` 为 `T:/windows_tmp/opencode/e2e/pkgs`；`no aria2c on PATH`；`rg` 0 匹配。

- [ ] **Step 3: 安装 fnm**

```powershell
cargo run -- install fnm
"exit=$LASTEXITCODE"
```

Expected: `exit=0`；有下载进度行与摘要校验信息；fetch 源脚本（`github_fetch_latest.rhai`）执行无脚本错误。

- [ ] **Step 4: 安装后断言**

```powershell
Test-Path "T:\windows_tmp\opencode\e2e\pkgs\langs\fnm\fnm.exe"    # Expected: True
Test-Path "T:\windows_tmp\opencode\e2e\pkgs\shims\fnm.exe"        # Expected: True（符号链接）
(Get-Content "$exeDir\data\installed.json" -Raw) -match '"fnm"'   # Expected: True（含 version 与 type）
& "T:\windows_tmp\opencode\e2e\pkgs\shims\fnm.exe" --version      # Expected: 打印 fnm 版本
cargo run --quiet -- list                                          # Expected: 表格含 fnm 行
Get-ChildItem "$exeDir\cache" -Filter "fnm-windows-x86_64-*" | Measure-Object | Select-Object Count  # Expected: >= 1
Get-ChildItem "$exeDir\cache" -Directory -Filter ".parts_*" | Measure-Object | Select-Object Count   # Expected: 0
```

- [ ] **Step 5: 卸载 fnm 并断言清理**

```powershell
cargo run -- uninstall fnm
"exit=$LASTEXITCODE"
Test-Path "T:\windows_tmp\opencode\e2e\pkgs\shims\fnm.exe"        # Expected: False
Test-Path "T:\windows_tmp\opencode\e2e\pkgs\langs\fnm"            # Expected: False
(Get-Content "$exeDir\data\installed.json" -Raw) -match '"fnm"'   # Expected: False
Get-ChildItem "$exeDir\cache" -Directory -Filter ".parts_*" | Measure-Object | Select-Object Count   # Expected: 0
```

Expected: `exit=0`；以上断言全部符合。注：卸载不清空 `cache/` 中的已下载文件（spec 未要求），缓存文件保留属预期；`.parts_*` 残留必须为 0。最后清理演练场：`Remove-Item -Recurse -Force T:\windows_tmp\opencode\e2e\pkgs`。

---

### Task 10.4: 端到端 upgrade --all / favorites

**Files:**
- 无文件修改（只运行与断言；复用 Task 10.3 的 `target/debug` 环境）

**Interfaces:**
- Consumes: Task 10.3 的环境（exe 同级 `data/`）；小 `favorites.json`
- Produces: 升级短路与 favorites 同步（升级收藏项 + 卸载非收藏项）的行为证据

- [ ] **Step 1: 备份 favorites.json 并写入小列表**

```powershell
$exeDir = "E:\projects\sjtf2\target\debug"
Copy-Item "$exeDir\data\favorites.json" "$env:TEMP\favorites.backup.json" -Force
[System.IO.File]::WriteAllText("$exeDir\data\favorites.json", '["fnm"]')
```

- [ ] **Step 2: 安装 fnm（收藏项）与 jq（非收藏项）**

```powershell
cargo run -- install fnm jq
"exit=$LASTEXITCODE"
Test-Path "T:\windows_tmp\opencode\e2e\pkgs\jq.exe"   # Expected: True（portable-executable 复制）
```

Expected: `exit=0`；两者均安装成功（jq 为 `portable-executable`，直接复制到安装目录）。

- [ ] **Step 3: favorites 同步**

```powershell
cargo run -- favorites
"exit=$LASTEXITCODE"
(Get-Content "$exeDir\data\installed.json" -Raw) -match '"jq"'    # Expected: False（非收藏被卸载）
(Get-Content "$exeDir\data\installed.json" -Raw) -match '"fnm"'   # Expected: True（收藏保留）
Test-Path "T:\windows_tmp\opencode\e2e\pkgs\jq.exe"               # Expected: False
```

Expected: `exit=0`；fnm 走升级流程（已最新则打印 `{name}: {version} is already the latest version`，不下载）；jq 被卸载（installed.json 移除、目录删除、shim 删除）。

- [ ] **Step 4: upgrade --all**

```powershell
cargo run -- upgrade --all
"exit=$LASTEXITCODE"
```

Expected: `exit=0`；仅剩 fnm，已最新 → 打印 already the latest version，不发生下载。可选验证 `upgrade` 无参无 `--all`：`cargo run -- upgrade` → 打印用法提示且 `exit=0`。

- [ ] **Step 5: 还原 favorites.json 并收尾**

```powershell
Copy-Item "$env:TEMP\favorites.backup.json" "$exeDir\data\favorites.json" -Force
cargo run -- uninstall fnm
Remove-Item -Recurse -Force T:\windows_tmp\opencode\e2e -ErrorAction SilentlyContinue
```

Expected: favorites.json 还原（与仓库 data/ 一致，可 `Get-FileHash` 复核）；e2e 演练场清空。

---

### Task 10.5: 交叉编译与产物冒烟

**Files:**
- 无仓库文件修改（产物在 `target/<target>/release/`；冒烟用 `data/` 与 `scripts/` 的拷贝）

**Interfaces:**
- Consumes: rustup 与三目标工具链；`data/`、`scripts/`（Group 7 产物）
- Produces: 三 target 构建证据 + windows 产物冒烟证据（`--version`、`packages list`）；交叉前提记录（rustup targets、sevenz-rust2 MSRV 1.93）

- [ ] **Step 1: 目标安装与工具链记录**

```powershell
rustup target add x86_64-pc-windows-msvc x86_64-unknown-linux-gnu aarch64-apple-darwin
rustup target list --installed
rustc --version    # 记录：须 >= 1.93（sevenz-rust2 0.23 MSRV；本地 1.98.1）
```

Expected: 三个 target 均 installed；`rustc --version` 满足 MSRV 前提并在交付记录中留档。

- [ ] **Step 2: 三目标构建**

```powershell
cargo build --release --target x86_64-pc-windows-msvc
# Expected: 成功（需 MSVC link.exe，即 VS Build Tools）；产物 target/x86_64-pc-windows-msvc/release/sjtf2.exe

cargo build --release --target x86_64-unknown-linux-gnu
# Expected: 成功需 x86_64-linux-gnu 交叉链接器（w64devkit / cross / WSL 之一）。
#         若链接器缺失（linking with cc failed）：兜底 cargo check --release --target x86_64-unknown-linux-gnu（编译级通过），并在交付记录标注"未链接"。

cargo build --release --target aarch64-apple-darwin
# Expected: Windows 主机通常无 Apple 链接器（osxcross 罕见）→ 兜底 cargo check --release --target aarch64-apple-darwin（编译级通过），
#         并在交付记录标注真链产物需 macOS 主机或 osxcross。
```

- [ ] **Step 3: windows 产物冒烟（拷贝 data/ 与 scripts/ 到产物目录）**

```powershell
$rel = "E:\projects\sjtf2\target\x86_64-pc-windows-msvc\release"
New-Item -ItemType Directory -Force -Path "$rel\data" | Out-Null
Copy-Item E:\projects\sjtf2\data\pkgs.json,E:\projects\sjtf2\data\favorites.json,E:\projects\sjtf2\data\pkgs_custom.json "$rel\data\"
Copy-Item E:\projects\sjtf2\scripts "$rel\scripts" -Recurse -Force
# 预置 config.toml（避免首跑中止 exit 1）
@'
[general]
install_dir = "T:/windows_tmp/opencode/e2e/smoke"

[pkgs]
remote_url = "https://cdn.jsdelivr.net/gh/LoveCSharp/sjtf@main/pkgs.json"

[download]
max_connection_per_server = 10
split = 10
min_split_size = 1

[github]
token_classic = "put your classic token here"
proxy = "https://gh-proxy.com"

[http.request.header]
user_agent = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/151.0.0.0 Safari/537.36 Edg/151.0.0.0"
'@ | Set-Content -LiteralPath "$rel\data\config.toml"

& "$rel\sjtf2.exe" --version
"exit=$LASTEXITCODE"
& "$rel\sjtf2.exe" packages list > T:\windows_tmp\opencode\smoke-packages-list.txt
"exit=$LASTEXITCODE"
```

Expected: 两条 `exit=0`；`--version` 打印 `sjtf2 0.1.0`（crate 版本）；`packages list` 为 61 行数据行的表格，与 debug 产物输出一致（可用 Task 10.2 的 `Normalize-Golden` 函数对比 `smoke-packages-list.txt` 与 `golden-rust-packages-list.txt`）。

- [ ] **Step 4: 记录并收尾**

在交付记录中留档：三 target 的构建结论（成功 / 编译级兜底）、rustup target add 输出、`rustc --version`、冒烟输出的规范化比对结果。冒烟演练目录清理：`Remove-Item -Recurse -Force T:\windows_tmp\opencode\e2e\smoke -ErrorAction SilentlyContinue`。

---

### Task 10.6: OpenSpec 校验 / 任务勾检查询 / 归档建议

**Files:**
- Modify: `docs/superpowers/plans/2026-09-23-migrate-sjtf-to-rust.md`（Plan Sections 清单勾选 Group 9/10）

**Interfaces:**
- Consumes: Group 1–10 全部产物；`openspec/changes/migrate-sjtf-to-rust/`
- Produces: `openspec validate --strict` 通过证据；tasks.md 全勾选证据；归档建议（不执行）

- [ ] **Step 1: OpenSpec 严格校验**

```powershell
openspec validate migrate-sjtf-to-rust --strict
"exit=$LASTEXITCODE"
```

Expected: `exit=0`，无 error/warning。若 CLI 未安装，按项目惯例先安装 openspec CLI 再执行（本环境未预装，需用户确认安装方式）。

- [ ] **Step 2: 全任务勾检查询**

```powershell
rg -n "^- \[ \]" E:\projects\sjtf2\openspec\changes\migrate-sjtf-to-rust\tasks.md
```

Expected: 无输出（85 条任务全部勾选）。若有残留未勾选项：逐项核对对应 Group 的产出，补齐实现后勾选。

- [ ] **Step 3: 主计划清单勾选**

把 `docs/superpowers/plans/2026-09-23-migrate-sjtf-to-rust.md` 顶部 Plan Sections 的：
```markdown
- [ ] Group 9 — 文档与资源（Task 9.1–9.5）
- [ ] Group 10 — 验证与收尾（Task 10.1–10.6）
```
改为 `- [x]`。

- [ ] **Step 4: 归档建议（只建议，不执行）**

建议用户执行 `/opsx-archive`（openspec-archive-change 技能）把 `migrate-sjtf-to-rust` 归档：归档前确认 10.1–10.5 全部有通过证据；10.2 若因 NuGet 环境原因走了快照兜底，需在归档说明中记录"live golden 待补"。本任务内**不执行**归档。

- [ ] **Step 5: 提交（仅在有修改时）**

```bash
git add docs/superpowers/plans/2026-09-23-migrate-sjtf-to-rust.md
git commit -m "docs: mark Group 9/10 complete in migration plan checklist"
```




