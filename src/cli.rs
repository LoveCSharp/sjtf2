//! 命令面定义（clap derive）。别名与 .NET 版 System.CommandLine 一一对应。

use clap::{Parser, Subcommand};

#[derive(Parser, Debug)]
#[command(name = "sjtf", version, about = "sjtf - command-line skeleton tool.")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Manage package definitions.
    #[command(visible_alias = "pkgs", subcommand)]
    Packages(Packages),

    /// List installed packages from installed.json.
    #[command(visible_alias = "ls")]
    List,

    /// Install one or more packages.
    #[command(visible_alias = "i")]
    Install {
        /// Package name(s) to install
        #[arg(required = true, num_args = 1..)]
        names: Vec<String>,
    },

    /// Uninstall one or more packages.
    #[command(visible_aliases = ["u", "rm", "remove"])]
    Uninstall {
        /// Package name(s) to uninstall
        #[arg(required = true, num_args = 1..)]
        names: Vec<String>,
    },

    /// Upgrade one or more installed packages.
    #[command(visible_alias = "up")]
    Upgrade {
        /// Package name(s) to upgrade (empty with --all to upgrade all)
        names: Vec<String>,

        /// Upgrade all installed packages.
        #[arg(long)]
        all: bool,
    },

    /// Sync installed packages with favorites.json.
    #[command(visible_alias = "favors")]
    Favorites,
}

#[derive(Subcommand, Debug)]
pub enum Packages {
    /// List packages defined in pkgs.json.
    #[command(visible_alias = "ls")]
    List,
    /// Update pkgs.json from remote source.
    #[command(visible_alias = "up")]
    Update,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("sjtf").chain(args.iter().copied()))
    }

    #[test]
    fn parses_packages_list_with_aliases() {
        for alias in ["packages list", "pkgs list", "pkgs ls", "packages ls"] {
            let cli = parse(&alias.split(' ').collect::<Vec<_>>()).expect(alias);
            assert!(
                matches!(cli.command, Command::Packages(Packages::List)),
                "{alias}"
            );
        }
    }

    #[test]
    fn parses_packages_update_with_aliases() {
        for alias in ["packages update", "pkgs update", "pkgs up"] {
            let cli = parse(&alias.split(' ').collect::<Vec<_>>()).expect(alias);
            assert!(
                matches!(cli.command, Command::Packages(Packages::Update)),
                "{alias}"
            );
        }
    }

    #[test]
    fn parses_list_alias() {
        let cli = parse(&["ls"]).unwrap();
        assert!(matches!(cli.command, Command::List));
        let cli = parse(&["list"]).unwrap();
        assert!(matches!(cli.command, Command::List));
    }

    #[test]
    fn parses_install_and_aliases_with_names() {
        for alias in ["install", "i"] {
            let cli = parse(&[alias, "fnm", "uv"]).expect(alias);
            match cli.command {
                Command::Install { names } => assert_eq!(names, vec!["fnm", "uv"]),
                other => panic!("{alias}: got {other:?}"),
            }
        }
    }

    #[test]
    fn parses_uninstall_aliases() {
        for alias in ["uninstall", "u", "rm", "remove"] {
            let cli = parse(&[alias, "fnm"]).expect(alias);
            assert!(matches!(cli.command, Command::Uninstall { .. }), "{alias}");
        }
    }

    #[test]
    fn parses_upgrade_variants() {
        let cli = parse(&["upgrade", "fnm"]).unwrap();
        assert!(
            matches!(&cli.command, Command::Upgrade { names, all: false } if names == &vec!["fnm".to_string()])
        );
        let cli = parse(&["up", "--all"]).unwrap();
        assert!(matches!(&cli.command, Command::Upgrade { names, all: true } if names.is_empty()));
    }

    #[test]
    fn parses_favorites_aliases() {
        for alias in ["favorites", "favors"] {
            let cli = parse(&[alias]).expect(alias);
            assert!(matches!(cli.command, Command::Favorites), "{alias}");
        }
    }

    #[test]
    fn rejects_install_without_names() {
        assert!(
            parse(&["install"]).is_err(),
            "install requires OneOrMore names"
        );
    }

    #[test]
    fn unknown_command_errors() {
        assert!(parse(&["bogus"]).is_err());
    }
}
