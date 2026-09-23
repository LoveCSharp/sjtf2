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
        .map(|n| {
            scripts_root
                .join("fetch")
                .join(format!("{n}{FETCH_SUFFIX}"))
        })
}

/// 定位源脚本；未知源报错并列已发现名单。
/// 注意调用时序语义（终审 Important 2）：.NET 的 `FetchSources.Get()` 在
/// try/catch **之外**（Program.cs:425 vs 431），因此"源不存在"是硬失败，
/// 而脚本运行期失败才是 skip。调用方须先调本函数，再调 <see cref="resolve"/>。
pub fn script_path(source_name: &str, scripts_root: &Path) -> anyhow::Result<PathBuf> {
    find_script(scripts_root, source_name).ok_or_else(|| {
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
    })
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

    fn required(
        obj: &serde_json::Map<String, serde_json::Value>,
        key: &str,
    ) -> anyhow::Result<String> {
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

    fn call(root: &Path, source: &str, pkg: &serde_json::Value) -> anyhow::Result<DownloadPlan> {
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
        // 实际消息来自 Group 6 的 invoke_fetch（"must return a map"），
        // plan_from_script_result 的 "not a map" 是 Rust 侧二次兜底
        assert!(
            err.to_string().contains("must return a map") || err.to_string().contains("not a map"),
            "got: {err}"
        );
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
        assert!(err.to_string().contains("discovered: (none)"), "got: {err}");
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
