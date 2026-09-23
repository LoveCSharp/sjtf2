//! 三类包的落盘与安装权限：
//! - `portable-compressed-archive` → 解压 + 剥多余单层根目录
//! - `portable-executable` → 复制为 `{name}.exe`
//! - `installer` → 执行安装程序（占位符替换 + 非零退出报错）
//! - `file_mode_0755` → unix 上设置 0755（Windows no-op，Task 4.5）

use crate::extract::expand_archive_real_root;
use crate::model::DownloadPlan;
use crate::util::replace_placeholders;
use anyhow::Context;
use std::path::Path;
use std::process::Command;

/// installer 的"下载文件即程序"占位符（大小写不敏感比较）。
const DOWNLOADED_CACHE_FILE_PLACEHOLDER: &str = "{DOWNLOADED_CACHE_FILE_FULL_PATH}";

/// 把下载好的资源落到安装目录（对齐 .NET InstallHelpers.PlaceAsset）。
pub fn place_asset(
    name: &str,
    pkg: &serde_json::Value,
    plan: &DownloadPlan,
    dl_path: &Path,
    install_root: &Path,
    install_full: &Path,
) -> anyhow::Result<()> {
    // 签名与 .NET 保持逐参数一致；pkg 当前不参与落盘（shim / 权限由调用方处理）
    let _ = pkg;
    match plan.pkg_type.as_str() {
        "portable-compressed-archive" => {
            expand_archive_real_root(dl_path, install_full, Some(&format!("{name}: extracting")))
        }
        "portable-executable" => {
            let target = install_full.join(format!("{name}.exe"));
            println!("{name}: placing exe at {}...", target.display());
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("failed to create {}", parent.display()))?;
            }
            std::fs::copy(dl_path, &target).with_context(|| {
                format!(
                    "failed to place {} at {}",
                    dl_path.display(),
                    target.display()
                )
            })?;
            Ok(())
        }
        "installer" => run_installer(name, plan, dl_path, install_root, install_full),
        other => anyhow::bail!(r#"{name}: unsupported type "{other}""#),
    }
}

/// 执行 installer：`{DOWNLOADED_CACHE_FILE_FULL_PATH}` 替换为下载文件路径，
/// `install_params` 做 `{PKG_INSTALL_DIR}` / `{INSTALL_DIR}` 替换（大小写不敏感），
/// 同步等待；退出码非 0 即该包失败。
fn run_installer(
    name: &str,
    plan: &DownloadPlan,
    dl_path: &Path,
    install_root: &Path,
    install_full: &Path,
) -> anyhow::Result<()> {
    let install_program = if plan
        .install_program
        .eq_ignore_ascii_case(DOWNLOADED_CACHE_FILE_PLACEHOLDER)
    {
        dl_path.to_string_lossy().to_string()
    } else {
        plan.install_program.clone()
    };
    if install_program.trim().is_empty() {
        anyhow::bail!("{name}: install_program is empty for installer package");
    }

    let install_params = replace_placeholders(
        &plan.install_params,
        &install_full.to_string_lossy(),
        &install_root.to_string_lossy(),
    );
    println!("{name}: running installer {install_program} {install_params}");

    let status = Command::new(&install_program)
        .args(split_command_line(&install_params))
        .status()
        .with_context(|| format!("{name}: failed to start installer {install_program}"))?;
    match status.code() {
        Some(0) => Ok(()),
        Some(code) => anyhow::bail!("{name}: installer exited with code {code}"),
        None => anyhow::bail!("{name}: installer was terminated by signal"),
    }
}

/// 把命令行字符串切成参数数组：尊重双引号（Windows 安装器参数常带引号路径）。
fn split_command_line(line: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut has_token = false;
    for ch in line.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                has_token = true;
            }
            c if c.is_whitespace() && !in_quotes => {
                if has_token {
                    args.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            c => {
                current.push(c);
                has_token = true;
            }
        }
    }
    if has_token {
        args.push(current);
    }
    args
}

/// 按 pkg.file_mode_0755 给安装目录内的文件设置 0755（仅 unix）。
/// 文件不存在打 warning 并继续；设置失败打 warning。Windows 上整体 no-op。
/// 路径相对 install_full（安装目录），时序在 place_asset 之后。
pub fn apply_file_permissions(pkg: &serde_json::Value, install_full: &Path) {
    #[cfg(windows)]
    {
        // Windows 上整体 no-op（.NET 显式 early-return 的等价物）
        let _ = (pkg, install_full);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let Some(list) = pkg.get("file_mode_0755").and_then(|v| v.as_array()) else {
            return;
        };
        for item in list {
            let Some(rel) = item.as_str() else { continue };
            if rel.is_empty() {
                continue;
            }
            let full = install_full.join(rel);
            if !full.is_file() {
                eprintln!("warning: file_mode_0755 path not found: {}", full.display());
                continue;
            }
            match std::fs::set_permissions(&full, std::fs::Permissions::from_mode(0o755)) {
                Ok(()) => println!("chmod 0755 {}", full.display()),
                Err(e) => eprintln!("warning: failed to chmod {}: {e}", full.display()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DownloadPlan;
    use std::io::Write as _;
    use std::path::PathBuf;

    fn tmp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sjtf_pl_{tag}_{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn plan_with(pkg_type: &str) -> DownloadPlan {
        DownloadPlan {
            version: "v1.0.0".into(),
            pkg_type: pkg_type.into(),
            ..Default::default()
        }
    }

    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let mut writer = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        let options: zip::write::SimpleFileOptions = Default::default();
        for (name, content) in entries {
            writer.start_file(*name, options).unwrap();
            writer.write_all(content).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn portable_executable_copies_downloaded_file_as_name_exe() {
        let dir = tmp("exe");
        let dl_path = dir.join("fnm-windows-x86_64-v1.0.0.exe");
        std::fs::write(&dl_path, b"MZ-fake-exe").unwrap();
        let install_root = dir.join("install");
        let install_full = install_root.join("langs/fnm");

        place_asset(
            "fnm",
            &serde_json::json!({}),
            &plan_with("portable-executable"),
            &dl_path,
            &install_root,
            &install_full,
        )
        .unwrap();

        let target = install_full.join("fnm.exe");
        assert_eq!(std::fs::read(target).unwrap(), b"MZ-fake-exe");
        // 覆盖已存在文件
        std::fs::write(&dl_path, b"MZ-v2").unwrap();
        place_asset(
            "fnm",
            &serde_json::json!({}),
            &plan_with("portable-executable"),
            &dl_path,
            &install_root,
            &install_full,
        )
        .unwrap();
        assert_eq!(
            std::fs::read(install_full.join("fnm.exe")).unwrap(),
            b"MZ-v2"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn portable_compressed_archive_strips_single_root_directory() {
        let dir = tmp("archive");
        let archive = dir.join("fnm-windows-x86_64-v1.0.0.zip");
        make_zip(
            &archive,
            &[
                ("fnm-1.37.0/fnm.exe", b"MZ"),
                ("fnm-1.37.0/README.md", b"doc"),
            ],
        );
        let install_root = dir.join("install");
        let install_full = install_root.join("langs/fnm");

        place_asset(
            "fnm",
            &serde_json::json!({}),
            &plan_with("portable-compressed-archive"),
            &archive,
            &install_root,
            &install_full,
        )
        .unwrap();

        assert!(install_full.join("fnm.exe").is_file());
        assert!(install_full.join("README.md").is_file());
        assert!(
            !install_full.join("fnm-1.37.0").exists(),
            "the single root dir must be stripped"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 假安装程序：把收到的参数写到自己旁边的 args.txt 后退出 0。
    /// - unix：带 shebang 的 sh 脚本 + 可执行位
    /// - Windows：.bat（`std::process::Command` 可直接启动）
    fn write_fake_installer(dir: &Path) -> PathBuf {
        #[cfg(unix)]
        let path = {
            let p = dir.join("setup.sh");
            std::fs::write(
                &p,
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$(dirname \"$0\")/args.txt\"\n",
            )
            .unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p
        };
        #[cfg(windows)]
        let path = {
            let p = dir.join("setup.bat");
            std::fs::write(
                &p,
                "@echo off\r\necho %* > \"%~dp0args.txt\"\r\nexit /b 0\r\n",
            )
            .unwrap();
            p
        };
        path
    }

    #[test]
    fn installer_runs_downloaded_file_with_substituted_placeholders() {
        let dir = tmp("installer_ok");
        let dl_path = write_fake_installer(&dir);
        let install_root = dir.join("install");
        let install_full = install_root.join("apps/demo");
        let plan = DownloadPlan {
            pkg_type: "installer".into(),
            install_program: DOWNLOADED_CACHE_FILE_PLACEHOLDER.to_string(),
            install_params: "/S /D={PKG_INSTALL_DIR} /I={INSTALL_DIR}".into(),
            ..Default::default()
        };

        place_asset(
            "demo",
            &serde_json::json!({}),
            &plan,
            &dl_path,
            &install_root,
            &install_full,
        )
        .unwrap();

        let recorded = std::fs::read_to_string(dir.join("args.txt"))
            .unwrap()
            .replace('\r', "");
        assert!(
            recorded.contains(&format!("/D={}", install_full.display())),
            "args: {recorded}"
        );
        assert!(
            recorded.contains(&format!("/I={}", install_root.display())),
            "args: {recorded}"
        );
        assert!(!recorded.contains("{PKG_INSTALL_DIR}"), "args: {recorded}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn installer_nonzero_exit_fails() {
        let dir = tmp("installer_fail");
        let dl_path = dir.join("cache-file.bin");
        std::fs::write(&dl_path, b"payload").unwrap();
        let install_root = dir.join("install");
        let install_full = install_root.join("apps/fail");

        // 假程序（按平台分支）：退出码一律为 1
        #[cfg(windows)]
        let (program, params) = ("cmd", "/c exit 1");
        #[cfg(unix)]
        let (program, params) = ("sh", "-c exit 1");

        let plan = DownloadPlan {
            pkg_type: "installer".into(),
            install_program: program.to_string(),
            install_params: params.to_string(),
            ..Default::default()
        };
        let err = place_asset(
            "fail",
            &serde_json::json!({}),
            &plan,
            &dl_path,
            &install_root,
            &install_full,
        )
        .unwrap_err();
        assert!(err.to_string().contains("exited with code 1"), "err: {err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn unsupported_type_reports_package_and_type() {
        let dir = tmp("type");
        let dl_path = dir.join("thing.bin");
        std::fs::write(&dl_path, b"x").unwrap();
        let err = place_asset(
            "magicpkg",
            &serde_json::json!({}),
            &plan_with("magic"),
            &dl_path,
            &dir,
            &dir,
        )
        .unwrap_err();
        assert_eq!(err.to_string(), r#"magicpkg: unsupported type "magic""#);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn split_command_line_respects_quotes_and_spaces() {
        assert_eq!(split_command_line("/S"), vec!["/S"]);
        assert_eq!(
            split_command_line(r#""C:\a b\setup.exe" /S /D=C:\c"#),
            vec![
                "C:\\a b\\setup.exe".to_string(),
                "/S".to_string(),
                "/D=C:\\c".to_string()
            ]
        );
        assert!(split_command_line("").is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn file_mode_0755_sets_executable_bits_and_warns_for_missing() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tmp("chmod");
        let install_full = dir.join("install");
        std::fs::create_dir_all(&install_full).unwrap();
        std::fs::write(install_full.join("build.sh"), b"echo hi").unwrap();
        std::fs::write(install_full.join("keep.txt"), b"keep").unwrap();

        let pkg = serde_json::json!({
            "file_mode_0755": ["missing/nope.sh", "build.sh", 42]
        });
        apply_file_permissions(&pkg, &install_full);

        let mode = std::fs::metadata(install_full.join("build.sh"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755, "expected 0755, got {mode:o}");
        // 未列出的文件不得获得可执行位（不假设 umask 下的具体权限位）
        let keep = std::fs::metadata(install_full.join("keep.txt"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(keep & 0o111, 0, "unlisted file must not become executable");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn file_mode_0755_absent_is_noop() {
        let dir = tmp("chmod_absent");
        let install_full = dir.join("install");
        std::fs::create_dir_all(&install_full).unwrap();
        std::fs::write(install_full.join("a.txt"), b"a").unwrap();
        apply_file_permissions(&serde_json::json!({"other": 1}), &install_full);
        apply_file_permissions(&serde_json::json!({}), &install_full);
        assert!(install_full.join("a.txt").is_file());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(windows)]
    #[test]
    fn file_mode_0755_is_noop_on_windows() {
        let dir = tmp("chmod_win");
        let install_full = dir.join("install");
        std::fs::create_dir_all(&install_full).unwrap();
        std::fs::write(install_full.join("build.sh"), b"echo hi").unwrap();
        apply_file_permissions(
            &serde_json::json!({"file_mode_0755": ["build.sh", "missing.sh"]}),
            &install_full,
        );
        assert!(install_full.join("build.sh").is_file());
        std::fs::remove_dir_all(&dir).ok();
    }
}
