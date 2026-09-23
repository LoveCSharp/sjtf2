//! 内置 HTTP 下载引擎（aria2 移除后唯一引擎）：
//! probe（HEAD 探测大小与 Range 支持）→ 判定分块或单流 → Task 3.4 补分块并发。
//! UA 由调用方传入（main 从 config 读取）；签名最终须匹配 packages::DownloadFn。

use crate::progress::{ProgressRenderer, SpeedWindow, format_progress_line};
use crate::util::cleanup_partial_download;
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

/// 探测结果：总大小（未知则 None）与是否声明支持 Range。
pub struct ProbeResult {
    pub total_size: Option<u64>,
    pub accept_ranges: bool,
}

fn client(ua: &str, timeout: Option<Duration>) -> anyhow::Result<reqwest::blocking::Client> {
    let mut builder = reqwest::blocking::Client::builder().user_agent(ua);
    if let Some(t) = timeout {
        builder = builder.timeout(t);
    }
    Ok(builder.build()?)
}

/// HEAD 探测（对齐 .NET PeekFilename/DownloadChunkedAsync 的探测语义）。
/// 任何失败（网络错误、非 2xx）→ None（调用方回退单流）。
pub fn probe(url: &str, ua: &str) -> Option<ProbeResult> {
    let client = client(ua, Some(Duration::from_secs(15))).ok()?;
    let resp = client.head(url).send().ok()?;
    if !resp.status().is_success() {
        return None;
    }
    // 注意：必须直接读 content-length 头——reqwest 的 content_length() 对 HEAD
    // 返回的是响应体长度（0），不是头里的声明值（实测 reqwest 0.12）。
    let total_size = parse_content_length_header(&resp).filter(|&n| n > 0);
    let accept_ranges = resp
        .headers()
        .get("accept-ranges")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.eq_ignore_ascii_case("bytes"))
        .unwrap_or(false);
    Some(ProbeResult {
        total_size,
        accept_ranges,
    })
}

/// 从响应头解析 Content-Length（HEAD/206 场景都必须用这个，见 probe 注释）。
pub(crate) fn parse_content_length_header(resp: &reqwest::blocking::Response) -> Option<u64> {
    resp.headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
}

/// 单流下载：可选进度条（已知总大小时画百分比，否则画累计量）。
pub fn download_single_stream(
    url: &str,
    dest: &Path,
    label: Option<&str>,
    ua: &str,
    preknown_total: Option<u64>,
) -> anyhow::Result<()> {
    let client = client(ua, None)?;
    let mut resp = client.get(url).send()?;
    let status = resp.status();
    if !status.is_success() {
        anyhow::bail!("http error {status} for {url}");
    }
    let total = preknown_total.or_else(|| resp.content_length());

    let mut file = std::fs::File::create(dest)?;
    match (label, total) {
        (Some(label), Some(total)) => {
            let mut renderer = ProgressRenderer::new();
            let mut window = SpeedWindow::new(2.0);
            let mut downloaded = 0u64;
            let mut last = std::time::Instant::now();
            let mut buf = [0u8; 8192];
            loop {
                let n = resp.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                file.write_all(&buf[..n])?;
                downloaded += n as u64;
                let now = std::time::Instant::now();
                if now.duration_since(last).as_millis() >= 100 || downloaded == total {
                    last = now;
                    let speed = window.sample(downloaded);
                    renderer.write_line(&format_progress_line(
                        label,
                        downloaded,
                        Some(total),
                        speed,
                        None,
                    ));
                }
            }
            renderer.write_line(&format_progress_line(
                label,
                downloaded,
                Some(total),
                window.sample(downloaded),
                None,
            ));
            renderer.end_line();
        }
        (Some(label), None) => {
            let mut renderer = ProgressRenderer::new();
            let mut window = SpeedWindow::new(2.0);
            let mut downloaded = 0u64;
            let mut last = std::time::Instant::now();
            let mut buf = [0u8; 8192];
            loop {
                let n = resp.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                file.write_all(&buf[..n])?;
                downloaded += n as u64;
                let now = std::time::Instant::now();
                if now.duration_since(last).as_millis() >= 100 {
                    last = now;
                    let speed = window.sample(downloaded);
                    renderer
                        .write_line(&format_progress_line(label, downloaded, None, speed, None));
                }
            }
            renderer.end_line();
        }
        (None, _) => {
            let mut buf = [0u8; 8192];
            loop {
                let n = resp.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                file.write_all(&buf[..n])?;
            }
        }
    }
    file.flush()?;
    Ok(())
}

/// 下载失败时由调用方调用：清理半成品目标文件与 parts 目录（Task 3.4 引入 parts）。
pub fn cleanup_on_failure(dest: &Path) {
    cleanup_partial_download(dest);
}

/// 一个分块：文件内偏移 + 长度。
pub struct Chunk {
    pub offset: u64,
    pub len: u64,
}

/// 按连接数均分 total 字节：前 remainder 块各多 1 字节，末块吸收全部剩余。
/// connections <= 1 时整体作为单块。
pub fn plan_chunks(total: u64, connections: i64) -> Vec<Chunk> {
    if total == 0 {
        return Vec::new();
    }
    let conns = connections.max(1) as u64;
    let base = total / conns;
    let remainder = total % conns;
    let mut chunks = Vec::with_capacity(conns as usize);
    let mut offset = 0u64;
    for i in 0..conns {
        let mut len = base + if i < remainder { 1 } else { 0 };
        if i == conns - 1 {
            len = total - offset; // 末块吸收剩余（含 base==0 的所有情形）
        }
        chunks.push(Chunk { offset, len });
        offset += len;
    }
    chunks
}

/// 计算实际并发连接数；返回 None 表示不满足分块前提、调用方应走单流。
/// 规则（对齐 .NET HttpFileDownloader.DownloadChunkedAsync）：
/// - 文件 < min_split*2 → 单流
/// - 初始连接 = min(split, max_conn)
/// - 文件 < min_split*连接数 时收缩为 文件大小/min_split（≥1）
/// - 结果 clamp 1~16；<2 → 单流
pub fn actual_connections(
    file_size: u64,
    max_conn: i64,
    split: i64,
    min_split_mb: i64,
) -> Option<i64> {
    let max_conn = max_conn.clamp(1, 16);
    let split = split.clamp(1, 16);
    let min_chunk_bytes = (min_split_mb.clamp(1, 1024) as u64) * 1024 * 1024;
    if file_size < min_chunk_bytes.saturating_mul(2) {
        return None;
    }
    let mut conns = split.min(max_conn);
    if file_size < min_chunk_bytes * conns as u64 {
        conns = (file_size / min_chunk_bytes).max(1) as i64;
    }
    conns = conns.clamp(1, 16);
    if conns < 2 { None } else { Some(conns) }
}

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

/// 下载编排入口：探测 → 判定分块/单流 → 分块并发 + 合并（清理 parts）。
/// 签名与 packages::DownloadFn 一致（UA 自助读取）。
pub fn download_chunked(
    url: &str,
    dest: &Path,
    label: Option<&str>,
    max_conn: i64,
    split: i64,
    min_split_mb: i64,
) -> anyhow::Result<()> {
    let ua = current_ua();
    // 对齐 .NET Downloader.DownloadFileAsync 的 URL 预告行
    println!("{}: {}", label.unwrap_or("downloading"), url);

    let Some(p) = probe(url, &ua) else {
        return download_single_stream(url, dest, label, &ua, None);
    };
    let Some(size) = p.total_size else {
        return download_single_stream(url, dest, label, &ua, None);
    };
    if !p.accept_ranges {
        return download_single_stream(url, dest, label, &ua, Some(size));
    }
    let Some(conns) = actual_connections(size, max_conn, split, min_split_mb) else {
        return download_single_stream(url, dest, label, &ua, Some(size));
    };
    let chunks = plan_chunks(size, conns);
    let label = label.unwrap_or("downloading");

    // parts 目录：{dest文件名}.parts_{毫秒}
    let parts_dir = dest
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!(
            "{}.parts_{}",
            dest.file_name().unwrap_or_default().to_string_lossy(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        ));
    std::fs::create_dir_all(&parts_dir)?;

    let result = run_and_merge(url, &parts_dir, &chunks, &ua, label, dest);
    match result {
        Ok(()) => {
            let _ = std::fs::remove_dir_all(&parts_dir);
            Ok(())
        }
        Err(e) => {
            cleanup_on_failure(dest);
            let _ = std::fs::remove_dir_all(&parts_dir);
            Err(e)
        }
    }
}

struct Shared {
    downloaded: AtomicU64,
    completed: AtomicUsize,
    failed: AtomicBool,
    error: std::sync::Mutex<Option<anyhow::Error>>,
}

impl Shared {
    fn new() -> Self {
        Self {
            downloaded: AtomicU64::new(0),
            completed: AtomicUsize::new(0),
            failed: AtomicBool::new(false),
            error: std::sync::Mutex::new(None),
        }
    }
}

fn run_and_merge(
    url: &str,
    parts_dir: &Path,
    chunks: &[Chunk],
    ua: &str,
    label: &str,
    dest: &Path,
) -> anyhow::Result<()> {
    let shared = Shared::new();
    let client = client(ua, None)?;
    let total: u64 = chunks.iter().map(|c| c.len).sum();
    let n = chunks.len();

    std::thread::scope(|s| {
        // 进度渲染线程
        s.spawn(|| {
            let mut renderer = ProgressRenderer::new();
            let mut window = SpeedWindow::new(2.0);
            let mut last = std::time::Instant::now();
            loop {
                std::thread::sleep(std::time::Duration::from_millis(100));
                let d = shared.downloaded.load(Ordering::Relaxed);
                let c = shared.completed.load(Ordering::Relaxed);
                let now = std::time::Instant::now();
                if now.duration_since(last).as_millis() >= 100 {
                    last = now;
                    let speed = window.sample(d);
                    renderer.write_line(&format_progress_line(
                        label,
                        d,
                        Some(total),
                        speed,
                        Some((c, n)),
                    ));
                }
                if shared.failed.load(Ordering::Relaxed) || c >= n {
                    break;
                }
            }
            let d = shared.downloaded.load(Ordering::Relaxed);
            let completed = shared.completed.load(Ordering::Relaxed);
            let speed = window.sample(d);
            // 失败时 completed < n：显示真实完成数而非硬编码 n/n
            renderer.write_line(&format_progress_line(
                label,
                d,
                Some(total),
                speed,
                Some((completed, n)),
            ));
            renderer.end_line();
        });

        // 分块下载线程
        for (i, chunk) in chunks.iter().enumerate() {
            let shared = &shared;
            let client = client.clone();
            let parts_dir = parts_dir.to_path_buf();
            s.spawn(move || {
                if shared.failed.load(Ordering::Relaxed) {
                    return;
                }
                let part = parts_dir.join(format!("chunk_{i:04}"));
                match download_chunk_to_file(&client, url, chunk, &part, shared) {
                    Ok(()) => {
                        shared.completed.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(e) => {
                        shared.failed.store(true, Ordering::Relaxed);
                        *shared.error.lock().unwrap() = Some(e);
                    }
                }
            });
        }
    });

    if let Some(e) = shared.error.into_inner().unwrap() {
        return Err(e);
    }

    // 按序合并 parts → dest
    let mut out = std::fs::File::create(dest)?;
    for (i, chunk) in chunks.iter().enumerate() {
        let part = parts_dir.join(format!("chunk_{i:04}"));
        let mut f = std::fs::File::open(&part)
            .map_err(|e| anyhow::anyhow!("missing chunk part {}: {e}", part.display()))?;
        let copied = std::io::copy(&mut f, &mut out)?;
        if copied != chunk.len {
            anyhow::bail!(
                "chunk {} part size mismatch: expected {} bytes, got {copied}",
                i,
                chunk.len
            );
        }
    }
    out.flush()?;
    Ok(())
}

fn download_chunk_to_file(
    client: &reqwest::blocking::Client,
    url: &str,
    chunk: &Chunk,
    part: &Path,
    shared: &Shared,
) -> anyhow::Result<()> {
    let range = format!("bytes={}-{}", chunk.offset, chunk.offset + chunk.len - 1);
    let mut resp = client
        .get(url)
        .header(reqwest::header::RANGE, range)
        .send()?;
    let status = resp.status();
    if !status.is_success() {
        anyhow::bail!("range request failed: http {status}");
    }
    // 服务端返回长度必须与请求一致（读 header，见 Task 3.2 ruling）
    let returned = parse_content_length_header(&resp).unwrap_or(chunk.len);
    if returned != chunk.len {
        anyhow::bail!(
            "chunk at offset {}: expected {} bytes, server returned {returned}",
            chunk.offset,
            chunk.len
        );
    }
    let mut file = std::fs::File::create(part)?;
    let mut buf = [0u8; 65536];
    loop {
        let n = resp.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        shared.downloaded.fetch_add(n as u64, Ordering::Relaxed);
    }
    file.flush()?;
    Ok(())
}

/// UA 自助读取（data/config.toml）。签名无 UA 参数是 packages::DownloadFn 契约决定的。
fn current_ua() -> String {
    let cfg_path = crate::paths::data_dir().join("config.toml");
    crate::config::load_user_agent(&cfg_path)
}

/// 复合 tar 压缩扩展名集合（对齐 .NET InstallHelpers.ExtractExtensionFromFilename）。
const TAR_COMPRESSION_EXTS: &[&str] = &[
    ".gz", ".bz2", ".xz", ".zst", ".lz", ".lzma", ".br", ".z", ".lzo", ".lrz", ".sz", ".lz4",
];

/// 从文件名提取扩展名（含点）；识别 `.tar.*` 复合扩展名。
/// 剥掉 query/fragment；dot 在首位或末尾 → 无扩展名。
pub fn extract_extension_from_filename(filename: &str) -> String {
    let name = filename.split_once('?').map(|(a, _)| a).unwrap_or(filename);
    let name = name.split_once('#').map(|(a, _)| a).unwrap_or(name);
    let Some(dot) = name.rfind('.') else {
        return String::new();
    };
    if dot == 0 || dot >= name.len() - 1 {
        return String::new();
    }
    let ext = &name[dot..];
    let lower = ext.to_ascii_lowercase();
    if TAR_COMPRESSION_EXTS.contains(&lower.as_str()) && dot >= 4 {
        let prefix = &name[dot - 4..dot];
        if prefix.eq_ignore_ascii_case(".tar") {
            return name[dot - 4..].to_string();
        }
    }
    ext.to_string()
}

/// 从 URL 末段提取扩展名。
pub fn extract_extension_from_url(url: &str) -> String {
    let clean = url.split(['?', '#']).next().unwrap_or("");
    let Some(last) = clean.rsplit('/').next() else {
        return String::new();
    };
    if last.is_empty() {
        return String::new();
    }
    extract_extension_from_filename(last)
}

/// RFC 5987 percent 解码（UTF-8 字节序列）。
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(hex) = hex
                && let Ok(b) = u8::from_str_radix(hex, 16)
            {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// 从 Content-Disposition 提取建议文件名：`filename*`（RFC 5987）优先，
/// 其次 `filename`；只返回 basename（拒绝 `..`/绝对路径/子目录）。
pub fn filename_from_content_disposition(value: &str) -> Option<String> {
    let mut plain: Option<String> = None;
    for part in value.split(';') {
        let part = part.trim();
        if let Some(rest) = strip_prefix_ci(part, "filename*=") {
            // charset'lang'percent-value
            let value_part = rest.rsplit("''").next().unwrap_or(rest);
            let decoded = percent_decode(value_part);
            return basename_or_none(&decoded);
        }
        if let Some(rest) = strip_prefix_ci(part, "filename=") {
            plain = Some(rest.trim_matches('"').to_string());
        }
    }
    plain.as_deref().and_then(basename_or_none)
}

fn basename_or_none(name: &str) -> Option<String> {
    // 同时按 / 与 \ 切分（Windows authored CD 可能带反斜杠）
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    if base.is_empty() || base == "." || base == ".." {
        None
    } else {
        Some(base.to_string())
    }
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    // 用 get() 而非切片下标：非字符边界时返回 None 而非 panic
    let head = s.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

/// GET（不读体）探测 Content-Disposition 建议文件名；失败或无 → None。
pub fn peek_filename(url: &str, ua: &str) -> Option<String> {
    let client = client(ua, Some(std::time::Duration::from_secs(15))).ok()?;
    let resp = client.get(url).send().ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let cd = resp
        .headers()
        .get("content-disposition")
        .and_then(|v| v.to_str().ok())?;
    filename_from_content_disposition(cd)
}

/// 解析最终扩展名：建议名优先（无扩展名则回落 URL）；都无 → 空串。
pub fn resolve_extension(suggested: Option<&str>, url: &str) -> String {
    if let Some(name) = suggested {
        let ext = extract_extension_from_filename(name);
        if !ext.is_empty() {
            return ext;
        }
    }
    extract_extension_from_url(url)
}

/// 缓存文件名：`{name}-{os}-{arch}-{version}{ext}`。
pub fn cache_file_name(name: &str, os: &str, arch: &str, version: &str, ext: &str) -> String {
    format!("{name}-{os}-{arch}-{version}{ext}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{FakeServer, Request, Response};

    fn ua() -> String {
        "test-agent/1.0".to_string()
    }

    fn tmp_dest(tag: &str) -> std::path::PathBuf {
        // 每测试独立子目录：parts 目录断言只扫描自己的目录（并行测试防串扰）
        let dir = std::env::temp_dir().join(format!("sjtf_dl_{tag}_{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("file.bin");
        let _ = std::fs::remove_file(&p);
        p
    }

    fn ok_response(body: Vec<u8>, headers: Vec<(String, String)>) -> Response {
        Response {
            status: 200,
            headers,
            body,
        }
    }

    #[test]
    fn probe_reports_size_and_ranges() {
        let srv = FakeServer::spawn(|req: &Request| {
            assert_eq!(req.method, "HEAD");
            ok_response(
                Vec::new(),
                vec![
                    ("Content-Length".into(), "10".into()),
                    ("Accept-Ranges".into(), "bytes".into()),
                ],
            )
        });
        let probe = probe(&srv.url("/f"), &ua()).expect("probe ok");
        assert_eq!(probe.total_size, Some(10));
        assert!(probe.accept_ranges);
    }

    #[test]
    fn probe_none_on_405_head() {
        let srv = FakeServer::spawn(|_req: &Request| Response {
            status: 405,
            headers: vec![],
            body: b"no head".to_vec(),
        });
        assert!(probe(&srv.url("/f"), &ua()).is_none());
    }

    #[test]
    fn single_stream_writes_bytes() {
        let body: Vec<u8> = (0..1000).map(|i| (i % 251) as u8).collect();
        let srv = FakeServer::spawn(move |_req: &Request| {
            ok_response(body.clone(), vec![("Content-Length".into(), "1000".into())])
        });
        let dest = tmp_dest("single");
        download_single_stream(&srv.url("/f"), &dest, None, &ua(), Some(1000)).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap().len(), 1000);
        let _ = std::fs::remove_file(&dest);
    }

    #[test]
    fn plan_chunks_distributes_remainder_front_loaded() {
        let chunks = plan_chunks(13, 4);
        let lens: Vec<u64> = chunks.iter().map(|c| c.len).collect();
        assert_eq!(lens, vec![4, 3, 3, 3]);
        let offs: Vec<u64> = chunks.iter().map(|c| c.offset).collect();
        assert_eq!(offs, vec![0, 4, 7, 10]);
    }

    #[test]
    fn plan_chunks_even_split() {
        let chunks = plan_chunks(100, 4);
        assert_eq!(chunks.iter().map(|c| c.len).sum::<u64>(), 100);
        assert_eq!(chunks.len(), 4);
        assert_eq!(chunks[3].offset, 75);
        assert_eq!(chunks[3].len, 25);
    }

    #[test]
    fn plan_chunks_zero_connections_means_single_chunk() {
        let chunks = plan_chunks(10, 0);
        assert_eq!(chunks.len(), 1);
        assert_eq!((chunks[0].offset, chunks[0].len), (0, 10));
    }

    #[test]
    fn actual_connections_caps_by_split_and_max_conn() {
        assert_eq!(actual_connections(100 * 1024 * 1024, 4, 8, 1), Some(4));
        assert_eq!(actual_connections(100 * 1024 * 1024, 8, 3, 1), Some(3));
    }

    #[test]
    fn actual_connections_none_when_file_too_small() {
        // 小于 min_split*2 字节 → 不分块
        assert_eq!(actual_connections(1024 * 1024 - 1, 8, 8, 1), None);
        // 小于 min_split*连接数 → 收缩；1MB 文件 / 1MB min_split → 1 → 单流
        assert_eq!(actual_connections(1024 * 1024, 8, 8, 1), None);
    }

    #[test]
    fn actual_connections_shrinks_to_fit_min_split() {
        // 10MB 文件、min_split 1MB、请求 8 连接 → 10MB/1MB=10 → cap 8
        assert_eq!(actual_connections(10 * 1024 * 1024, 8, 8, 1), Some(8));
        // 4MB 文件、min_split 1MB、请求 8 连接 → 4
        assert_eq!(actual_connections(4 * 1024 * 1024, 8, 8, 1), Some(4));
    }

    fn fake_range_server(body: Vec<u8>, ranges: bool) -> FakeServer {
        FakeServer::spawn(move |req: &Request| {
            if req.method == "HEAD" {
                let mut headers = vec![("Content-Length".to_string(), body.len().to_string())];
                if ranges {
                    headers.push(("Accept-Ranges".to_string(), "bytes".to_string()));
                }
                return Response {
                    status: 200,
                    headers,
                    body: Vec::new(),
                };
            }
            if let Some(range) = req.headers.get("range") {
                // "bytes=a-b"
                let spec = range.strip_prefix("bytes=").unwrap_or("");
                let (a, b) = spec.split_once('-').unwrap_or(("0", "0"));
                let a: usize = a.parse().unwrap_or(0);
                let b: usize = b.parse().unwrap_or(body.len() - 1);
                let b = b.min(body.len() - 1);
                let slice = body[a..=b].to_vec();
                return Response {
                    status: 206,
                    headers: vec![
                        ("Content-Length".to_string(), slice.len().to_string()),
                        (
                            "Content-Range".to_string(),
                            format!("bytes {a}-{b}/{}", body.len()),
                        ),
                    ],
                    body: slice,
                };
            }
            Response {
                status: 200,
                headers: vec![("Content-Length".to_string(), body.len().to_string())],
                body: body.clone(),
            }
        })
    }

    fn two_mb_body() -> Vec<u8> {
        (0..2 * 1024 * 1024 + 100)
            .map(|i| (i % 251) as u8)
            .collect()
    }

    #[test]
    fn chunked_download_merges_parts_and_cleans_up() {
        let body = two_mb_body();
        let srv = fake_range_server(body.clone(), true);
        let dest = tmp_dest("chunked");
        download_chunked(&srv.url("/big.bin"), &dest, Some("x"), 2, 2, 1).unwrap();

        assert_eq!(std::fs::read(&dest).unwrap(), body);
        // parts 目录已清理
        let parent = dest.parent().unwrap();
        let leftovers: Vec<_> = std::fs::read_dir(parent)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.contains(".parts_"))
            .collect();
        assert!(leftovers.is_empty(), "parts dirs left: {leftovers:?}");
        let _ = std::fs::remove_file(&dest);
    }

    #[test]
    fn chunked_falls_back_when_server_denies_ranges() {
        let body = two_mb_body();
        let srv = fake_range_server(body.clone(), false);
        let dest = tmp_dest("chunked_norange");
        download_chunked(&srv.url("/big.bin"), &dest, None, 2, 2, 1).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), body);
        let _ = std::fs::remove_file(&dest);
    }

    #[test]
    fn chunked_partial_content_length_mismatch_fails_and_cleans() {
        // server 对 Range 请求声明错误的 Content-Length（声明 1000 实际 10）
        let body = two_mb_body();
        let srv = FakeServer::spawn(move |req: &Request| {
            if req.method == "HEAD" {
                return Response {
                    status: 200,
                    headers: vec![
                        ("Content-Length".to_string(), body.len().to_string()),
                        ("Accept-Ranges".to_string(), "bytes".to_string()),
                    ],
                    body: Vec::new(),
                };
            }
            if let Some(range) = req.headers.get("range") {
                let spec = range.strip_prefix("bytes=").unwrap_or("");
                let (a, _b) = spec.split_once('-').unwrap_or(("0", "0"));
                let a: usize = a.parse().unwrap_or(0);
                let slice = body[a..(a + 10).min(body.len())].to_vec();
                return Response {
                    status: 206,
                    // 谎报长度：声明 1000
                    headers: vec![("Content-Length".to_string(), "1000".to_string())],
                    body: slice,
                };
            }
            Response {
                status: 200,
                headers: vec![],
                body: body.clone(),
            }
        });
        let dest = tmp_dest("chunked_badlen");
        let err = download_chunked(&srv.url("/big.bin"), &dest, None, 2, 2, 1).unwrap_err();
        assert!(err.to_string().contains("expected"), "err: {err}");
        assert!(!dest.exists(), "dest must be cleaned on failure");
        let parent = dest.parent().unwrap();
        let leftovers: Vec<_> = std::fs::read_dir(parent)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.contains(".parts_"))
            .collect();
        assert!(leftovers.is_empty(), "parts dirs left: {leftovers:?}");
    }

    #[test]
    fn download_chunked_matches_packages_download_fn_signature() {
        // 编译期契约：main（Task 8.1）将按此类型注入
        let f: crate::packages::DownloadFn = download_chunked;
        let _ = f;
    }

    #[test]
    fn one_chunk_failing_midway_still_cleans_everything() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let body = two_mb_body();
        let calls = AtomicUsize::new(0);
        let srv = FakeServer::spawn(move |req: &Request| {
            if req.method == "HEAD" {
                return Response {
                    status: 200,
                    headers: vec![
                        ("Content-Length".to_string(), body.len().to_string()),
                        ("Accept-Ranges".to_string(), "bytes".to_string()),
                    ],
                    body: Vec::new(),
                };
            }
            if let Some(range) = req.headers.get("range") {
                let n = calls.fetch_add(1, Ordering::SeqCst);
                if n == 1 {
                    // 第二个 Range 请求：连接直接 500
                    return Response {
                        status: 500,
                        headers: vec![],
                        body: b"boom".to_vec(),
                    };
                }
                let spec = range.strip_prefix("bytes=").unwrap_or("");
                let (a, b) = spec.split_once('-').unwrap_or(("0", "0"));
                let a: usize = a.parse().unwrap_or(0);
                let b: usize = b.parse().unwrap_or(body.len() - 1);
                let slice = body[a..=b.min(body.len() - 1)].to_vec();
                return Response {
                    status: 206,
                    headers: vec![("Content-Length".to_string(), slice.len().to_string())],
                    body: slice,
                };
            }
            Response {
                status: 200,
                headers: vec![],
                body: body.clone(),
            }
        });
        let dest = tmp_dest("chunked_partial_fail");
        let err = download_chunked(&srv.url("/big.bin"), &dest, None, 2, 2, 1).unwrap_err();
        assert!(
            err.to_string().contains("range request failed"),
            "err: {err}"
        );
        assert!(!dest.exists());
        let parent = dest.parent().unwrap();
        assert!(
            !std::fs::read_dir(parent)
                .unwrap()
                .filter_map(|e| e.ok())
                .any(|e| e.file_name().to_string_lossy().contains(".parts_")),
            "parts must be cleaned even when one chunk failed"
        );
    }

    #[test]
    fn extension_recognizes_compound_tar() {
        assert_eq!(extract_extension_from_filename("a.tar.gz"), ".tar.gz");
        assert_eq!(extract_extension_from_filename("a.TAR.GZ"), ".TAR.GZ"); // 识别大小写不敏感，返回原始切片（对齐 .NET）
        assert_eq!(extract_extension_from_filename("a.tgz"), ".tgz");
        assert_eq!(extract_extension_from_filename("a.tar.zst"), ".tar.zst");
        assert_eq!(extract_extension_from_filename("a.tar.bz2"), ".tar.bz2");
        assert_eq!(extract_extension_from_filename("a.zip"), ".zip");
        assert_eq!(extract_extension_from_filename("noext"), "");
        assert_eq!(extract_extension_from_filename("trailing."), "");
        assert_eq!(extract_extension_from_filename(".zip"), ""); // dot<=0 → 无扩展名（对齐 .NET）
    }

    #[test]
    fn extension_from_url_strips_query_and_fragment() {
        assert_eq!(extract_extension_from_url("https://x/y/a.zip"), ".zip");
        assert_eq!(
            extract_extension_from_url("https://x/y/a.tar.gz?token=1#frag"),
            ".tar.gz"
        );
        assert_eq!(extract_extension_from_url("https://x/y/"), "");
        assert_eq!(extract_extension_from_url("https://x/y"), "");
    }

    #[test]
    fn content_disposition_filename_star_wins_and_is_decoded() {
        let cd = "attachment; filename=\"fallback.zip\"; filename*=UTF-8''tool%2Darchive%2Ezip";
        assert_eq!(
            filename_from_content_disposition(cd).as_deref(),
            Some("tool-archive.zip")
        );
    }

    #[test]
    fn content_disposition_plain_filename() {
        assert_eq!(
            filename_from_content_disposition("attachment; filename=\"tool.zip\"").as_deref(),
            Some("tool.zip")
        );
        assert_eq!(filename_from_content_disposition("attachment"), None);
        assert_eq!(
            filename_from_content_disposition("attachment; filename=\"\""),
            None
        );
    }

    #[test]
    fn content_disposition_rejects_path_traversal() {
        // Review Focus #2：只取 basename
        assert_eq!(
            filename_from_content_disposition("attachment; filename=\"../../evil.exe\"").as_deref(),
            Some("evil.exe")
        );
        assert_eq!(
            filename_from_content_disposition("attachment; filename=\"/etc/passwd\"").as_deref(),
            Some("passwd")
        );
        assert_eq!(
            filename_from_content_disposition("attachment; filename=\"dir/sub/tool.zip\"")
                .as_deref(),
            Some("tool.zip")
        );
        assert_eq!(
            filename_from_content_disposition("attachment; filename=\"dir\\sub\\tool.zip\"")
                .as_deref(),
            Some("tool.zip")
        );
        assert_eq!(
            filename_from_content_disposition("attachment; filename=\"..\""),
            None
        );
    }

    #[test]
    fn peek_filename_reads_content_disposition_via_get() {
        let srv = FakeServer::spawn(|req: &Request| {
            assert_eq!(req.method, "GET");
            Response {
                status: 200,
                headers: vec![(
                    "Content-Disposition".to_string(),
                    "attachment; filename=\"peeked.zip\"".to_string(),
                )],
                body: b"data".to_vec(),
            }
        });
        assert_eq!(
            peek_filename(&srv.url("/f"), &ua()).as_deref(),
            Some("peeked.zip")
        );
    }

    #[test]
    fn resolve_extension_prefers_suggested_then_url() {
        assert_eq!(
            resolve_extension(Some("a.tar.gz"), "https://x/b.zip"),
            ".tar.gz"
        );
        assert_eq!(resolve_extension(None, "https://x/b.zip"), ".zip");
        assert_eq!(resolve_extension(Some("noext"), "https://x/b.zip"), ".zip"); // 建议名无扩展名 → 回落 URL
        assert_eq!(resolve_extension(None, "https://x/b"), "");
    }

    #[test]
    fn cache_file_name_shape() {
        assert_eq!(
            cache_file_name("fnm", "windows", "x86_64", "v1.2.3", ".zip"),
            "fnm-windows-x86_64-v1.2.3.zip"
        );
        assert_eq!(
            cache_file_name("fnm", "windows", "x86_64", "v1.2.3", ""),
            "fnm-windows-x86_64-v1.2.3"
        );
    }
}
