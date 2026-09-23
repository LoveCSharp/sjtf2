//! install / uninstall / upgrade / favorites 四条流水线与下载摘要校验编排。
//! 逐行对齐 .NET 版 Program.cs（InstallOneAsync / UninstallOneAsync /
//! UpgradeOneAsync / 四个命令编排）与 InstallHelpers.cs
//! （DownloadAndVerifyAsync、六个 Run*Script 钩子执行器）。
//! 全同步：禁 async/await、禁 tokio（design.md D1、Global Constraints #17）。

use crate::arch;
use crate::config::{self, SjtfConfig};
use crate::fetch_source;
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
    // 未知 fetch_source 是硬失败（.NET Program.cs:425 在 try/catch 之外）；
    // 仅脚本运行期失败才走 skip 分支。
    fetch_source::script_path(&source_name, ctx.scripts_root)?;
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
            // 用 root_cause_msg 而非 anyhow context：context 链会让 to_string()
            // 只显示最外层消息，淹没内层真实原因（.NET 显示的是 innermost message）。
            anyhow::bail!("{name}: download failed: {}", util::root_cause_msg(&e))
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

// ---- 列表与表格输出（Task 8.7）----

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
    // 按字符数计宽（中文对齐限制：Spectre 亦用 cell 宽度近似）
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
    render_table(
        &["Name", "Version", "Description"],
        &rows,
        "installed:\n  (none)",
    )
}

fn description_of(pkg: &serde_json::Value) -> String {
    pkg.get("description")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

/// `packages list`：按名称 OrdinalIgnoreCase 排序，*c/*co 后缀标注来源。
pub fn cmd_packages_list(ctx: &PipelineCtx) -> anyhow::Result<i32> {
    let loaded: crate::packages::LoadedPackages =
        crate::packages::load(ctx.data_dir, ctx.config, ctx.download)?;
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
    rows.sort_by_key(|a| a.0.to_lowercase());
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
    println!("pkgs: fetching {remote}");
    crate::packages::update_remote(&remote, &dest, ctx.config, ctx.download)?;
    println!("pkgs: updated {}", dest.display());
    Ok(0)
}

/// `list`：installed.json + pkgs.json 描述合并展示。
pub fn cmd_list(ctx: &PipelineCtx) -> anyhow::Result<i32> {
    let installed = crate::installed::load(&ctx.data_dir.join("installed.json"))?;
    let loaded: crate::packages::LoadedPackages =
        crate::packages::load(ctx.data_dir, ctx.config, ctx.download)?;
    let mut rows: Vec<(String, String, String)> = installed
        .iter()
        .map(|(name, info)| {
            let desc = loaded
                .root
                .get(name)
                .map(description_of)
                .unwrap_or_default();
            (
                display_name(name, &loaded.new_keys, &loaded.overridden_keys),
                info.version.clone(),
                desc,
            )
        })
        .collect();
    rows.sort_by_key(|a| a.0.to_lowercase());
    println!("{}", render_installed_table(&rows));
    Ok(0)
}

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
    // 同 install_one：未知源硬失败（.NET parity）
    fetch_source::script_path(&source_name, ctx.scripts_root)?;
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

    println!(
        "{name}: upgrading from {current_version} to {}",
        plan.version
    );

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
            other => {
                anyhow::bail!("failed to parse favorites.json: element is not a string: {other}")
            }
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
        .filter(|k| !fav_names.iter().any(|f| f == k.as_str()))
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
        e.write_fetch(
            "test",
            &fetch_script(&srv.url("/demo.exe"), "portable-executable"),
        );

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
        e.write_fetch(
            "test",
            &fetch_script(&srv.url("/demo.exe"), "portable-executable"),
        );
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
        e.write_fetch(
            "test",
            r#"fn fetch() { throw "upstream html instead of json"; }"#,
        );

        let cfg = e.cfg();
        let ctx = stub_ctx(&e, &cfg);
        // fetch 失败只跳过该包（对齐 .NET InstallOneAsync 的 catch 分支），返回 Ok
        install_one("demo", &ctx).unwrap();
        assert_eq!(dl_call_count(&e), 0);
        assert!(
            !installed::load(&e.installed_path())
                .unwrap()
                .contains_key("demo")
        );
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
        e.write_fetch(
            "test",
            &fetch_script(&srv.url("/demo.exe"), "portable-executable"),
        );
        e.write_hook(
            "demo",
            "after_install",
            "afterInstall",
            r#"    throw "hook exploded";"#,
        );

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
        assert!(
            !installed::load(&e.installed_path())
                .unwrap()
                .contains_key("demo")
        );
        std::fs::remove_dir_all(&e.root).ok();
    }

    #[test]
    fn install_hooks_run_before_and_after_place_asset() {
        let e = env("install_hooks_order");
        e.write_pkgs(PKGS);
        let srv = peek_server();
        e.write_fetch(
            "test",
            &fetch_script(&srv.url("/demo.exe"), "portable-executable"),
        );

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
        assert_eq!(
            std::fs::read_to_string(e.root.join("before.state")).unwrap(),
            "not-yet"
        );
        assert_eq!(
            std::fs::read_to_string(e.root.join("after.state")).unwrap(),
            "placed"
        );
        std::fs::remove_dir_all(&e.root).ok();
    }

    #[test]
    fn install_missing_package_errors_with_name() {
        let e = env("install_missing_pkg");
        e.write_pkgs(PKGS);
        e.write_fetch(
            "test",
            &fetch_script("http://127.0.0.1:1/x.exe", "portable-executable"),
        );

        let cfg = e.cfg();
        let ctx = stub_ctx(&e, &cfg);
        let err = install_one("nope", &ctx).unwrap_err();
        assert!(
            err.to_string().contains("package \"nope\" not found"),
            "err: {err}"
        );
        std::fs::remove_dir_all(&e.root).ok();
    }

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
        download::cache_file_name(
            "demo",
            arch::current_os(),
            arch::current_arch(),
            version,
            ext,
        )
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
            let path = download_and_verify(
                &ctx,
                "demo",
                &plan,
                arch::current_os(),
                arch::current_arch(),
            )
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
            let path = download_and_verify(
                &ctx,
                "demo",
                &plan,
                arch::current_os(),
                arch::current_arch(),
            )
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
        let path = download_and_verify(
            &ctx,
            "demo",
            &plan,
            arch::current_os(),
            arch::current_arch(),
        )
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
        let path = download_and_verify(
            &ctx,
            "demo",
            &plan,
            arch::current_os(),
            arch::current_arch(),
        )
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
        let err = download_and_verify(
            &ctx,
            "demo",
            &plan,
            arch::current_os(),
            arch::current_arch(),
        )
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
        let err = download_and_verify(
            &ctx,
            "demo",
            &plan,
            arch::current_os(),
            arch::current_arch(),
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("unsupported digest algorithm"),
            "err: {err}"
        );
        assert!(!e.cache_dir.join(cache_name("v1.0.0", ".zip")).exists());
        std::fs::remove_dir_all(&e.root).ok();
    }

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
                uninstall_params: "\"/S\" \"/D={PKG_INSTALL_DIR}\" \"/R={INSTALL_DIR}\""
                    .to_string(),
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
        assert!(
            !installed::load(&e.installed_path())
                .unwrap()
                .contains_key("demo")
        );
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
        map.insert(
            "demo".to_string(),
            installed_record("v1.0.0", "portable-compressed-archive"),
        );
        e.set_installed(&map);

        let cfg = e.cfg();
        let ctx = stub_ctx(&e, &cfg);
        uninstall_one("demo", &ctx).unwrap();

        assert!(!install_full.exists(), "portable 目录应被递归删除");
        assert!(
            !installed::load(&e.installed_path())
                .unwrap()
                .contains_key("demo")
        );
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
        map.insert(
            "demo".to_string(),
            installed_record("v1.0.0", "portable-executable"),
        );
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
        map.insert(
            "demo".to_string(),
            installed_record("v1.0.0", "portable-executable"),
        );
        e.set_installed(&map);

        let cfg = e.cfg();
        let ctx = stub_ctx(&e, &cfg);
        uninstall_one("demo", &ctx).unwrap();

        // before_uninstall 在删除前执行（install_dir 仍指向真实目录）；after_uninstall 在删除后
        assert_eq!(
            std::fs::read_to_string(e.root.join("before.state")).unwrap(),
            "dir-exists"
        );
        assert_eq!(
            std::fs::read_to_string(e.root.join("after.state")).unwrap(),
            "dir-gone"
        );
        std::fs::remove_dir_all(&e.root).ok();
    }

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
        e.write_fetch(
            "test",
            &fetch_script(&srv.url("/demo.exe"), "portable-executable"),
        );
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
        e.write_fetch(
            "test",
            &fetch_script(&srv.url("/demo.exe"), "portable-executable"),
        );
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
        map.insert(
            "demo".to_string(),
            installed_record("v1.0.0", "portable-executable"),
        );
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
        e.write_fetch(
            "test",
            &fetch_script_v2(&srv.url("/demo.exe"), "portable-executable"),
        );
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
        map.insert(
            "demo".to_string(),
            installed_record("v1.0.0", "portable-executable"),
        );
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
        assert_eq!(
            std::fs::read_to_string(e.root.join("after.state")).unwrap(),
            "ran"
        );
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
        e.write_fetch(
            "test",
            &fetch_script_v2(&srv.url("/asset.zip"), "portable-executable"),
        );
        std::fs::write(e.data_dir.join("favorites.json"), r#"["fav"]"#).unwrap();

        let mut map = BTreeMap::new();
        map.insert(
            "fav".to_string(),
            installed_record("v1.0.0", "portable-executable"),
        );
        map.insert(
            "extra".to_string(),
            installed_record("v1.0.0", "portable-executable"),
        );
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
        let favs = ["extra".to_string()];
        let installed_keys = ["extra".to_string(), "Extra".to_string()];
        let to_remove: Vec<String> = installed_keys
            .iter()
            .filter(|k| !favs.iter().any(|f| f == k.as_str()))
            .cloned()
            .collect();
        assert_eq!(to_remove, vec!["Extra".to_string()]);
    }

    // ---------- Task 8.4: 命令编排、退出码与 favorites ----------

    #[test]
    fn run_install_isolates_failure_and_returns_exit_code_one() {
        let e = env("run_install_mixed");
        e.write_pkgs(
            r#"{"good": {"description":"ok","repo":"d/g","pkg_install_relative_dir":"demos/good","fetch_source":"test"}}"#,
        );
        let srv = peek_server();
        e.write_fetch(
            "test",
            &fetch_script(&srv.url("/good.exe"), "portable-executable"),
        );

        let cfg = e.cfg();
        let ctx = stub_ctx(&e, &cfg);
        // missing 不在 pkgs.json（解析失败）；good 正常安装；退出码 1（Global Constraints #16）
        let names = vec!["good".to_string(), "missing".to_string()];
        assert_eq!(run_install(&ctx, &names).unwrap(), 1);
        assert!(e.install_root.join("demos/good/good.exe").exists());
        assert!(
            installed::load(&e.installed_path())
                .unwrap()
                .contains_key("good")
        );
        std::fs::remove_dir_all(&e.root).ok();
    }

    #[test]
    fn run_install_all_success_returns_zero() {
        let e = env("run_install_ok");
        e.write_pkgs(
            r#"{"good": {"description":"ok","repo":"d/g","pkg_install_relative_dir":"demos/good","fetch_source":"test"}}"#,
        );
        let srv = peek_server();
        e.write_fetch(
            "test",
            &fetch_script(&srv.url("/good.exe"), "portable-executable"),
        );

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
        e.write_fetch(
            "test",
            &fetch_script(&srv.url("/fav.exe"), "portable-executable"),
        );
        std::fs::write(e.data_dir.join("favorites.json"), r#"["fav"]"#).unwrap();

        let cfg = e.cfg();
        let ctx = stub_ctx(&e, &cfg);
        // fav 未安装 → 走安装；已安装集合为空 → 无卸载
        assert_eq!(favorites_sync(&ctx).unwrap(), 0);
        assert!(
            installed::load(&e.installed_path())
                .unwrap()
                .contains_key("fav")
        );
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

    #[test]
    fn install_unknown_fetch_source_fails_hard() {
        // Review fix Important 2: unknown fetch_source must hard-fail
        // (.NET Program.cs:425 sits outside the try), not silently skip.
        let e = env("bad_source");
        e.write_pkgs(
            r#"{"x": {"repo":"d/x","pkg_install_relative_dir":"demos/x","fetch_source":"nope"}}"#,
        );

        let cfg = e.cfg();
        let ctx = stub_ctx(&e, &cfg);
        let err = install_one("x", &ctx).unwrap_err();
        assert!(
            err.to_string().contains("unsupported fetch_source"),
            "err: {err}"
        );
        std::fs::remove_dir_all(&e.root).ok();
    }
}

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
            "      Name  Description
━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
      fnm   Fast Node manager\n      uv    Python tool"
        );
    }

    #[test]
    fn packages_table_empty() {
        assert_eq!(render_packages_table(&[]), "packages:\n  (none)");
    }

    #[test]
    fn installed_table_renders_three_columns() {
        let rows = vec![(
            "fnm".to_string(),
            "v1.0.0".to_string(),
            "Node manager".to_string(),
        )];
        assert_eq!(
            render_installed_table(&rows),
            "      Name  Version  Description
━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
      fnm   v1.0.0   Node manager"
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
            display_name(
                "vscode",
                &["vscode".to_string()]
                    .into_iter()
                    .collect::<HashSet<String>>(),
                &overridden
            ),
            "vscode*co"
        );
    }
}
