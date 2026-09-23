//! shim 创建与卸载删除。对应 .NET 版 InstallHelpers.CreateShims / RemoveDesktopShortcuts /
//! Tools.CreateSymlink / Tools.CreateShortcut，以及 Program.cs uninstall 流程里的删 shim 分支。
//! 三类 shim 的行为契约见 openspec/changes/migrate-sjtf-to-rust/specs/shims/spec.md。

use crate::util::replace_placeholders;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// 为包创建 shim：读 `pkg["shim"][os]`，按 symlink / shell_script / desktop_shortcut 三类落盘。
/// `install_full` 是包安装目录（`{PKG_INSTALL_DIR}`），`install_root` 是安装根目录（`{INSTALL_DIR}`）。
/// 即使没有任何 shim 配置也会确保 `{install_root}/shims/` 存在
/// （对齐 .NET CreateShims 开头的 `Directory.CreateDirectory(symRoot)`）。
pub fn create_shims(
    pkg: &Value,
    os: &str,
    install_root: &Path,
    install_full: &Path,
) -> anyhow::Result<()> {
    let shims_root = shims_root(install_root);
    std::fs::create_dir_all(&shims_root)?;

    // `shim` / `shim[os]` 缺失或不是对象 → 没有可创建的 shim（.NET 直接 return）。
    let Some(shim) = pkg.get("shim").and_then(Value::as_object) else {
        return Ok(());
    };
    let Some(os_obj) = shim.get(os).and_then(Value::as_object) else {
        return Ok(());
    };

    if let Some(links) = os_obj.get("symlink").and_then(Value::as_object) {
        for (link_name, target_rel) in links {
            let Some(target_rel) = target_rel.as_str() else {
                continue;
            };
            if link_name.is_empty() || target_rel.is_empty() {
                continue;
            }
            let link_path = shims_root.join(link_name);
            if let Some(parent) = link_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let target_full = install_full.join(target_rel);
            println!("shim {} -> {}", link_path.display(), target_full.display());
                create_symlink(&link_path, &target_full)?;
                set_executable(&link_path);
            }
        }

        if let Some(scripts) = os_obj.get("shell_script").and_then(Value::as_object) {
            let install_root_text = install_root.to_string_lossy();
            let install_full_text = install_full.to_string_lossy();
            for (script_name, content) in scripts {
                let Some(content) = content.as_str() else {
                    continue;
                };
                if script_name.is_empty() || content.is_empty() {
                    continue;
                }
                let script_path = shims_root.join(script_name);
                if let Some(parent) = script_path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let replaced = replace_placeholders(content, &install_full_text, &install_root_text);
                println!("shim {}", script_path.display());
                write_utf8_no_bom(&script_path, &replaced)?;
                set_executable(&script_path);
            }
        }

        Ok(())
    }

/// `{install_root}/shims` 目录。
fn shims_root(install_root: &Path) -> PathBuf {
    install_root.join("shims")
}

/// unix 上把 shim 置为 0755（对应 .NET InstallHelpers.SetExecutable 的 Windows early-return）。
/// `chmod` 跟随符号链接，因此实际设置的是 shim 指向的可执行文件的权限位——正是想要的效果。
/// 失败只 warning：shim 是断链时 chmod 会失败，不应让整个安装失败（与 Task 4.5
/// `file_mode_0755` 的失败处理一致）。
#[cfg(unix)]
fn set_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    match std::fs::metadata(path) {
        Ok(md) => {
            let mut perm = md.permissions();
            perm.set_mode(0o755);
            if let Err(e) = std::fs::set_permissions(path, perm) {
                eprintln!("warning: failed to chmod 0755 {}: {e}", path.display());
            }
        }
        Err(e) => eprintln!("warning: cannot stat {}: {e}", path.display()),
    }
}

/// Windows 上没有 unix 模式位（`Permissions::from_mode` 在 Windows 上不存在，编译期 E0599）。
#[cfg(not(unix))]
fn set_executable(path: &Path) {
    let _ = path;
}

/// 覆盖语义：链接位置已存在普通文件/符号链接时先删掉（对应 .NET Tools.CreateSymlink 的
/// `File.Exists(linkPath) || Directory.Exists(linkPath)` → `File.Delete`）。
/// 用 `symlink_metadata` 判断、不跟随链接，因此断链也能被替换。
fn remove_existing_link(link_path: &Path) -> anyhow::Result<()> {
    match std::fs::symlink_metadata(link_path) {
        Ok(md) if md.is_file() || md.file_type().is_symlink() => {
            std::fs::remove_file(link_path)?;
            Ok(())
        }
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(anyhow::anyhow!(
            "cannot inspect {}: {e}",
            link_path.display()
        )),
    }
}

/// 创建符号链接（对应 .NET Tools.CreateSymlink）。
#[cfg(windows)]
fn create_symlink(link_path: &Path, target_path: &Path) -> anyhow::Result<()> {
    remove_existing_link(link_path)?;
    // 无开发者模式/管理员权限时返回 Os { code: 1314 }（A required privilege is not held）。
    std::os::windows::fs::symlink_file(target_path, link_path).map_err(|e| {
        anyhow::anyhow!(
            "failed to create symlink {} -> {}: {e} (Windows 需要管理员权限或已启用开发者模式)",
            link_path.display(),
            target_path.display()
        )
    })
}

/// 创建符号链接（对应 .NET Tools.CreateSymlink）。
#[cfg(unix)]
fn create_symlink(link_path: &Path, target_path: &Path) -> anyhow::Result<()> {
    remove_existing_link(link_path)?;
    std::os::unix::fs::symlink(target_path, link_path).map_err(|e| {
        anyhow::anyhow!(
            "failed to create symlink {} -> {}: {e}",
            link_path.display(),
            target_path.display()
        )
    })
}

/// 以 UTF-8 无 BOM 写文本文件。Rust 的 `&str` 本身就是无 BOM UTF-8；显式封装以对齐 .NET 的
/// `new UTF8Encoding(encoderShouldEmitUTF8Identifier: false)` 并防回归。
fn write_utf8_no_bom(path: &Path, text: &str) -> anyhow::Result<()> {
    std::fs::write(path, text.as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tmp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sjtf_shim_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 造一个"已安装"的包目录：install_full 下有一个 fnm.exe。返回 (install_root, install_full)。
    fn make_installed(root: &Path) -> (PathBuf, PathBuf) {
        let install_root = root.join("pkgs");
        let install_full = install_root.join("langs/fnm");
        std::fs::create_dir_all(&install_full).unwrap();
        std::fs::write(install_full.join("fnm.exe"), b"MZ-new").unwrap();
        (install_root, install_full)
    }

    /// 在 link 处造一个指向 target 的符号链接（平台相关）。
    #[cfg(windows)]
    fn make_link(link: &Path, target: &Path) -> std::io::Result<()> {
        std::os::windows::fs::symlink_file(target, link)
    }

    #[cfg(unix)]
    fn make_link(link: &Path, target: &Path) -> std::io::Result<()> {
        std::os::unix::fs::symlink(target, link)
    }

    fn shim_names(install_root: &Path) -> Vec<String> {
        let mut out: Vec<String> = std::fs::read_dir(install_root.join("shims"))
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        out.sort();
        out
    }

    // ---------- Task 5.1: symlink ----------

    #[test]
    fn create_shims_always_ensures_shims_dir_even_without_config() {
        let root = tmp_root("no_config");
        let (install_root, install_full) = make_installed(&root);
        create_shims(&json!({}), "windows", &install_root, &install_full).unwrap();
        assert!(install_root.join("shims").is_dir());

        // shim 键存在但当前 os 段缺失 → 同样静默放行
        create_shims(
            &json!({"shim": {"linux": {"symlink": {"a.exe": "b.exe"}}}}),
            "windows",
            &install_root,
            &install_full,
        )
        .unwrap();
        assert!(shim_names(&install_root).is_empty());

        // shim / shim[os] 不是对象 → 放行
        create_shims(
            &json!({"shim": "nope"}),
            "windows",
            &install_root,
            &install_full,
        )
        .unwrap();
        create_shims(
            &json!({"shim": {"windows": "nope"}}),
            "windows",
            &install_root,
            &install_full,
        )
        .unwrap();
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn symlink_creates_nested_key_with_parent_dirs() {
        let root = tmp_root("link_nested");
        let (install_root, install_full) = make_installed(&root);
        let pkg = json!({"shim": {"windows": {"symlink": {"tools/fnm.exe": "fnm.exe"}}}});
        create_shims(&pkg, "windows", &install_root, &install_full).unwrap();

        let link = install_root.join("shims").join("tools/fnm.exe");
        assert!(install_root.join("shims/tools").is_dir());
        assert!(link.is_symlink());
        assert_eq!(
            std::fs::read_link(&link).unwrap(),
            install_full.join("fnm.exe")
        );
        assert_eq!(std::fs::read_to_string(&link).unwrap(), "MZ-new");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn symlink_overwrites_existing_plain_file() {
        let root = tmp_root("link_overwrite_file");
        let (install_root, install_full) = make_installed(&root);
        let link = install_root.join("shims/fnm.exe");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::fs::write(&link, b"stale").unwrap();

        let pkg = json!({"shim": {"windows": {"symlink": {"fnm.exe": "fnm.exe"}}}});
        create_shims(&pkg, "windows", &install_root, &install_full).unwrap();

        assert!(link.is_symlink());
        assert_eq!(std::fs::read_to_string(&link).unwrap(), "MZ-new");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn symlink_overwrites_existing_stale_link() {
        let root = tmp_root("link_overwrite_stale");
        let (install_root, install_full) = make_installed(&root);
        let link = install_root.join("shims/fnm.exe");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        // 旧链接指向已不存在的旧目标（断链）
        make_link(&link, &install_full.join("fnm-old.exe")).unwrap();

        let pkg = json!({"shim": {"windows": {"symlink": {"fnm.exe": "fnm.exe"}}}});
        create_shims(&pkg, "windows", &install_root, &install_full).unwrap();

        assert_eq!(
            std::fs::read_link(&link).unwrap(),
            install_full.join("fnm.exe")
        );
        assert_eq!(std::fs::read_to_string(&link).unwrap(), "MZ-new");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn symlink_ignores_empty_names_and_non_string_targets() {
        let root = tmp_root("link_invalid");
        let (install_root, install_full) = make_installed(&root);
        let pkg = json!({"shim": {"windows": {"symlink": {
            "": "fnm.exe",
            "ok.exe": "",
            "bad.exe": 12
        }}}});
        create_shims(&pkg, "windows", &install_root, &install_full).unwrap();
        assert!(
            shim_names(&install_root).is_empty(),
            "no shim should be created: {:?}",
            shim_names(&install_root)
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn shim_executable_bit_set_on_unix_only() {
        let root = tmp_root("exec_bit");
        let (install_root, install_full) = make_installed(&root);
        let pkg = json!({"shim": {"linux": {"symlink": {"fnm.exe": "fnm.exe"}}}});
        create_shims(&pkg, "linux", &install_root, &install_full).unwrap();
        let link = install_root.join("shims/fnm.exe");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // chmod 跟随符号链接：断言的是链接目标的权限位
            let mode = std::fs::metadata(&link).unwrap().permissions().mode();
            assert_eq!(
                mode & 0o777,
                0o755,
                "shim target must be 0755, got {mode:o}"
            );
        }
        #[cfg(not(unix))]
        {
            // Windows 没有 unix 模式位：只验证链接确实创建了
            assert!(link.is_symlink());
        }
        std::fs::remove_dir_all(&root).ok();
    }

    // ---------- Task 5.2: shell_script ----------

    #[test]
    fn shell_script_replaces_placeholders_case_insensitively() {
        let root = tmp_root("shell_replace");
        let (install_root, install_full) = make_installed(&root);
        let pkg = json!({"shim": {"windows": {"shell_script": {
            "fnm.cmd": "@\"{PKG_INSTALL_DIR}\\fnm.exe\" %*",
            "up.sh": "#!/bin/sh\nexec {pkg_install_dir}/fnm --root {INSTALL_DIR} \"$@\"\n"
        }}}});
        create_shims(&pkg, "windows", &install_root, &install_full).unwrap();

        let expected_exe = format!("{}\\fnm.exe", install_full.display());
        let cmd = std::fs::read_to_string(install_root.join("shims/fnm.cmd")).unwrap();
        assert_eq!(cmd, format!("@\"{expected_exe}\" %*"));

        let sh = std::fs::read_to_string(install_root.join("shims/up.sh")).unwrap();
        assert_eq!(
            sh,
            format!(
                "#!/bin/sh\nexec {}/fnm --root {} \"$@\"\n",
                install_full.display(),
                install_root.display()
            )
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn shell_script_is_written_as_utf8_without_bom() {
        let root = tmp_root("shell_bom");
        let (install_root, install_full) = make_installed(&root);
        let pkg = json!({"shim": {"linux": {"shell_script": {"fnm": "#!/bin/sh\necho 中文\n"}}}});
        create_shims(&pkg, "linux", &install_root, &install_full).unwrap();

        let path = install_root.join("shims/fnm");
        let bytes = std::fs::read(&path).unwrap();
        assert!(
            !bytes.starts_with(&[0xEF, 0xBB, 0xBF]),
            "shell script must be UTF-8 without BOM: {bytes:02x?}"
        );
        // 多字节内容原样落盘（UTF-8）
        assert!(bytes.windows(3).any(|w| w == [0xE4, 0xB8, 0xAD]));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn shell_script_supports_nested_keys_and_sets_exec_bit() {
        let root = tmp_root("shell_nested");
        let (install_root, install_full) = make_installed(&root);
        let pkg = json!({"shim": {"linux": {"shell_script": {"sub/dir/fnm.sh": "#!/bin/sh\n"}}}});
        create_shims(&pkg, "linux", &install_root, &install_full).unwrap();

        let path = install_root.join("shims/sub/dir/fnm.sh");
        assert!(path.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o755);
        }
        #[cfg(not(unix))]
        {
            assert!(path.is_file());
        }
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn shell_script_ignores_empty_content_and_non_string_values() {
        let root = tmp_root("shell_invalid");
        let (install_root, install_full) = make_installed(&root);
        let pkg = json!({"shim": {"windows": {"shell_script": {
            "empty.cmd": "",
            "num.cmd": 7,
            "ok.cmd": "echo {INSTALL_DIR}"
        }}}});
        create_shims(&pkg, "windows", &install_root, &install_full).unwrap();
        assert_eq!(shim_names(&install_root), vec!["ok.cmd".to_string()]);
        std::fs::remove_dir_all(&root).ok();
    }
}
