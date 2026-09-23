//! 压缩包解压：扩展名格式分发、逐条目路径规范化、按已解压字节的进度。
//! 对齐 .NET 版 ArchiveExtractor.cs（SharpCompress → Rust 各格式库）。
//!
//! 设计要点（design.md D7）：
//! - 格式按扩展名分派：zip / tar.gz / tgz / tar / tar.bz2 / tbz2 / tar.xz / txz / tar.zst / tzst / 7z
//! - 条目名分隔符统一规范化为 `/`（Review Focus #1）；逃逸拒绝见 Task 4.3
//! - 7z 走 `ArchiveReader::for_each_entries` 逐条目流式读取（不用 `decompress_file`）

use crate::paths::cache_dir;
use crate::progress::{ProgressRenderer, SpeedWindow, format_progress_line};
use anyhow::Context;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// tar 系列解压器：把压缩文件流包装成解压后的 tar 字节流。
/// `None` 表示 `.tar`（未压缩）。
type Decompressor = fn(std::fs::File) -> anyhow::Result<Box<dyn Read>>;

/// 剥根的最大层数（对齐 .NET `for (int i = 0; i < 100; i++)`）。
const MAX_ROOT_STRIP_DEPTH: usize = 100;

/// 解压压缩包并自动剥离多余的单层根目录（对齐 .NET ArchiveExtractor.ExpandArchiveRealRoot）：
/// 解压到 `cache/extract_{毫秒}_{序号}_{包名}` 临时目录 → 循环剥单层根（最多 100 层）→
/// 把真实根内容递归复制到 dest_dir；无论成败都删除临时目录。
pub fn expand_archive_real_root(
    archive_path: &Path,
    dest_dir: &Path,
    label: Option<&str>,
) -> anyhow::Result<()> {
    let temp = new_temp_dir(archive_path)?;
    std::fs::create_dir_all(&temp)
        .with_context(|| format!("failed to create temp extract dir {}", temp.display()))?;
    let result = (|| -> anyhow::Result<()> {
        extract_archive(archive_path, &temp, label)?;
        let root = real_root_under(&temp)?;
        copy_dir(&root, dest_dir)
    })();
    let _ = std::fs::remove_dir_all(&temp);
    result
}

/// 循环剥离多余的单层根目录（对齐 .NET）：目录下只有一个条目且它是目录时下降一层，
/// 最多 MAX_ROOT_STRIP_DEPTH 层。
fn real_root_under(dir: &Path) -> anyhow::Result<PathBuf> {
    let mut root = dir.to_path_buf();
    for _ in 0..MAX_ROOT_STRIP_DEPTH {
        let mut entries = std::fs::read_dir(&root)
            .with_context(|| format!("failed to list {}", root.display()))?
            .collect::<std::result::Result<Vec<_>, _>>()
            .with_context(|| format!("failed to list {}", root.display()))?;
        entries.sort_by_key(|entry| entry.file_name());
        if entries.len() != 1 || !entries[0].path().is_dir() {
            break;
        }
        root = entries[0].path();
    }
    Ok(root)
}

/// 递归复制目录（对齐 .NET ArchiveExtractor.CopyDir；目标已存在的文件被覆盖）。
fn copy_dir(src: &Path, dest: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(dest)
        .with_context(|| format!("failed to create {}", dest.display()))?;
    for entry in
        std::fs::read_dir(src).with_context(|| format!("failed to list {}", src.display()))?
    {
        let entry =
            entry.with_context(|| format!("failed to read dir entry of {}", src.display()))?;
        let target = dest.join(entry.file_name());
        let file_type = entry
            .file_type()
            .with_context(|| format!("failed to stat {}", entry.path().display()))?;
        if file_type.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else if file_type.is_file() {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("failed to create {}", parent.display()))?;
            }
            std::fs::copy(entry.path(), &target)
                .with_context(|| format!("failed to copy to {}", target.display()))?;
        }
    }
    Ok(())
}

fn epoch_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// 进程内自增序号：同一毫秒内的多次解压也必须拿到不同的临时目录名
/// （并行运行的测试与两次安装都可能落在同一毫秒，只用毫秒会互相踩）。
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// 在 cache/ 下取一个不存在的临时解压目录：`extract_{毫秒}_{序号}_{包名}`。
/// 包名只保留字母数字与 `-_.`（其余字符换成 `_`），便于测试按包名前缀断言清理。
fn new_temp_dir(archive_path: &Path) -> anyhow::Result<PathBuf> {
    let stem: String = archive_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let cache = cache_dir();
    loop {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = cache.join(format!("extract_{}_{}_{stem}", epoch_millis(), seq));
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
}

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

// ---------------------------------------------------------------- 条目路径安全

/// 把压缩包内的条目名规范化为**相对**安全路径：
/// - 分隔符 `\` 一律规范化为 `/`（Review Focus #1）
/// - 拒绝绝对路径（`/x`、`\x`、盘符 `C:\x`、UNC `\\srv\share`）与 `..` 逃逸
/// - 忽略空段与 `.`；空条目名返回 `None`
/// Windows 保留设备名判断（大小写不敏感，可带扩展名）。
fn is_windows_reserved(name: &str) -> bool {
    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    let stem = name.split('.').next().unwrap_or("");
    RESERVED.iter().any(|r| stem.eq_ignore_ascii_case(r))
}

fn sanitize_entry_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = trimmed.replace('\\', "/");
    // 绝对路径 / 盘符前缀 / UNC 一律拒绝
    if normalized.starts_with('/') || is_drive_prefixed(&normalized) {
        return None;
    }
    let mut out = PathBuf::new();
    for comp in normalized.split('/') {
        if comp.is_empty() || comp == "." {
            continue;
        }
        if comp == ".." {
            return None;
        }
        if is_windows_reserved(comp) {
            return None;
        }
        out.push(comp);
    }
    if out.as_os_str().is_empty() {
        return None;
    }
    Some(out)
}

/// 判断 `C:` / `c:` 形式的盘符前缀（UNC 已被开头的 `//` 规则拒绝）。
fn is_drive_prefixed(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// 拼接条目目标路径；越界条目返回含条目名的错误。
fn entry_target(dest_dir: &Path, raw: &str) -> anyhow::Result<PathBuf> {
    match sanitize_entry_path(raw) {
        Some(rel) => Ok(dest_dir.join(rel)),
        None => anyhow::bail!("refusing to extract entry with unsafe path: {raw}"),
    }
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
            &[("tool/bin/tool.exe", b"MZ"), ("tool/README.txt", b"readme")],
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

    #[test]
    fn expand_strips_single_root_directory() {
        let dir = tmp("expand_single");
        let archive = dir.join("tool.zip");
        make_zip(
            &archive,
            &[
                ("tool-1.2.3/bin/tool.exe", b"bin"),
                ("tool-1.2.3/a.txt", b"a"),
            ],
        )
        .unwrap();
        let dest = dir.join("install");
        expand_archive_real_root(&archive, &dest, None).unwrap();
        assert_eq!(std::fs::read(dest.join("bin/tool.exe")).unwrap(), b"bin");
        assert_eq!(std::fs::read(dest.join("a.txt")).unwrap(), b"a");
        assert!(!dest.join("tool-1.2.3").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn expand_strips_multi_level_root() {
        let dir = tmp("expand_multi");
        let archive = dir.join("nested.zip");
        // 多层冗余单目录链 a/b/c/ → 全部剥掉（100 层边界由 real_root_under 单测覆盖）
        make_zip(
            &archive,
            &[("a/b/c/tool.exe", b"bin"), ("a/b/c/a.txt", b"a")],
        )
        .unwrap();
        let dest = dir.join("install");
        expand_archive_real_root(&archive, &dest, None).unwrap();
        assert_eq!(std::fs::read(dest.join("tool.exe")).unwrap(), b"bin");
        assert_eq!(std::fs::read(dest.join("a.txt")).unwrap(), b"a");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn expand_keeps_root_when_multiple_top_level_entries() {
        let dir = tmp("expand_multi_entry");
        let archive = dir.join("multi.zip");
        // 两个顶层条目 → 不存在"唯一单层根"→ 不剥离
        make_zip(
            &archive,
            &[("bin/tool.exe", b"bin"), ("README.md", b"readme")],
        )
        .unwrap();
        let dest = dir.join("install");
        expand_archive_real_root(&archive, &dest, None).unwrap();
        assert!(dest.join("bin/tool.exe").is_file());
        assert!(dest.join("README.md").is_file());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn expand_keeps_root_when_single_top_level_file() {
        let dir = tmp("expand_single_file");
        let archive = dir.join("toolsingle.zip");
        make_zip(&archive, &[("tool.exe", b"MZ")]).unwrap();
        let dest = dir.join("install");
        expand_archive_real_root(&archive, &dest, None).unwrap();
        assert!(dest.join("tool.exe").is_file());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn expand_cleans_temp_dir_even_on_failure() {
        let dir = tmp("expand_fail");
        let archive = dir.join("broken.zip");
        // 非 zip 内容：解压阶段立即失败（覆盖 finally 清理路径）
        std::fs::write(&archive, b"this is definitely not a zip").unwrap();
        let dest = dir.join("install");
        assert!(
            expand_archive_real_root(&archive, &dest, None).is_err(),
            "corrupt archive must fail"
        );
        assert!(!dest.exists(), "nothing must be copied on failure");
        let leftovers: Vec<_> = std::fs::read_dir(crate::paths::cache_dir())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.starts_with("extract_") && n.ends_with("_broken"))
            .collect();
        assert!(leftovers.is_empty(), "temp dirs left: {leftovers:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn expand_removes_temp_dir_on_success() {
        let dir = tmp("expand_clean");
        let archive = dir.join("cleanup_tool.zip");
        make_zip(&archive, &[("tool/a.txt", b"a")]).unwrap();
        // 只统计本测试包名（stem = "cleanup_tool"）的临时目录，避免并行测试互相干扰
        let leftovers = || -> usize {
            std::fs::read_dir(crate::paths::cache_dir())
                .unwrap()
                .filter_map(|e| e.ok())
                .filter(|e| {
                    let n = e.file_name().to_string_lossy().to_string();
                    n.starts_with("extract_") && n.ends_with("_cleanup_tool")
                })
                .count()
        };
        let before = leftovers();
        expand_archive_real_root(&archive, &dir.join("install"), None).unwrap();
        let after = leftovers();
        assert_eq!(before, after, "extract_ temp dirs leaked");
        assert_eq!(std::fs::read(dir.join("install/a.txt")).unwrap(), b"a");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn real_root_under_strips_at_most_100_levels() {
        // 边界：101 层单目录链 → 只剥 100 层（对齐 .NET `for (i = 0; i < 100; i++)`），
        // 于是最内层 L100 被保留下来。
        let dir = tmp("realroot");
        let names: Vec<String> = (0..=100).map(|i| format!("L{i}")).collect();
        let deep = names.iter().fold(dir.clone(), |acc, n| acc.join(n));
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("leaf.txt"), b"leaf").unwrap();

        let root = real_root_under(&dir).unwrap();

        assert_eq!(
            root,
            dir.join(names[..100].join("/")),
            "100 levels must be stripped"
        );
        assert!(
            root.join("L100").join("leaf.txt").is_file(),
            "level 101 must survive"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn real_root_under_stops_when_multiple_entries() {
        let dir = tmp("realroot_multi");
        std::fs::create_dir_all(dir.join("root")).unwrap();
        std::fs::write(dir.join("root/a.txt"), b"a").unwrap();
        std::fs::write(dir.join("top.txt"), b"t").unwrap();
        assert_eq!(real_root_under(&dir).unwrap(), dir);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 手写最小 tar（用于构造 tar/Builder 拒绝写入的恶意条目名：`..`、绝对路径）。
    /// 512 字节头 + 数据 + 两块结束块，字段只填 name/size/typeflag/checksum。
    fn make_tar_raw(path: &Path, entry_name: &str, content: &[u8]) {
        let mut header = [0u8; 512];
        header[..entry_name.len()].copy_from_slice(entry_name.as_bytes());
        header[124..124 + 12].copy_from_slice(format!("{:011o}\0", content.len()).as_bytes());
        header[136] = b'0'; // typeflag = 普通文件
        header[148..156].fill(b' '); // 校验和字段先填空格，求和后回填
        let sum: u32 = header.iter().map(|&b| b as u32).sum();
        header[148..148 + 8].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        let mut file = std::fs::File::create(path).unwrap();
        file.write_all(&header).unwrap();
        file.write_all(content).unwrap();
        let pad = (512 - content.len() % 512) % 512;
        file.write_all(&vec![0u8; pad]).unwrap();
        file.write_all(&[0u8; 1024]).unwrap();
        file.sync_all().unwrap();
    }

    #[test]
    fn rejects_windows_reserved_device_names() {
        // 终审 Minor 11：CON/PRN/AUX/NUL/COM1-9/LPT1-9（可带扩展名）在 Windows 上
        // 会解析到设备而非文件，必须拒绝（大小写不敏感）。
        for raw in ["CON", "con.txt", "dir/NUL", "PRN.exe", "com1", "LPT9.out"] {
            assert_eq!(sanitize_entry_path(raw), None, "{raw} must be rejected");
        }
        // 正常名字不受影响
        assert_eq!(
            sanitize_entry_path("console.txt"),
            Some(PathBuf::from("console.txt"))
        );
    }

    #[test]
    fn unsafe_zip_entry_paths_are_rejected() {
        for (idx, raw) in [
            "../evil.txt",
            "/etc/evil.txt",
            "C:\\evil.txt",
            "..\\..\\evil.txt",
            "..",
        ]
        .iter()
        .enumerate()
        {
            let dir = tmp(&format!("escape_{idx}"));
            let archive = dir.join("evil.zip");
            make_zip(&archive, &[(raw, b"evil")]).unwrap();
            let dest = dir.join("out");
            let err = extract_archive(&archive, &dest, None).unwrap_err();
            assert!(
                err.to_string().contains(*raw),
                "error must name the entry: {err}"
            );
            assert!(!dir.parent().unwrap().join("evil.txt").exists());
            std::fs::remove_dir_all(&dir).ok();
        }
    }

    #[test]
    fn unsafe_tar_entry_paths_are_rejected() {
        for (idx, raw) in ["../evil.txt", "/etc/evil.txt"].iter().enumerate() {
            let dir = tmp(&format!("escape_tar_{idx}"));
            let archive = dir.join("evil.tar");
            make_tar_raw(&archive, raw, b"evil");
            let err = extract_archive(&archive, &dir.join("out"), None).unwrap_err();
            assert!(
                err.to_string().contains(*raw),
                "error must name the entry: {err}"
            );
            std::fs::remove_dir_all(&dir).ok();
        }
    }

    #[test]
    fn sanitize_normalizes_separators_and_rejects_escapes() {
        assert_eq!(
            sanitize_entry_path("dir\\sub\\f.txt"),
            Some(PathBuf::from("dir/sub/f.txt"))
        );
        assert_eq!(
            sanitize_entry_path("a/./b.txt"),
            Some(PathBuf::from("a/b.txt"))
        );
        assert_eq!(
            sanitize_entry_path("a//b.txt"),
            Some(PathBuf::from("a/b.txt"))
        );
        assert_eq!(sanitize_entry_path("../x"), None);
        assert_eq!(sanitize_entry_path("a/../../x"), None);
        assert_eq!(sanitize_entry_path("/abs/x"), None);
        assert_eq!(sanitize_entry_path("\\\\srv\\share\\x"), None);
        assert_eq!(sanitize_entry_path("c:/x"), None);
        assert_eq!(sanitize_entry_path("dir/"), Some(PathBuf::from("dir")));
        assert_eq!(sanitize_entry_path("/"), None);
        assert_eq!(sanitize_entry_path("   "), None);
    }
}
