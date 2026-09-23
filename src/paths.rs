//! 路径解析：sjtf 根目录取可执行文件所在目录（对齐 .NET Paths.cs 的
//! Environment.ProcessPath 语义），data/ 与 cache/ 位于其下并惰性创建。

use std::path::{Path, PathBuf};

/// 拼接根目录下的一段路径（纯函数，便于测试）。
pub fn sub(root: &Path, name: &str) -> PathBuf {
    root.join(name)
}

/// fetch 脚本目录（不创建）。
pub fn fetch_scripts_dir_from(root: &Path) -> PathBuf {
    sub(root, "scripts/fetch")
}

/// 钩子脚本目录（不创建）。
pub fn hooks_scripts_dir_from(root: &Path) -> PathBuf {
    sub(root, "scripts/hooks")
}

/// sjtf 根目录 = 当前可执行文件所在目录。
pub fn sjtf_root() -> PathBuf {
    let exe = std::env::current_exe().expect("cannot determine current executable path");
    let dir = exe.parent().expect("executable has no parent directory");
    dir.to_path_buf()
}

/// `data/` 目录，不存在则创建。
pub fn data_dir() -> PathBuf {
    let d = sub(&sjtf_root(), "data");
    std::fs::create_dir_all(&d).ok();
    d
}

/// `cache/` 目录，不存在则创建。
pub fn cache_dir() -> PathBuf {
    let d = sub(&sjtf_root(), "cache");
    std::fs::create_dir_all(&d).ok();
    d
}

/// fetch 脚本目录。
pub fn fetch_scripts_dir() -> PathBuf {
    fetch_scripts_dir_from(&sjtf_root())
}

/// 钩子脚本目录。
pub fn hooks_scripts_dir() -> PathBuf {
    hooks_scripts_dir_from(&sjtf_root())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn sub_appends_path_segment() {
        let root = Path::new("/opt/sjtf");
        assert_eq!(sub(root, "data"), Path::new("/opt/sjtf/data"));
        assert_eq!(sub(root, "cache"), Path::new("/opt/sjtf/cache"));
    }

    #[test]
    fn script_dirs_are_under_root() {
        let root = Path::new("/opt/sjtf");
        assert_eq!(fetch_scripts_dir_from(root), root.join("scripts/fetch"));
        assert_eq!(hooks_scripts_dir_from(root), root.join("scripts/hooks"));
    }

    #[test]
    fn runtime_data_and_cache_dirs_exist() {
        // 副作用：在测试可执行文件旁建 data//cache/（位于 target/，已被 gitignore）
        let data = data_dir();
        let cache = cache_dir();
        assert!(data.is_dir() && data.ends_with("data"));
        assert!(cache.is_dir() && cache.ends_with("cache"));
    }

    #[test]
    fn runtime_root_resolves_to_existing_dir() {
        assert!(sjtf_root().is_dir());
    }
}
