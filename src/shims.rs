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

        if let Some(ds_obj) = os_obj.get("desktop_shortcut").and_then(Value::as_object) {
            create_desktop_shortcuts(ds_obj, install_root, install_full)?;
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

/// 一个 desktop_shortcut 条目解析后的字段（纯数据，跨平台可单测）。
struct ShortcutSpec {
    /// `.lnk` 文件名（键名 + `.lnk`）。
    file_name: String,
    /// 目标可执行文件完整路径。
    target_full: PathBuf,
    /// 起始目录（占位符已替换）。
    working_dir: String,
    /// 启动参数（占位符已替换）。
    arguments: String,
    /// IconLocation：`path` 或 `path,索引`。
    icon_location: String,
}

/// 解析 desktop_shortcut 的一个条目；返回 `None` 表示该条目应跳过
/// （值不是对象、缺 `target` 或 `target` 为空——对齐 .NET 的 continue 条件）。
fn shortcut_spec(
    name: &str,
    value: &Value,
    install_root: &Path,
    install_full: &Path,
) -> Option<ShortcutSpec> {
    if name.is_empty() {
        return None;
    }
    let obj = value.as_object()?;
    let target_rel = obj.get("target").and_then(Value::as_str)?;
    if target_rel.is_empty() {
        return None;
    }
    let install_root_text = install_root.to_string_lossy();
    let install_full_text = install_full.to_string_lossy();
    // 字符串字段缺失或类型不对 → 空串（对齐 .NET 的 `?.GetValue<string>() ?? ""`）。
    let field = |key: &str| obj.get(key).and_then(Value::as_str).unwrap_or("");
    Some(ShortcutSpec {
        file_name: format!("{name}.lnk"),
        target_full: install_full.join(target_rel),
        working_dir: replace_placeholders(
            field("working_dir"),
            &install_full_text,
            &install_root_text,
        ),
        arguments: replace_placeholders(field("arguments"), &install_full_text, &install_root_text),
        icon_location: resolve_icon_spec(field("icon"), install_full),
    })
}

/// 解析 icon 字段（对应 .NET InstallHelpers.ResolveIconSpec）：
/// 空串 → 空（不设置 IconLocation）；无逗号 → `{install_full}/{icon}`；
/// 有逗号 → `{install_full}/{第一个逗号前的路径},{剩余部分}`（exe 内图标索引）。
fn resolve_icon_spec(icon_raw: &str, install_full: &Path) -> String {
    if icon_raw.is_empty() {
        return String::new();
    }
    match icon_raw.split_once(',') {
        None => install_full.join(icon_raw).to_string_lossy().into_owned(),
        Some((exe_rel, index)) => {
            format!("{},{}", install_full.join(exe_rel).to_string_lossy(), index)
        }
    }
}

/// Windows 入口：解析当前用户 Desktop 目录并逐条生成 `.lnk`。
/// 桌面目录不可解析 → warning 后跳过整段（对齐 .NET 的 `GetFolderPath` 空串分支）。
#[cfg(windows)]
fn create_desktop_shortcuts(
    ds_obj: &serde_json::Map<String, Value>,
    install_root: &Path,
    install_full: &Path,
) -> anyhow::Result<()> {
    let Some(dir) = desktop_dir() else {
        eprintln!("warning: cannot resolve Desktop folder, skipping desktop_shortcut");
        return Ok(());
    };
    create_desktop_shortcuts_in(ds_obj, install_root, install_full, Some(&dir))
}

/// 非 Windows：desktop_shortcut 被忽略并打印跳过提示。
#[cfg(not(windows))]
fn create_desktop_shortcuts(
    _ds_obj: &serde_json::Map<String, Value>,
    _install_root: &Path,
    _install_full: &Path,
) -> anyhow::Result<()> {
    println!("desktop_shortcut is Windows-only, skipping");
    Ok(())
}

/// 逐条生成 `.lnk`：单条目失败只 warning 并继续（specs/shims 的硬要求，.NET 用 try/catch）。
/// `desktop_dir` 为 `None` 表示桌面目录不可解析（跳过整段，只 warning）。
#[cfg(windows)]
fn create_desktop_shortcuts_in(
    ds_obj: &serde_json::Map<String, Value>,
    install_root: &Path,
    install_full: &Path,
    desktop_dir: Option<&Path>,
) -> anyhow::Result<()> {
    let Some(desktop_dir) = desktop_dir else {
        eprintln!("warning: cannot resolve Desktop folder, skipping desktop_shortcut");
        return Ok(());
    };
    // 对齐 .NET 的 `Directory.CreateDirectory(desktopDir)`；失败不致命（create_lnk 会失败并 warning）
    let _ = std::fs::create_dir_all(desktop_dir);
    for (name, value) in ds_obj {
        let Some(spec) = shortcut_spec(name, value, install_root, install_full) else {
            continue;
        };
        let lnk_path = desktop_dir.join(&spec.file_name);
        match create_lnk(&lnk_path, &spec) {
            Ok(()) => println!(
                "desktop shortcut '{}' -> {}",
                name,
                spec.target_full.display()
            ),
            Err(e) => eprintln!("warning: failed to create shortcut '{name}': {e}"),
        }
    }
    Ok(())
}

/// 逐条删除 `{desktop_dir}/{键}.lnk`：不存在静默跳过，失败只 warning。
#[cfg(windows)]
fn remove_desktop_shortcuts_in(ds_obj: &serde_json::Map<String, Value>, desktop_dir: &Path) {
    for name in ds_obj.keys() {
        if name.is_empty() {
            continue;
        }
        let lnk_path = desktop_dir.join(format!("{name}.lnk"));
        if std::fs::symlink_metadata(&lnk_path).is_err() {
            continue;
        }
        remove_shortcut(&lnk_path);
        println!("removed desktop shortcut '{name}'");
    }
}

/// 删除 `.lnk`；失败只 warning（卸载流程不应因残留快捷方式而失败——对应 .NET Tools.RemoveShortcut）。
#[cfg(windows)]
fn remove_shortcut(lnk_path: &Path) {
    if let Err(e) = std::fs::remove_file(lnk_path) {
        eprintln!(
            "warning: failed to remove shortcut '{}': {e}",
            lnk_path.display()
        );
    }
}

/// 单引号转义给 PowerShell（`'` → `''`）。
#[cfg(windows)]
fn esc(s: &str) -> String {
    s.replace('\'', "''")
}

/// 经 `powershell.exe` + WScript.Shell COM（进程外，零 COM 绑定）生成 `.lnk`。
/// 逐行对应 .NET Tools.CreateShortcut：临时 `.ps1` → `-NoProfile -NonInteractive
/// -ExecutionPolicy Bypass -File` → 退出码非 0 读 stderr 报错 → finally 删脚本。
#[cfg(windows)]
fn create_lnk(lnk_path: &Path, spec: &ShortcutSpec) -> anyhow::Result<()> {
    let target = spec.target_full.to_string_lossy();
    let script = format!(
        r#"$ErrorActionPreference = 'Stop'
$WshShell = New-Object -ComObject WScript.Shell
$Shortcut = $WshShell.CreateShortcut('{}')
$Shortcut.TargetPath = '{}'
{}
{}
{}
$Shortcut.Save()
"#,
        esc(&lnk_path.to_string_lossy()),
        esc(&target),
        if spec.working_dir.is_empty() {
            String::new()
        } else {
            format!("$Shortcut.WorkingDirectory = '{}'", esc(&spec.working_dir))
        },
        if spec.arguments.is_empty() {
            String::new()
        } else {
            format!("$Shortcut.Arguments = '{}'", esc(&spec.arguments))
        },
        if spec.icon_location.is_empty() {
            String::new()
        } else {
            format!("$Shortcut.IconLocation = '{}'", esc(&spec.icon_location))
        },
    );

    // .NET 用 `Path.GetTempFileName() + ".ps1"`；这里带 pid + 纳秒，保证并发/多次调用不撞名
    let script_path = std::env::temp_dir().join(format!(
        "sjtf_shortcut_{}_{}.ps1",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));

    let result = (|| -> anyhow::Result<()> {
        std::fs::write(&script_path, script.as_bytes())?;
        use std::os::windows::process::CommandExt;
        let output = std::process::Command::new("powershell.exe")
            .arg("-NoProfile")
            .arg("-NonInteractive")
            .arg("-ExecutionPolicy")
            .arg("Bypass")
            .arg("-File")
            .arg(&script_path)
            // 0x0800_0000 = CREATE_NO_WINDOW，对齐 .NET 的 CreateNoWindow = true
            .creation_flags(0x0800_0000)
            .output()?;
        if !output.status.success() {
            anyhow::bail!(
                "create shortcut failed (exit {}): {}",
                output.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(())
    })();

    // finally：无论成败都删掉临时脚本
    let _ = std::fs::remove_file(&script_path);
    result
}

/// 当前用户 Desktop 目录。.NET 用 `Environment.GetFolderPath(SpecialFolder.Desktop)`，
/// Rust std 没有等价 API，直接对 shell32 做最小 FFI（仍然零 COM 绑定、零新依赖）。
#[cfg(windows)]
fn desktop_dir() -> Option<PathBuf> {
    #[link(name = "shell32")]
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn SHGetKnownFolderPath(
            rfid: *const Guid,
            dwflags: u32,
            htoken: *mut std::ffi::c_void,
            ppszpath: *mut *mut u16,
        ) -> i32;
        fn CoTaskMemFree(pv: *mut std::ffi::c_void);
    }
    use std::os::windows::ffi::OsStringExt;

    let mut out: *mut u16 = std::ptr::null_mut();
    // SAFETY: 常量 GUID 与出参指针均有效；返回的宽串由 CoTaskMemFree 释放。
    let hr = unsafe { SHGetKnownFolderPath(&FOLDERID_DESKTOP, 0, std::ptr::null_mut(), &mut out) };
    if hr != 0 || out.is_null() {
        if !out.is_null() {
            unsafe { CoTaskMemFree(out.cast()) };
        }
        return None;
    }
    let mut len = 0usize;
    unsafe {
        while *out.add(len) != 0 {
            len += 1;
        }
    }
    let path = PathBuf::from(std::ffi::OsString::from_wide(unsafe {
        std::slice::from_raw_parts(out, len)
    }));
    unsafe { CoTaskMemFree(out.cast()) };
    if path.as_os_str().is_empty() {
        None
    } else {
        Some(path)
    }
}

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

/// FOLDERID_Desktop = {B4BFCC3A-DB2C-424C-B029-7FE99A87C641}
#[cfg(windows)]
const FOLDERID_DESKTOP: Guid = Guid {
    data1: 0xb4bfcc3a,
    data2: 0xdb2c,
    data3: 0x424c,
    data4: [0xb0, 0x29, 0x7f, 0xe9, 0x9a, 0x87, 0xc6, 0x41],
};

/// 卸载期删除包的 shim：`shim[os].symlink` 与 `shim[os].shell_script` 声明的每个键，
/// 以及历史遗留的包级顶层 `symlinks` 键。路径规则与创建期一致（`{install_root}/shims/{键}`）。
/// 文件不存在时静默跳过。
///
/// 与 .NET 的一处有意差异：.NET 是 `if (pkg["shim"]) {...} else if (pkg["symlinks"]) {...}`，
/// `shim` 存在时完全不看 legacy 键；这里同时清理两段（取并集）。多删的只会是陈旧的 shim 文件，
/// 不碰安装目录，且能覆盖"同一个包定义同时带两种键"的情形。
pub fn remove_shims(pkg: &Value, os: &str, install_root: &Path) -> anyhow::Result<()> {
    let root = shims_root(install_root);
    if let Some(shim) = pkg.get("shim").and_then(Value::as_object)
        && let Some(os_obj) = shim.get(os).and_then(Value::as_object)
    {
        remove_named_files(&root, os_obj.get("symlink"))?;
        remove_named_files(&root, os_obj.get("shell_script"))?;
    }
    remove_named_files(&root, pkg.get("symlinks"))?;
    Ok(())
}

/// 删除包在 Desktop 下生成的 `.lnk`（仅 Windows，其他平台 no-op；失败只 warning）。
pub fn remove_desktop_shortcuts(pkg: &Value, os: &str) -> anyhow::Result<()> {
    #[cfg(windows)]
    {
        let Some(shim) = pkg.get("shim").and_then(Value::as_object) else {
            return Ok(());
        };
        let Some(os_obj) = shim.get(os).and_then(Value::as_object) else {
            return Ok(());
        };
        let Some(ds_obj) = os_obj.get("desktop_shortcut").and_then(Value::as_object) else {
            return Ok(());
        };
        let Some(desktop) = desktop_dir() else {
            return Ok(());
        };
        remove_desktop_shortcuts_in(ds_obj, &desktop);
    }
    #[cfg(not(windows))]
    {
        let _ = (pkg, os);
    }
    Ok(())
}

/// 删除 `{shims_root}/{键}`（键支持子目录）。键为空 → 跳过；节点缺失/非对象 → 跳过；
/// 目标文件不存在 → 静默跳过。
fn remove_named_files(shims_root: &Path, node: Option<&Value>) -> anyhow::Result<()> {
    let Some(obj) = node.and_then(Value::as_object) else {
        return Ok(());
    };
    for name in obj.keys() {
        if name.is_empty() {
            continue;
        }
        remove_shim_file(&shims_root.join(name))?;
    }
    Ok(())
}

/// 删除一个 shim 文件（符号链接本身或普通文件）。用 `symlink_metadata` 判断、不跟随链接：
/// 断链（目标已不存在）也能删掉——.NET 用 `File.Exists` 会漏掉断链。目录不是 shim 文件，跳过。
fn remove_shim_file(path: &Path) -> anyhow::Result<()> {
    let Ok(md) = std::fs::symlink_metadata(path) else {
        return Ok(());
    };
    if md.is_dir() {
        return Ok(());
    }
    println!("removing shim {}", path.display());
    std::fs::remove_file(path)?;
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

    // ---------- Task 5.3: desktop_shortcut ----------

    #[test]
    fn desktop_shortcut_spec_replaces_placeholders_and_parses_icon() {
        let install_root = Path::new(r"C:\pkgs");
        let install_full = Path::new(r"C:\pkgs\cli\windows-terminal");
        let entry = json!({
            "target": "WindowsTerminal.exe",
            "working_dir": "{PKG_INSTALL_DIR}",
            "arguments": "",
            "icon": "WindowsTerminal.exe,0"
        });
        let spec = shortcut_spec("Windows Terminal", &entry, install_root, install_full).unwrap();
        assert_eq!(spec.file_name, "Windows Terminal.lnk");
        assert_eq!(spec.target_full, install_full.join("WindowsTerminal.exe"));
        assert_eq!(spec.working_dir, r"C:\pkgs\cli\windows-terminal");
        assert_eq!(spec.arguments, "");
        assert_eq!(
            spec.icon_location,
            r"C:\pkgs\cli\windows-terminal\WindowsTerminal.exe,0"
        );

        // 无索引 icon + arguments 占位符
        let entry = json!({
            "target": "app.exe",
            "working_dir": "{INSTALL_DIR}",
            "arguments": "-d {PKG_INSTALL_DIR}",
            "icon": "app.ico"
        });
        let spec = shortcut_spec("App", &entry, install_root, install_full).unwrap();
        assert_eq!(spec.working_dir, r"C:\pkgs");
        assert_eq!(spec.arguments, r"-d C:\pkgs\cli\windows-terminal");
        assert_eq!(spec.icon_location, r"C:\pkgs\cli\windows-terminal\app.ico");

        // icon 缺省 → 空串（不设置 IconLocation）
        let entry = json!({"target": "app.exe"});
        let spec = shortcut_spec("App", &entry, install_root, install_full).unwrap();
        assert_eq!(spec.working_dir, "");
        assert_eq!(spec.arguments, "");
        assert_eq!(spec.icon_location, "");
    }

    #[test]
    fn desktop_shortcut_spec_skips_bad_entries() {
        let install_root = Path::new("/opt/pkgs");
        let install_full = Path::new("/opt/pkgs/app");
        assert!(shortcut_spec("x", &json!("not-an-object"), install_root, install_full).is_none());
        assert!(shortcut_spec("x", &json!(12), install_root, install_full).is_none());
        assert!(
            shortcut_spec(
                "x",
                &json!({"working_dir": "{INSTALL_DIR}"}),
                install_root,
                install_full
            )
            .is_none()
        );
        assert!(shortcut_spec("x", &json!({"target": ""}), install_root, install_full).is_none());
        assert!(
            shortcut_spec("x", &json!({"target": 5}), install_root, install_full).is_none(),
            "非字符串 target 也要跳过"
        );
    }

    #[test]
    #[cfg(not(windows))]
    fn desktop_shortcut_is_noop_on_non_windows() {
        let root = tmp_root("ds_off");
        let (install_root, install_full) = make_installed(&root);
        let pkg = json!({"shim": {"windows": {"desktop_shortcut": {
            "My App": {"target": "fnm.exe", "working_dir": "{PKG_INSTALL_DIR}", "icon": "fnm.exe,0"}
        }}}});
        create_shims(&pkg, "windows", &install_root, &install_full).unwrap();
        assert!(
            shim_names(&install_root).is_empty(),
            "desktop_shortcut must not create anything on non-Windows: {:?}",
            shim_names(&install_root)
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[cfg(windows)]
    #[test]
    fn desktop_shortcuts_create_lnk_via_powershell() {
        let root = tmp_root("ds_ok");
        let (install_root, install_full) = make_installed(&root);
        let desktop = root.join("Desktop");
        let ds = json!({
            "My App": {
                "target": "fnm.exe",
                "working_dir": "{PKG_INSTALL_DIR}",
                "arguments": "--new-tab",
                "icon": "fnm.exe,0"
            },
            "No Icon": {"target": "fnm.exe"},
            "Bad Entry": "skipped"
        });
        create_desktop_shortcuts_in(
            ds.as_object().unwrap(),
            &install_root,
            &install_full,
            Some(&desktop),
        )
        .unwrap();

        let lnk = desktop.join("My App.lnk");
        assert!(lnk.is_file());
        assert!(std::fs::metadata(&lnk).unwrap().len() > 0);
        assert!(desktop.join("No Icon.lnk").is_file());
        assert!(!desktop.join("Bad Entry").exists());
        std::fs::remove_dir_all(&root).ok();
    }

    #[cfg(windows)]
    #[test]
    fn desktop_shortcuts_skip_with_warning_when_desktop_unresolvable() {
        let root = tmp_root("ds_none");
        let (install_root, install_full) = make_installed(&root);
        let ds = json!({"My App": {"target": "fnm.exe"}});
        create_desktop_shortcuts_in(ds.as_object().unwrap(), &install_root, &install_full, None)
            .unwrap();
        assert!(
            !root.join("Desktop").exists(),
            "unresolvable desktop must not create anything"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[cfg(windows)]
    #[test]
    fn desktop_shortcut_entry_failure_is_warning_only_and_continues() {
        let root = tmp_root("ds_fail");
        let (install_root, install_full) = make_installed(&root);
        // 用一个"文件"占住桌面目录位置：create_dir_all 失败、CreateShortcut 也失败
        let blocker = root.join("desktop_blocker");
        std::fs::write(&blocker, b"not a dir").unwrap();
        let ds = json!({
            "First": {"target": "fnm.exe"},
            "Second": {"target": "fnm.exe"}
        });
        create_desktop_shortcuts_in(
            ds.as_object().unwrap(),
            &install_root,
            &install_full,
            Some(&blocker),
        )
        .unwrap();
        assert!(
            blocker.is_file(),
            "failed shortcut must not create a directory"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    // ---------- Task 5.4: 卸载删除 ----------

    #[test]
    fn remove_shims_deletes_symlink_shell_script_and_legacy_keys() {
        let root = tmp_root("rm_all");
        let (install_root, install_full) = make_installed(&root);
        let pkg = json!({
            "shim": {
                "windows": {
                    "symlink": {"fnm.exe": "fnm.exe", "tools/fnm.exe": "fnm.exe"},
                    "shell_script": {"fnm.cmd": "@\"{PKG_INSTALL_DIR}\\fnm.exe\" %*"}
                }
            },
            "symlinks": {"legacy.exe": "fnm.exe"}
        });
        create_shims(&pkg, "windows", &install_root, &install_full).unwrap();
        let shims = install_root.join("shims");
        // legacy 顶层键不由 create_shims 创建：手工放一个陈旧文件
        std::fs::write(shims.join("legacy.exe"), b"stale").unwrap();
        assert!(shims.join("fnm.exe").is_symlink());
        assert!(shims.join("tools/fnm.exe").is_symlink());
        assert_eq!(
            std::fs::read_to_string(shims.join("fnm.cmd")).unwrap(),
            format!("@\"{}\\fnm.exe\" %*", install_full.display())
        );

        remove_shims(&pkg, "windows", &install_root).unwrap();

        assert!(!shims.join("fnm.exe").exists());
        assert!(!shims.join("tools/fnm.exe").exists());
        assert!(!shims.join("fnm.cmd").exists());
        assert!(!shims.join("legacy.exe").exists());
        // 只删 shim，绝不碰安装目录
        assert!(install_full.join("fnm.exe").is_file());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn remove_shims_deletes_real_symlinks_without_touching_targets() {
        let root = tmp_root("rm_real_link");
        let (install_root, install_full) = make_installed(&root);
        let link = install_root.join("shims/fnm.exe");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        make_link(&link, &install_full.join("fnm.exe")).unwrap();
        assert_eq!(std::fs::read_to_string(&link).unwrap(), "MZ-new");

        let pkg = json!({"shim": {"windows": {"symlink": {"fnm.exe": "fnm.exe"}}}});
        remove_shims(&pkg, "windows", &install_root).unwrap();

        assert!(!link.exists());
        assert!(std::fs::symlink_metadata(&link).is_err());
        assert_eq!(
            std::fs::read_to_string(install_full.join("fnm.exe")).unwrap(),
            "MZ-new"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn remove_shims_silently_skips_missing_files_and_other_os() {
        let root = tmp_root("rm_missing");
        let (install_root, _install_full) = make_installed(&root);
        let shims = install_root.join("shims");
        std::fs::create_dir_all(&shims).unwrap();

        // 声明了但文件不存在 → 静默跳过
        let pkg = json!({"shim": {"windows": {"symlink": {"a.exe": "fnm.exe"}, "shell_script": {"a.cmd": "x"}}}});
        remove_shims(&pkg, "windows", &install_root).unwrap();

        // 当前 os 段不匹配 → 不动别人的 shim
        std::fs::write(shims.join("fnm.cmd"), b"keep").unwrap();
        remove_shims(&pkg, "linux", &install_root).unwrap();
        assert!(shims.join("fnm.cmd").is_file());

        // 畸形键（空键、非字符串值）与空节点也要安全
        let weird = json!({
            "shim": {"windows": {"symlink": {"": "x", "n": 1}, "shell_script": 3}},
            "symlinks": {"": "y", "n": 2}
        });
        remove_shims(&weird, "windows", &install_root).unwrap();
        assert_eq!(shim_names(&install_root), vec!["fnm.cmd".to_string()]);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn remove_desktop_shortcuts_is_noop_without_matching_os() {
        // 任何平台都安全：os 段不匹配，绝不碰真实桌面
        let pkg =
            json!({"shim": {"windows": {"desktop_shortcut": {"My App": {"target": "fnm.exe"}}}}});
        remove_desktop_shortcuts(&pkg, "linux").unwrap();
        remove_desktop_shortcuts(&json!({"symlinks": {"x": "y"}}), "windows").unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn remove_desktop_shortcuts_deletes_lnk_and_warns_on_failure() {
        let root = tmp_root("rm_lnk");
        let desktop = root.join("Desktop");
        std::fs::create_dir_all(&desktop).unwrap();
        std::fs::write(desktop.join("My App.lnk"), b"lnk").unwrap();

        let ds = json!({"My App": {"target": "fnm.exe"}, "Missing One": {"target": "b.exe"}});
        remove_desktop_shortcuts_in(ds.as_object().unwrap(), &desktop);
        assert!(!desktop.join("My App.lnk").exists());

        // 已删除的条目再来一次 → 静默跳过
        remove_desktop_shortcuts_in(ds.as_object().unwrap(), &desktop);

        // .lnk 位置上是个目录 → remove_file 失败，只 warning 不 panic
        let blocker = desktop.join("Blocked.lnk");
        std::fs::create_dir_all(&blocker).unwrap();
        let blocked = json!({"Blocked": {"target": "c.exe"}});
        remove_desktop_shortcuts_in(blocked.as_object().unwrap(), &desktop);
        assert!(blocker.is_dir());

        std::fs::remove_dir_all(&root).ok();
    }
}
