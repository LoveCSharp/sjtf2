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
}
