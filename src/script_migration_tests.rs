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
const GITHUB_LATEST_RESPONSE: &str = include_str!("../tests/fixtures/github_releases_latest.json");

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
    // 注意补回尾斜杠：脚本前缀以 "/repos/" 结尾，base_url 不带斜杠
    let patched = src.replace(
        "https://api.github.com/repos/",
        &format!("{}/", srv.base_url),
    );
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
    let result = invoke_github("gh_basic", &srv, &github_pkg(SD_REGEX, false), &json!({})).unwrap();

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
    assert_eq!(
        result.as_object().unwrap().len(),
        9,
        "fetch contract: 9 keys"
    );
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
    let config = config_from_toml(
        "gh_token_bad",
        "[github]\ntoken_classic = \"github_pat_zzz\"\n",
    );
    invoke_github(
        "gh_token_bad_run",
        &srv,
        &github_pkg(SD_REGEX, false),
        &config,
    )
    .unwrap();

    let requests = seen.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert!(
        !requests[0].contains_key("authorization"),
        "non-ghp token must not be sent"
    );
}

#[test]
fn github_fetch_substitutes_pkg_install_dir_in_uninstall_program() {
    let srv = FakeServer::spawn(|_req: &Request| json_response(GITHUB_LATEST_RESPONSE));
    let result = invoke_github("gh_uninst", &srv, &github_pkg(SD_REGEX, true), &json!({})).unwrap();
    assert_eq!(result["install_program"], "setup.exe");
    assert_eq!(result["install_params"], "/S");
    // {PKG_INSTALL_DIR} 由脚本侧用 install_full 替换（specs：卸载时 Rust 不再替换）
    assert_eq!(
        result["uninstall_program"],
        "E:\\pkgs\\cli\\sd\\unins000.exe"
    );
    assert_eq!(result["uninstall_params"], "/VERYSILENT");
}

#[test]
fn github_fetch_digest_without_colon_keeps_sha256_default() {
    let srv = FakeServer::spawn(|_req: &Request| json_response(GITHUB_LATEST_RESPONSE));
    // 只匹配 gnu 资产：其 digest 没有 "算法:" 前缀
    let result = invoke_github(
        "gh_gnu",
        &srv,
        &github_pkg(r"^.*-gnu\.zip$", false),
        &json!({}),
    )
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
    // 大写模式仍应命中小写资产名（regex_test 大小写不敏感）。
    // 模式须含 X86_64：fixture 里 i686-msvc 也是首个 msvc 资产，
    // first-match 语义（与 .NET 一致）会先命中它。
    let result = invoke_github(
        "gh_ci",
        &srv,
        &github_pkg(r"^SD-V.*X86_64.*MSVC\.ZIP$", false),
        &json!({}),
    )
    .unwrap();
    assert_eq!(result["version"], "v1.32.2");
    assert!(
        result["url"]
            .as_str()
            .unwrap()
            .ends_with("sd-v1.32.2-x86_64-pc-windows-msvc.zip")
    );
}

#[test]
fn github_fetch_errors_when_no_asset_matches() {
    let srv = FakeServer::spawn(|_req: &Request| json_response(GITHUB_LATEST_RESPONSE));
    let err = invoke_github(
        "gh_nomatch",
        &srv,
        &github_pkg("^nomatch.*$", false),
        &json!({}),
    )
    .unwrap_err();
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
    let err = invoke_github("gh_500", &srv, &github_pkg(SD_REGEX, false), &json!({})).unwrap_err();
    assert!(!err.to_string().is_empty());
}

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
    // server 保持存活以防 Drop 语义变化；前缀下划线抑制 unused 告警
    let _srv = FakeServer::spawn(|_req: &Request| json_response(VSCODE_UPDATE_RESPONSE));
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
    let srv =
        FakeServer::spawn(|_req: &Request| json_response(r#"{"url": "u", "sha256hash": "aa"}"#));
    let err = invoke_vscode(&vscode_pkg(&srv.url("/x"), true)).unwrap_err();
    assert!(err.to_string().contains("productVersion"), "got: {err}");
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
