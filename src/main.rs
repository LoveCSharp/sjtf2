//! sjtf - command-line skeleton tool (Rust port).
//! 入口只做启动引导与退出码；可单测的 dispatch 在 run() 中。
mod arch;
mod cli;
mod config;
mod download;
mod extract;
mod fetch_source;
mod install;
mod installed;
mod model;
mod packages;
mod paths;
mod placement;
mod progress;
mod script;
mod shims;
mod test_support;
mod util;

#[cfg(test)]
mod script_migration_tests;

use clap::Parser;
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => {
            if code != 0 {
                std::process::exit(code);
            }
        }
        Err(e) => {
            eprintln!("error: {}", util::root_cause_msg(&e));
            std::process::exit(1);
        }
    }
}

/// 启动引导：config.toml 首跑生成时返回 true（调用方应中止并退 1），
/// 并确保 install_root/shims 存在。可单测（注入 config_path）。
pub fn bootstrap(config_path: &Path) -> anyhow::Result<bool> {
    if config::ensure_default_config(config_path)? {
        return Ok(true);
    }
    // 对齐 .NET Program.cs:8 —— 每次启动确保 shims 目录存在
    if let Ok(cfg) = config::load_from_file(config_path)
        && let Ok(root) = cfg.install_dir()
    {
        let _ = std::fs::create_dir_all(Path::new(&root).join("shims"));
    }
    Ok(false)
}

/// dispatch：返回进程退出码。所有命令的错误在此收敛为退出码 1。
pub fn run(args: &[String]) -> anyhow::Result<i32> {
    // 对齐 .NET Program.cs:18-22 —— 裸运行打印提示并退 0（specs/cli 首个场景）
    if args.is_empty() {
        println!("sjtf - run with --help to see available options.");
        return Ok(0);
    }

    // 注意顺序与 .NET 一致：先 bootstrap（首跑生成 config 后中止，--help/--version
    // 在首跑也会被吞掉），再解析命令。
    let config_path = paths::data_dir().join("config.toml");
    if bootstrap(&config_path)? {
        eprintln!(
            "config.toml was generated for the first time. Please review and adjust settings (e.g. install_dir) before running sjtf again."
        );
        return Ok(1);
    }

    // clap 的 --help/--version 以 Err(DisplayHelp/DisplayVersion) 返回：打印后退 0；
    // 用法错误打印后退 2。`packages` 缺子命令属于"缺子命令打帮助"：亦退 0。
    let cli = match cli::Cli::try_parse_from(
        std::iter::once("sjtf".to_string()).chain(args.iter().cloned()),
    ) {
        Ok(cli) => cli,
        Err(e) => {
            e.print().ok();
            if matches!(
                e.kind(),
                clap::error::ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
            ) {
                return Ok(0);
            }
            return Ok(if e.use_stderr() { 2 } else { 0 });
        }
    };

    let cfg = config::load_from_file(&config_path)?;
    let data_dir = paths::data_dir();
    let cache_dir = paths::cache_dir();
    let scripts_root = paths::sub(&paths::sjtf_root(), "scripts");
    let install_root_str = cfg.install_dir()?;
    let install_root = Path::new(&install_root_str);
    let dl = download::download_chunked as packages::DownloadFn;
    let ctx = install::PipelineCtx {
        data_dir: &data_dir,
        cache_dir: &cache_dir,
        scripts_root: &scripts_root,
        install_root,
        config: &cfg,
        download: dl,
    };

    use cli::{Command, Packages};
    match cli.command {
        Command::Packages(Packages::List) => install::cmd_packages_list(&ctx),
        Command::Packages(Packages::Update) => install::cmd_packages_update(&ctx),
        Command::List => install::cmd_list(&ctx),
        Command::Install { names } => install::run_install(&ctx, &names),
        Command::Uninstall { names } => install::run_uninstall(&ctx, &names),
        Command::Upgrade { names, all } => {
            if names.is_empty() && !all {
                println!("Usage: sjtf upgrade <name>... [--all]");
                println!("  <name>   Package name(s) to upgrade");
                println!("  --all    Upgrade all installed packages");
                return Ok(0);
            }
            let names = if all {
                let installed = installed::load(&data_dir.join("installed.json"))?;
                if installed.is_empty() {
                    println!("no packages installed");
                    return Ok(0);
                }
                installed.keys().cloned().collect::<Vec<_>>()
            } else {
                names
            };
            install::run_upgrade(&ctx, &names, all)
        }
        Command::Favorites => install::favorites_sync(&ctx),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_invocation_prints_hint_and_exits_zero() {
        // Review Focus 修复 1（Critical）：specs/cli「不带参数运行 → 提示 + 退出码 0」
        assert_eq!(run(&[]).unwrap(), 0);
    }

    #[test]
    fn bare_packages_prints_usage_and_exits_zero() {
        assert_eq!(run(&["packages".to_string()]).unwrap(), 0);
    }

    #[test]
    fn bootstrap_generates_then_detects_existing() {
        let dir = std::env::temp_dir().join(format!("sjtf_bootstrap_{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let cfg_path = dir.join("config.toml");
        assert!(bootstrap(&cfg_path).unwrap(), "first call generates");
        assert!(!bootstrap(&cfg_path).unwrap(), "second call is a no-op");
        assert!(cfg_path.exists());
        std::fs::remove_dir_all(&dir).ok();
    }
}
