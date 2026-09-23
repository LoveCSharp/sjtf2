//! install 流水线（Task 8.2–8.7 逐步填充）。
//! 本文件当前为 Task 8.1 的接线桩：PipelineCtx 结构体 + 各命令入口桩，
//! 让 main.rs 可编译、cli 测试可运行；8.2–8.7 逐个替换为真实实现。

use crate::config::SjtfConfig;
use crate::packages::DownloadFn;
use std::path::Path;

/// 流水线共享上下文（签名与 Task 8b 的契约一字不差）。
pub struct PipelineCtx<'a> {
    pub data_dir: &'a Path,
    pub cache_dir: &'a Path,
    pub scripts_root: &'a Path,
    pub install_root: &'a Path,
    pub config: &'a SjtfConfig,
    pub download: DownloadFn,
}

// ---- Task 8.1 接线桩（8.2–8.7 替换）----

pub fn cmd_packages_list(_ctx: &PipelineCtx<'_>) -> anyhow::Result<i32> {
    anyhow::bail!("packages list not implemented yet (Task 8.7)")
}

pub fn cmd_packages_update(_ctx: &PipelineCtx<'_>) -> anyhow::Result<i32> {
    anyhow::bail!("packages update not implemented yet (Task 8.7)")
}

pub fn cmd_list(_ctx: &PipelineCtx<'_>) -> anyhow::Result<i32> {
    anyhow::bail!("list not implemented yet (Task 8.7)")
}

pub fn run_install(_ctx: &PipelineCtx<'_>, _names: &[String]) -> anyhow::Result<i32> {
    anyhow::bail!("install not implemented yet (Task 8.2)")
}

pub fn run_uninstall(_ctx: &PipelineCtx<'_>, _names: &[String]) -> anyhow::Result<i32> {
    anyhow::bail!("uninstall not implemented yet (Task 8.5)")
}

pub fn run_upgrade(_ctx: &PipelineCtx<'_>, _names: &[String], _all: bool) -> anyhow::Result<i32> {
    anyhow::bail!("upgrade not implemented yet (Task 8.6)")
}

pub fn favorites_sync(_ctx: &PipelineCtx<'_>) -> anyhow::Result<i32> {
    anyhow::bail!("favorites not implemented yet (Task 8.4)")
}
