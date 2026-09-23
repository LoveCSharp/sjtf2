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
    #[serde(default)]
    pub general: GeneralConfig,
    #[serde(default)]
    pub pkgs: PkgsConfig,
    #[serde(default)]
    pub github: GithubConfig,
    #[serde(default)]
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

/// 首跑生成的默认配置模板。注意：不含 [aria2] 段、不含 aria2_enable
/// （迁移后 aria2 已移除，见 proposal.md BREAKING 一节）。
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

    #[test]
    fn first_run_generates_config_without_aria2() {
        let dir = tmp_dir("gen");
        let path = dir.join("config.toml");
        assert!(ensure_default_config(&path).unwrap());
        assert!(
            !ensure_default_config(&path).unwrap(),
            "second call must be false"
        );

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            !text.contains("[aria2]"),
            "template must not contain [aria2] section"
        );
        assert!(
            !text.contains("aria2_enable"),
            "template must not contain aria2_enable"
        );
        assert!(text.contains("[download]"));
        assert!(text.contains("max_connection_per_server"));
        assert!(text.contains("[http.request.header]"));
        assert!(text.contains(&format!("install_dir = \"{}\"", default_install_dir())));
        // 生成物必须可被本模块重新解析（TOML 会把 \\ 反转义为 \，比较反转义形态）
        let cfg = load_from_file(&path).unwrap();
        let expected = default_install_dir().replace("\\\\", "\\");
        assert_eq!(cfg.install_dir().unwrap(), expected);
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

    #[test]
    fn legacy_aria2_config_is_tolerated_and_ignored() {
        let dir = tmp_dir("legacy");
        let path = write_cfg(
            &dir,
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
        );

        let cfg = load_from_file(&path).expect("legacy config must parse");
        assert_eq!(cfg.max_connection_per_server(), 6);
        assert_eq!(cfg.split(), 3);
        assert_eq!(cfg.min_split_size(), 1);
        assert_eq!(cfg.install_dir().unwrap(), "/opt/x");
        // 未知键静默忽略：没有任何 aria2 相关访问器存在（编译期即无 API）
        std::fs::remove_dir_all(&dir).ok();
    }
}
