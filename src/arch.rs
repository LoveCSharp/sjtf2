//! 操作系统与 CPU 架构标识，对齐 .NET 版 Arch.cs 的取值集合。

/// 当前 OS 标识："windows" / "linux" / "macos" / "unknown"。
pub fn current_os() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "unknown"
    }
}

/// 当前架构标识："x86_64" / "x86" / "aarch64" / "arm" / 其他架构小写名。
pub fn current_arch() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else if cfg!(target_arch = "x86") {
        "x86"
    } else if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else if cfg!(target_arch = "arm") {
        "arm"
    } else {
        // 其他架构（riscv64 等）：Rust consts 已是小写
        std::env::consts::ARCH
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_is_known_value() {
        let os = current_os();
        assert!(
            matches!(os, "windows" | "linux" | "macos" | "unknown"),
            "unexpected os: {os}"
        );
    }

    #[test]
    fn os_matches_compiled_target() {
        let expected = if cfg!(windows) {
            "windows"
        } else if cfg!(target_os = "linux") {
            "linux"
        } else if cfg!(target_os = "macos") {
            "macos"
        } else {
            "unknown"
        };
        assert_eq!(current_os(), expected);
    }

    #[test]
    fn arch_matches_compiled_target() {
        let expected = if cfg!(target_arch = "x86_64") {
            "x86_64"
        } else if cfg!(target_arch = "x86") {
            "x86"
        } else if cfg!(target_arch = "aarch64") {
            "aarch64"
        } else if cfg!(target_arch = "arm") {
            "arm"
        } else {
            "other"
        };
        let actual = current_arch();
        if expected == "other" {
            assert!(!matches!(actual, "x86_64" | "x86" | "aarch64" | "arm"));
        } else {
            assert_eq!(actual, expected);
        }
    }
}
