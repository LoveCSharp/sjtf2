//! 跨模块小工具：异常链根因、字节格式化、部分下载清理、安装占位符替换。
//! 对齐 .NET 版 Tools.cs / Formatters.cs 的行为。

use std::path::Path;

/// 取异常链最内层消息（对齐 .NET GetInnermostException 的可读性）。
pub fn root_cause_msg(err: &anyhow::Error) -> String {
    err.chain()
        .last()
        .map(|e| e.to_string())
        .unwrap_or_else(|| err.to_string())
}

/// 人类可读字节数：B / KB / MB / GB（对齐 .NET Formatters.FormatSize）。
pub fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / 1024.0 / 1024.0)
    } else {
        format!("{:.2} GB", bytes as f64 / 1024.0 / 1024.0 / 1024.0)
    }
}

/// 清理不完整下载产物：目标文件 + 同目录下 `{filename}.parts_*` 临时目录。
pub fn cleanup_partial_download(dest: &Path) {
    let _ = std::fs::remove_file(dest);
    let pattern = match dest.file_name() {
        Some(name) => format!("{}.parts_*", name.to_string_lossy()),
        None => return,
    };
    if let Some(parent) = dest.parent()
        && let Ok(entries) = std::fs::read_dir(parent) {
            for entry in entries.flatten() {
                let fname = entry.file_name();
                if glob_match(&pattern, &fname.to_string_lossy()) {
                    let _ = std::fs::remove_dir_all(entry.path());
                }
            }
        }
}

/// 仅支持 `*` 通配的最小 glob 匹配（parts 目录名用）。
fn glob_match(pattern: &str, text: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == text,
        Some((prefix, suffix)) => {
            text.len() >= prefix.len() + suffix.len()
                && text.starts_with(prefix)
                && text.ends_with(suffix)
        }
    }
}

/// 大小写不敏感替换安装占位符：{PKG_INSTALL_DIR} → pkg_install_dir，
/// {INSTALL_DIR} → install_dir。对齐 .NET 的 OrdinalIgnoreCase 替换。
pub fn replace_placeholders(text: &str, pkg_install_dir: &str, install_dir: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        // 取到下一个 '}' 为止的 token
        if let Some(end_rel) = after.find('}') {
            let token = &after[1..end_rel];
            let replacement = if token.eq_ignore_ascii_case("PKG_INSTALL_DIR") {
                Some(pkg_install_dir)
            } else if token.eq_ignore_ascii_case("INSTALL_DIR") {
                Some(install_dir)
            } else {
                None
            };
            match replacement {
                Some(r) => out.push_str(r),
                None => out.push_str(&after[..=end_rel]),
            }
            rest = &after[end_rel + 1..];
        } else {
            out.push_str(after);
            break;
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    

    #[test]
    fn format_size_boundaries() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(1024), "1.0 KB");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(1024 * 1024), "1.0 MB");
        assert_eq!(format_size(1024 * 1024 * 1024), "1.00 GB");
        assert_eq!(
            format_size(1024 * 1024 * 1024 + 512 * 1024 * 1024),
            "1.50 GB"
        );
    }

    #[test]
    fn root_cause_returns_innermost_message() {
        let err = anyhow::Error::new(std::io::Error::other("disk full"))
            .context("download failed")
            .context("install fnm failed");
        assert_eq!(root_cause_msg(&err), "disk full");
    }

    #[test]
    fn cleanup_removes_file_and_parts_dirs() {
        let dir = std::env::temp_dir().join(format!("sjtf_cleanup_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("fnm-windows-x86_64-v1.0.0.zip");
        std::fs::write(&dest, b"partial").unwrap();
        let parts = dir.join("fnm-windows-x86_64-v1.0.0.zip.parts_1234");
        std::fs::create_dir_all(&parts).unwrap();
        std::fs::write(parts.join("chunk_0000"), b"x").unwrap();

        cleanup_partial_download(&dest);

        assert!(!dest.exists());
        assert!(!parts.exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn replace_placeholders_case_insensitive() {
        assert_eq!(
            replace_placeholders(
                "@\"{pkg_install_dir}\\fnm.exe\" %*",
                "C:\\pkgs\\langs\\fnm",
                "C:\\pkgs"
            ),
            "@\"C:\\pkgs\\langs\\fnm\\fnm.exe\" %*"
        );
        assert_eq!(
            replace_placeholders("/S /D={INSTALL_DIR}", "C:\\x", "C:\\pkgs"),
            "/S /D=C:\\pkgs"
        );
        // 未知 token 原样保留
        assert_eq!(replace_placeholders("{UNKNOWN}", "a", "b"), "{UNKNOWN}");
        // 无占位符原样返回
        assert_eq!(replace_placeholders("plain", "a", "b"), "plain");
    }
}
