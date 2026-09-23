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
use std::sync::OnceLock;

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

    // ---------- regex ----------
    // fancy-regex 支持 JS lookahead；语义决策见 regex_test 的 doc 注释。
    engine.register_fn(
        "regex_test",
        move |pattern: Str, text: Str| -> Result<bool, Box<EvalAltResult>> {
            regex_test(&pattern, &text).map_err(anyhow_to_runtime_error)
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
                // 总超时对齐 .NET HttpClient 默认 100s（仅脚本宿主路径；下载路径刻意不设）
                .timeout(std::time::Duration::from_secs(100))
                .build()
                .expect("blocking http client")
        })
        .clone()
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DEFAULT_USER_AGENT;
    use crate::test_support::{FakeServer, Request, Response};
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
}
