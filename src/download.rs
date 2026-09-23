//! 内置 HTTP 下载引擎（aria2 移除后唯一引擎）：
//! probe（HEAD 探测大小与 Range 支持）→ 判定分块或单流 → Task 3.4 补分块并发。
//! UA 由调用方传入（main 从 config 读取）；签名最终须匹配 packages::DownloadFn。

use crate::progress::{format_progress_line, ProgressRenderer, SpeedWindow};
use crate::util::{cleanup_partial_download, format_size};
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
    Some(ProbeResult { total_size, accept_ranges })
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
                    renderer.write_line(&format_progress_line(label, downloaded, Some(total), speed, None));
                }
            }
            renderer.write_line(&format_progress_line(label, downloaded, Some(total), window.sample(downloaded), None));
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
                    renderer.write_line(&format_progress_line(label, downloaded, None, speed, None));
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

/// 供测试引用的重导出（保持格式统一）。
#[allow(dead_code)]
pub(crate) fn _fmt(b: u64) -> String {
    format_size(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{FakeServer, Request, Response};

    fn ua() -> String {
        "test-agent/1.0".to_string()
    }

    fn tmp_dest(tag: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("sjtf_dl_{tag}_{}.bin", std::process::id()));
        let _ = std::fs::remove_file(&p);
        p
    }

    fn ok_response(body: Vec<u8>, headers: Vec<(String, String)>) -> Response {
        Response { status: 200, headers, body }
    }

    #[test]
    fn probe_reports_size_and_ranges() {
        let srv = FakeServer::spawn(|req: &Request| {
            assert_eq!(req.method, "HEAD");
            ok_response(Vec::new(), vec![("Content-Length".into(), "10".into()), ("Accept-Ranges".into(), "bytes".into())])
        });
        let probe = probe(&srv.url("/f"), &ua()).expect("probe ok");
        assert_eq!(probe.total_size, Some(10));
        assert!(probe.accept_ranges);
    }

    #[test]
    fn probe_none_on_405_head() {
        let srv = FakeServer::spawn(|_req: &Request| Response { status: 405, headers: vec![], body: b"no head".to_vec() });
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
}
