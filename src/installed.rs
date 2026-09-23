//! installed.json 读写。对齐 .NET 版 Installed.cs：
//! - 读取兼容旧纯字符串格式 {name:"version"}（迁移为对象，type 空串）
//! - null / 数字 / 布尔等畸形 version 降级为空串（不 panic）
//! - 根非对象按空表处理；JSON 语法错误报错并指名文件
//! - 写出为有序对象格式，uninstall_* 仅非空时包含

use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InstalledInfo {
    pub version: String,
    pub pkg_type: String,
    pub uninstall_program: String,
    pub uninstall_params: String,
}

#[derive(Deserialize)]
struct InstalledObject {
    version: Option<serde_json::Value>,
    #[serde(rename = "type")]
    pkg_type: Option<String>,
    uninstall_program: Option<String>,
    uninstall_params: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum InstalledEntryRaw {
    Object(InstalledObject),
    Version(String),
    Null,
}

/// 版本字段只接受字符串；数字/布尔/null 一律降级为空串
/// （对齐 .NET Installed.cs 与 spec Review Focus #3）。
fn version_to_string(v: &Option<serde_json::Value>) -> String {
    match v {
        Some(serde_json::Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

impl InstalledEntryRaw {
    fn into_info(self) -> InstalledInfo {
        match self {
            InstalledEntryRaw::Version(v) => InstalledInfo {
                version: v,
                ..Default::default()
            },
            InstalledEntryRaw::Null => InstalledInfo::default(),
            InstalledEntryRaw::Object(o) => InstalledInfo {
                version: version_to_string(&o.version),
                pkg_type: o.pkg_type.unwrap_or_default(),
                uninstall_program: o.uninstall_program.unwrap_or_default(),
                uninstall_params: o.uninstall_params.unwrap_or_default(),
            },
        }
    }
}

pub fn load(path: &Path) -> anyhow::Result<BTreeMap<String, InstalledInfo>> {
    if !path.exists() {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, "{}")?;
        return Ok(BTreeMap::new());
    }
    let raw = std::fs::read_to_string(path)?;
    let value: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|e| anyhow::anyhow!("invalid JSON in installed.json: {e}"))?;
    let Some(obj) = value.as_object() else {
        return Ok(BTreeMap::new());
    };
    let mut out = BTreeMap::new();
    for (name, entry) in obj {
        let parsed: InstalledEntryRaw =
            serde_json::from_value(entry.clone()).unwrap_or(InstalledEntryRaw::Null);
        out.insert(name.clone(), parsed.into_info());
    }
    Ok(out)
}

pub fn save(path: &Path, map: &BTreeMap<String, InstalledInfo>) -> anyhow::Result<()> {
    let mut obj = serde_json::Map::new();
    for (name, info) in map {
        let mut entry = serde_json::Map::new();
        entry.insert(
            "type".to_string(),
            serde_json::Value::from(info.pkg_type.clone()),
        );
        if !info.uninstall_program.is_empty() {
            entry.insert(
                "uninstall_program".to_string(),
                serde_json::Value::from(info.uninstall_program.clone()),
            );
        }
        if !info.uninstall_params.is_empty() {
            entry.insert(
                "uninstall_params".to_string(),
                serde_json::Value::from(info.uninstall_params.clone()),
            );
        }
        entry.insert(
            "version".to_string(),
            serde_json::Value::from(info.version.clone()),
        );
        obj.insert(name.clone(), serde_json::Value::Object(entry));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, serde_json::to_string(&obj)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("sjtf_inst_{tag}_{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn load_legacy_string_entries_migrate_to_objects() {
        let dir = tmp("legacy");
        let p = dir.join("installed.json");
        std::fs::write(&p, r#"{"fnm":"v1.0.0"}"#).unwrap();
        let map = load(&p).unwrap();
        let info = &map["fnm"];
        assert_eq!(info.version, "v1.0.0");
        assert_eq!(info.pkg_type, "");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn load_object_entries_with_uninstall_fields() {
        let dir = tmp("object");
        let p = dir.join("installed.json");
        std::fs::write(
            &p,
            r#"{"app":{"version":"1.2","type":"installer","uninstall_program":"C:\\x\\unins.exe","uninstall_params":"/S"}}"#,
        )
        .unwrap();
        let info = load(&p).unwrap().remove("app").unwrap();
        assert_eq!(info.version, "1.2");
        assert_eq!(info.pkg_type, "installer");
        assert_eq!(info.uninstall_program, "C:\\x\\unins.exe");
        assert_eq!(info.uninstall_params, "/S");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn load_null_and_numeric_versions_degrade_gracefully() {
        let dir = tmp("degrade");
        let p = dir.join("installed.json");
        std::fs::write(&p, r#"{"a":null,"b":{"version":123},"c":{"version":true}}"#).unwrap();
        let map = load(&p).unwrap();
        assert_eq!(map["a"].version, "");
        assert_eq!(map["a"].pkg_type, "");
        assert_eq!(map["b"].version, ""); // 数字 version 降级为空串（对齐 .NET）
        assert_eq!(map["c"].version, ""); // bool 等非法值按空记录
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn load_root_array_is_empty_table_not_error() {
        let dir = tmp("array_root");
        let p = dir.join("installed.json");
        std::fs::write(&p, r#"["fnm","uv"]"#).unwrap();
        assert!(load(&p).unwrap().is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn load_invalid_json_errors_naming_file() {
        let dir = tmp("invalid");
        let p = dir.join("installed.json");
        std::fs::write(&p, "{\"fnm\": ").unwrap();
        let err = load(&p).unwrap_err();
        assert!(err.to_string().contains("installed.json"), "got: {err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn load_missing_file_creates_empty_object() {
        let dir = tmp("missing");
        let p = dir.join("installed.json");
        assert!(load(&p).unwrap().is_empty());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn save_writes_sorted_object_form_omitting_empty_uninstall_fields() {
        let dir = tmp("save");
        let p = dir.join("installed.json");
        let mut map = BTreeMap::new();
        map.insert(
            "zz".to_string(),
            InstalledInfo {
                version: "9".into(),
                pkg_type: "installer".into(),
                uninstall_program: "u.exe".into(),
                uninstall_params: "".into(),
            },
        );
        map.insert(
            "aa".to_string(),
            InstalledInfo {
                version: "1".into(),
                pkg_type: "portable-executable".into(),
                uninstall_program: "".into(),
                uninstall_params: "".into(),
            },
        );
        save(&p, &map).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        // 有序键 + uninstall 仅在非空时出现 + 紧凑无缩进
        assert_eq!(
            text,
            r#"{"aa":{"type":"portable-executable","version":"1"},"zz":{"type":"installer","uninstall_program":"u.exe","version":"9"}}"#
        );
        // 回读一致
        assert_eq!(load(&p).unwrap(), map);
        std::fs::remove_dir_all(&dir).ok();
    }
}
