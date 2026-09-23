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
