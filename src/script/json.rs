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
