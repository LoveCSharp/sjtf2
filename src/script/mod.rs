pub mod host;
pub mod json;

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
