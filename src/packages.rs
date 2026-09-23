//! pkgs.json / pkgs_custom.json 加载、合并、分类；远程更新。
//! 对齐 .NET 版 Packages.cs：custom 同名整包替换（大小写不敏感）、
//! 仅内存合并不写回、*c/*co 分类供 list 展示。

use crate::config::SjtfConfig;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::path::Path;

/// 下载引擎函数签名。Task 3.4 的 `download::download_chunked` 按此签名实现，
/// main（Task 8.1）启动时把它传进来；测试传 stub。
pub type DownloadFn = fn(
    url: &str,
    dest: &Path,
    label: Option<&str>,
    max_conn: i64,
    split: i64,
    min_split_mb: i64,
) -> anyhow::Result<()>;

#[derive(Debug)]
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

pub fn load(data_dir: &Path, cfg: &SjtfConfig, dl: DownloadFn) -> anyhow::Result<LoadedPackages> {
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
            let existing_key = root.keys().find(|k| k.to_lowercase() == lower).cloned();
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

    fn stub_dl(
        _url: &str,
        dest: &Path,
        _label: Option<&str>,
        _a: i64,
        _b: i64,
        _c: i64,
    ) -> anyhow::Result<()> {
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
        write(
            &dir,
            "pkgs_custom.json",
            r#"{"mytool":{"description":"mine"}}"#,
        );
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
        update_remote(
            "https://example.com/pkgs.json",
            &dest,
            &cfg_with(""),
            stub_dl,
        )
        .unwrap();
        let text = std::fs::read_to_string(&dest).unwrap();
        assert!(text.contains("remote-only"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
