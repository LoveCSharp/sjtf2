//! 压缩包解压：扩展名格式分发、逐条目路径规范化、按已解压字节的进度。
//! 对齐 .NET 版 ArchiveExtractor.cs（SharpCompress → Rust 各格式库）。
//!
//! 设计要点（design.md D7）：
//! - 格式按扩展名分派：zip / tar.gz / tgz / tar / tar.bz2 / tbz2 / tar.xz / txz / tar.zst / tzst / 7z
//! - 条目名分隔符统一规范化为 `/`（Review Focus #1）；逃逸拒绝见 Task 4.3
//! - 7z 走 `ArchiveReader::for_each_entries` 逐条目流式读取（不用 `decompress_file`）

use crate::progress::{format_progress_line, ProgressRenderer, SpeedWindow};
use anyhow::Context;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// tar 系列解压器：把压缩文件流包装成解压后的 tar 字节流。
/// `None` 表示 `.tar`（未压缩）。
type Decompressor = fn(std::fs::File) -> anyhow::Result<Box<dyn Read>>;

/// 把压缩包解压到目标目录（不剥根）；`label` 非空时绘制进度。
/// 格式由扩展名决定（大小写不敏感）。
pub fn extract_archive(
    archive_path: &Path,
    dest_dir: &Path,
    label: Option<&str>,
) -> anyhow::Result<()> {
    std::fs::create_dir_all(dest_dir)
        .with_context(|| format!("failed to create extract dir {}", dest_dir.display()))?;

    let lowered = archive_path.to_string_lossy().to_ascii_lowercase();
    if lowered.ends_with(".zip") {
        return extract_zip(archive_path, dest_dir, label);
    }
    if lowered.ends_with(".tar.gz") || lowered.ends_with(".tgz") {
        return extract_tar(archive_path, dest_dir, Some(gz_decompressor), label);
    }
    if lowered.ends_with(".tar.bz2") || lowered.ends_with(".tbz2") {
        return extract_tar(archive_path, dest_dir, Some(bz2_decompressor), label);
    }
    if lowered.ends_with(".tar.xz") || lowered.ends_with(".txz") {
        return extract_tar(archive_path, dest_dir, Some(xz_decompressor), label);
    }
    if lowered.ends_with(".tar.zst") || lowered.ends_with(".tzst") {
        return extract_tar(archive_path, dest_dir, Some(zstd_decompressor), label);
    }
    if lowered.ends_with(".tar") {
        return extract_tar(archive_path, dest_dir, None, label);
    }
    if lowered.ends_with(".7z") {
        return extract_7z(archive_path, dest_dir, label);
    }
    anyhow::bail!("unsupported archive format: {}", archive_path.display());
}

// ---------------------------------------------------------------- zip

fn extract_zip(archive_path: &Path, dest_dir: &Path, label: Option<&str>) -> anyhow::Result<()> {
    let file = std::fs::File::open(archive_path)
        .with_context(|| format!("failed to open {}", archive_path.display()))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| {
        anyhow::anyhow!("failed to read zip archive {}: {e}", archive_path.display())
    })?;

    // 第一遍只读中央目录，累计解压后总字节（不解压数据）
    let mut total = 0u64;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| anyhow::anyhow!("failed to read zip entry #{i}: {e}"))?;
        if !entry.is_dir() {
            total += entry.size();
        }
    }

    let mut prog = ExtractProgress::new(label, total);
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| anyhow::anyhow!("failed to read zip entry #{i}: {e}"))?;
        // 目录条目不需要单独创建（写文件时会自动建父目录）
        if entry.is_dir() {
            continue;
        }
        let raw = entry.name().to_string();
        if raw.is_empty() {
            continue;
        }
        let target = entry_target(dest_dir, &raw)?;
        copy_entry(&mut entry, &target, &mut prog)?;
    }
    prog.finish();
    Ok(())
}

// ---------------------------------------------------------------- tar 家族

fn gz_decompressor(file: std::fs::File) -> anyhow::Result<Box<dyn Read>> {
    Ok(Box::new(flate2::read::GzDecoder::new(file)))
}

fn bz2_decompressor(file: std::fs::File) -> anyhow::Result<Box<dyn Read>> {
    Ok(Box::new(bzip2::read::BzDecoder::new(file)))
}

fn xz_decompressor(file: std::fs::File) -> anyhow::Result<Box<dyn Read>> {
    Ok(Box::new(xz2::read::XzDecoder::new(file)))
}

fn zstd_decompressor(file: std::fs::File) -> anyhow::Result<Box<dyn Read>> {
    Ok(Box::new(zstd::stream::read::Decoder::new(file)?))
}

fn open_tar_reader(
    archive_path: &Path,
    decompress: Option<Decompressor>,
) -> anyhow::Result<Box<dyn Read>> {
    let file = std::fs::File::open(archive_path)
        .with_context(|| format!("failed to open {}", archive_path.display()))?;
    match decompress {
        Some(f) => f(file),
        None => Ok(Box::new(file)),
    }
}

fn extract_tar(
    archive_path: &Path,
    dest_dir: &Path,
    decompress: Option<Decompressor>,
    label: Option<&str>,
) -> anyhow::Result<()> {
    // 第一遍：累计条目总字节（tar 无法在不解压的情况下得知大小，对齐 .NET 的双遍实现）
    let mut total = 0u64;
    {
        let reader = open_tar_reader(archive_path, decompress)?;
        let mut archive = tar::Archive::new(reader);
        for entry in archive
            .entries()
            .with_context(|| format!("failed to read tar entries of {}", archive_path.display()))?
        {
            let entry = entry.with_context(|| {
                format!("failed to read tar entry of {}", archive_path.display())
            })?;
            if entry.header().entry_type().is_file() {
                total += entry.size();
            }
        }
    }

    let mut prog = ExtractProgress::new(label, total);
    let reader = open_tar_reader(archive_path, decompress)?;
    let mut archive = tar::Archive::new(reader);
    for entry in archive
        .entries()
        .with_context(|| format!("failed to read tar entries of {}", archive_path.display()))?
    {
        let mut entry = entry
            .with_context(|| format!("failed to read tar entry of {}", archive_path.display()))?;
        if !entry.header().entry_type().is_file() {
            continue; // 目录/符号链接等跳过（目录由写文件时按需创建）
        }
        let raw = entry
            .path()
            .with_context(|| {
                format!(
                    "failed to read tar entry path of {}",
                    archive_path.display()
                )
            })?
            .to_string_lossy()
            .to_string();
        let target = entry_target(dest_dir, &raw)?;
        copy_entry(&mut entry, &target, &mut prog)?;
    }
    prog.finish();
    Ok(())
}

// ---------------------------------------------------------------- 7z

fn extract_7z(archive_path: &Path, dest_dir: &Path, label: Option<&str>) -> anyhow::Result<()> {
    let mut reader =
        sevenz_rust2::ArchiveReader::open(archive_path, sevenz_rust2::Password::empty()).map_err(
            |e| anyhow::anyhow!("failed to read 7z archive {}: {e}", archive_path.display()),
        )?;
    let total: u64 = reader
        .archive()
        .files
        .iter()
        .filter(|f| f.has_stream && !f.is_directory)
        .map(|f| f.size)
        .sum();

    let mut prog = ExtractProgress::new(label, total);
    let extract_dir = dest_dir.to_path_buf();
    let mut failure: Option<anyhow::Error> = None;
    reader
        .for_each_entries(|entry: &sevenz_rust2::ArchiveEntry, src: &mut dyn Read| {
            if !entry.has_stream || entry.is_directory {
                return Ok(true); // 空文件/目录条目跳过（目录由写文件时按需创建）
            }
            match (|| -> anyhow::Result<()> {
                let target = entry_target(&extract_dir, entry.name())?;
                copy_entry(src, &target, &mut prog)
            })() {
                Ok(()) => Ok(true),
                Err(e) => {
                    failure = Some(e);
                    Ok(false)
                }
            }
        })
        .map_err(|e| match failure.take() {
            Some(first) => first,
            None => anyhow::anyhow!("failed to extract {}: {e}", archive_path.display()),
        })?;
    if let Some(e) = failure {
        return Err(e);
    }
    prog.finish();
    Ok(())
}

// ---------------------------------------------------------------- 条目路径（4.3 前：仅规范化）

/// 把条目名规范化为目标路径：分隔符 `\` → `/`、忽略空段与 `.`。
/// **尚无逃逸拒绝**：`..` 与绝对路径会被原样拼接（Task 4.3 替换为安全版）。
fn entry_target(dest_dir: &Path, raw: &str) -> anyhow::Result<PathBuf> {
    let normalized = raw.replace('\\', "/");
    let mut out = PathBuf::new();
    for comp in normalized.split('/') {
        if comp.is_empty() || comp == "." {
            continue;
        }
        out.push(comp);
    }
    Ok(dest_dir.join(out))
}

/// 把一个解压出的条目写到目标路径（父目录自动创建），并累计进度。
fn copy_entry<R: Read>(
    mut reader: R,
    target: &Path,
    prog: &mut ExtractProgress<'_>,
) -> anyhow::Result<()> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let mut file = std::fs::File::create(target)
        .with_context(|| format!("failed to create {}", target.display()))?;
    let mut buf = [0u8; 65536];
    loop {
        let n = reader
            .read(&mut buf)
            .with_context(|| format!("failed to read entry {}", target.display()))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])
            .with_context(|| format!("failed to write {}", target.display()))?;
        prog.add(n as u64);
    }
    file.flush()?;
    Ok(())
}

// ---------------------------------------------------------------- 解压进度

/// 解压进度：累计已解压字节、100ms 节流刷新；仅在 `label` 非空时渲染。
struct ExtractProgress<'a> {
    label: Option<&'a str>,
    total: u64,
    extracted: u64,
    last_update: Instant,
    speed: SpeedWindow,
    renderer: Option<ProgressRenderer>,
}

impl<'a> ExtractProgress<'a> {
    fn new(label: Option<&'a str>, total: u64) -> Self {
        let renderer = label.map(|label| {
            let mut r = ProgressRenderer::new();
            r.write_line(&format_progress_line(label, 0, Some(total), 0.0, None));
            r
        });
        Self {
            label,
            total,
            extracted: 0,
            last_update: Instant::now(),
            speed: SpeedWindow::new(2.0),
            renderer,
        }
    }

    fn add(&mut self, bytes: u64) {
        self.extracted += bytes;
        let now = Instant::now();
        if now.duration_since(self.last_update).as_millis() >= 100 || self.extracted >= self.total {
            self.last_update = now;
            let speed = self.speed.sample(self.extracted);
            if let (Some(label), Some(renderer)) = (self.label, self.renderer.as_mut()) {
                renderer.write_line(&format_progress_line(
                    label,
                    self.extracted,
                    Some(self.total),
                    speed,
                    None,
                ));
            }
        }
    }

    fn finish(&mut self) {
        if let (Some(label), Some(renderer)) = (self.label, self.renderer.as_mut()) {
            let speed = self.speed.sample(self.extracted);
            renderer.write_line(&format_progress_line(
                label,
                self.extracted,
                Some(self.total),
                speed,
                None,
            ));
            renderer.end_line();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sjtf_ext_{tag}_{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 现场构造 zip（`backslash` 用例需要保留 Windows 风格反斜杠条目名）
    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) -> anyhow::Result<()> {
        let file = std::fs::File::create(path)?;
        let mut writer = zip::ZipWriter::new(file);
        let options: zip::write::SimpleFileOptions = Default::default();
        for (name, content) in entries {
            if name.ends_with('/') {
                writer.add_directory(*name, options)?;
            } else {
                writer.start_file(*name, options)?;
                writer.write_all(content)?;
            }
        }
        let file = writer.finish()?;
        file.sync_all()?;
        Ok(())
    }

    /// 现场构造 tar（可叠加压缩："" / "gz" / "bz2" / "xz" / "zst"）
    fn make_tar(path: &Path, entries: &[(&str, &[u8])], compression: &str) -> anyhow::Result<()> {
        let file = std::fs::File::create(path)?;
        let sink: Box<dyn Write> = match compression {
            "gz" => Box::new(flate2::write::GzEncoder::new(
                file,
                flate2::Compression::fast(),
            )),
            "bz2" => Box::new(bzip2::write::BzEncoder::new(
                file,
                bzip2::Compression::fast(),
            )),
            "xz" => Box::new(xz2::write::XzEncoder::new(file, 6)),
            "zst" => Box::new(zstd::stream::write::Encoder::new(file, 3)?.auto_finish()),
            _ => Box::new(file),
        };
        let mut builder = tar::Builder::new(sink);
        for (name, content) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(content.len() as u64);
            header.set_cksum();
            builder.append_data(&mut header, *name, *content)?;
        }
        builder.into_inner()?.flush()?;
        Ok(())
    }

    /// 现场构造 7z（sevenz-rust2 默认带 compress feature，可直接写）
    fn make_7z(path: &Path, entries: &[(&str, &[u8])]) -> anyhow::Result<()> {
        let mut writer = sevenz_rust2::ArchiveWriter::new(std::fs::File::create(path)?)?;
        for (name, content) in entries {
            if name.ends_with('/') {
                writer.push_archive_entry(
                    sevenz_rust2::ArchiveEntry::new_directory(name),
                    None::<&[u8]>,
                )?;
            } else {
                writer.push_archive_entry(
                    sevenz_rust2::ArchiveEntry::new_file(name),
                    Some(*content),
                )?;
            }
        }
        writer.finish()?;
        Ok(())
    }

    #[test]
    fn zip_extracts_nested_entries() {
        let dir = tmp("zip");
        let zip = dir.join("tool.zip");
        make_zip(
            &zip,
            &[
                ("tool/bin/tool.exe", b"MZ"),
                ("tool/README.txt", b"readme"),
            ],
        )
        .unwrap();
        let dest = dir.join("out");
        extract_archive(&zip, &dest, None).unwrap();
        assert_eq!(
            std::fs::read(dest.join("tool/bin/tool.exe")).unwrap(),
            b"MZ"
        );
        assert_eq!(
            std::fs::read(dest.join("tool/README.txt")).unwrap(),
            b"readme"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn windows_authors_backslash_zip_entry_extracts_as_nested_path() {
        // Review Focus #1：Windows 打包工具（资源管理器"发送到 zip 文件夹"、旧版 .NET 压缩）
        // 把分隔符写成 `\`。若不规范化，Linux 上会落一个字面含反斜杠的文件名，语义错误。
        // 本实现把 `\` 统一规范化为 `/`，两个平台的落盘语义一致（嵌套目录）；
        // unix 上额外断言没有残留字面量条目。
        let dir = tmp("backslash");
        let zip = dir.join("a.zip");
        make_zip(&zip, &[("dir\\file.txt", b"hello")]).unwrap();
        let dest = dir.join("out");
        extract_archive(&zip, &dest, None).unwrap();
        let nested = dest.join("dir").join("file.txt");
        assert!(nested.is_file(), "expected {:?} to be a file", nested);
        assert_eq!(std::fs::read(&nested).unwrap(), b"hello");
        #[cfg(unix)]
        assert!(
            !dest.join(r"dir\file.txt").exists(),
            "literal backslash entry must not exist"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn tar_variants_extract_all_formats() {
        for (ext, compression) in [
            (".tar", ""),
            (".tar.gz", "gz"),
            (".tgz", "gz"),
            (".tar.bz2", "bz2"),
            (".tbz2", "bz2"),
            (".tar.xz", "xz"),
            (".txz", "xz"),
            (".tar.zst", "zst"),
            (".tzst", "zst"),
        ] {
            let dir = tmp(&format!("tar{ext}"));
            let archive = dir.join(format!("tool{ext}"));
            make_tar(&archive, &[("tool-1.2.3/a.txt", b"hello")], compression).unwrap();
            let dest = dir.join("out");
            extract_archive(&archive, &dest, None).unwrap_or_else(|e| panic!("{ext}: {e}"));
            assert_eq!(
                std::fs::read(dest.join("tool-1.2.3/a.txt")).unwrap(),
                b"hello",
                "format {ext} did not extract"
            );
            std::fs::remove_dir_all(&dir).ok();
        }
    }

    #[test]
    fn sevenz_extracts_via_archive_reader() {
        let dir = tmp("7z");
        let archive = dir.join("tool.7z");
        make_7z(
            &archive,
            &[("tool-1.2.3/a.txt", b"seven-zip"), ("tool-1.2.3/", b"")],
        )
        .unwrap();
        let dest = dir.join("out");
        extract_archive(&archive, &dest, None).unwrap();
        assert_eq!(
            std::fs::read(dest.join("tool-1.2.3/a.txt")).unwrap(),
            b"seven-zip"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn extraction_with_label_renders_progress() {
        // label 非空时走进度条分支；只验证解压结果正确（渲染走 Task 3.1 已单测的路径）
        let dir = tmp("label");
        let zip = dir.join("tool.zip");
        let body = vec![b'x'; 4096];
        make_zip(&zip, &[("tool/a.bin", &body)]).unwrap();
        let dest = dir.join("out");
        extract_archive(&zip, &dest, Some("sjtf: extracting")).unwrap();
        assert_eq!(std::fs::read(dest.join("tool/a.bin")).unwrap(), body);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn unsupported_format_is_rejected() {
        let dir = tmp("fmt");
        let bin = dir.join("tool.rar");
        std::fs::write(&bin, b"not-an-archive").unwrap();
        let err = extract_archive(&bin, &dir.join("out"), None).unwrap_err();
        assert!(
            err.to_string().contains("unsupported archive format"),
            "err: {err}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
