//! 跨模块共享的数据模型。对应 .NET 版 FetchSource.cs 的 `record DownloadPlan`：
//! fetch 源（Rhai 脚本）产出它，install 流水线消费它，落盘字段驱动 placement。

/// fetch 源解析结果：下载地址、摘要校验信息与三类包的落盘参数。
/// 字段名与 pkgs.json / fetch() 返回的键一一对应（见 specs 的 fetch 契约）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DownloadPlan {
    /// 上游版本字符串（如 GitHub tag_name），与 installed.json 比较决定是否跳过。
    pub version: String,
    /// 下载用的完整 URL。
    pub download_url: String,
    /// 摘要算法：sha256 / sha1 / sha512 / md5。
    pub digest_algorithm: String,
    /// 期望摘要（hex 小写）。
    pub expected_digest: String,
    /// 包类型：portable-compressed-archive / portable-executable / installer。
    pub pkg_type: String,
    /// installer 的安装程序（`{DOWNLOADED_CACHE_FILE_FULL_PATH}` 由 placement 替换）。
    pub install_program: String,
    /// installer 的安装参数（`{PKG_INSTALL_DIR}` / `{INSTALL_DIR}` 占位符）。
    pub install_params: String,
    /// installer 的卸载程序（fetch 脚本已替换 {PKG_INSTALL_DIR}）。
    pub uninstall_program: String,
    /// installer 的卸载参数。
    pub uninstall_params: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_plan_has_empty_strings_and_clones_equal() {
        let plan = DownloadPlan {
            version: "v1.2.3".into(),
            pkg_type: "portable-executable".into(),
            ..Default::default()
        };
        assert_eq!(plan.version, "v1.2.3");
        assert_eq!(plan.install_program, "");
        assert_eq!(plan.install_params, "");
        assert_eq!(plan.clone(), plan);
        assert!(format!("{plan:?}").contains("v1.2.3"));
    }

    #[test]
    fn installer_plan_carries_program_and_params() {
        let plan = DownloadPlan {
            version: "1.2.3".into(),
            download_url: "https://example.com/a.exe".into(),
            digest_algorithm: "sha256".into(),
            expected_digest: "abc".into(),
            pkg_type: "installer".into(),
            install_program: "{DOWNLOADED_CACHE_FILE_FULL_PATH}".into(),
            install_params: "/S /D={PKG_INSTALL_DIR}".into(),
            uninstall_program: "C:\\x\\unins.exe".into(),
            uninstall_params: "/S".into(),
        };
        assert_eq!(plan.download_url, "https://example.com/a.exe");
        assert_eq!(plan.uninstall_program, "C:\\x\\unins.exe");
    }
}
