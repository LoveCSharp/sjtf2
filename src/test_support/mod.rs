//! 测试用假 HTTP/1.1 server：TcpListener + 每连接一线程，`Connection: close`。
//! 只支持测试所需的最小集：方法/头解析、状态码、响应头、Content-Length、Range 请求透传。

#![cfg(test)]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;

pub struct Request {
    pub method: String,
    pub path: String,
    pub headers: HashMap<String, String>,
}

pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

pub struct FakeServer {
    pub base_url: String,
    _handle: Option<thread::JoinHandle<()>>,
}

impl FakeServer {
    /// 启动 server；handler 为每个请求生成响应。返回后 base_url 形如 `http://127.0.0.1:PORT`。
    pub fn spawn<F>(handler: F) -> Self
    where
        F: Fn(&Request) -> Response + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().unwrap();
        let handler = Arc::new(handler);
        let handle = thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let handler = Arc::clone(&handler);
                thread::spawn(move || {
                    let _ = handle_conn(&mut stream, &handler);
                });
            }
        });
        Self {
            base_url: format!("http://{addr}"),
            _handle: Some(handle),
        }
    }

    /// 便捷：GET `{base}/file` 的 URL。
    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        // 守护线程随进程退出；这里无需显式停止。
    }
}

fn handle_conn<F>(stream: &mut TcpStream, handler: &Arc<F>) -> std::io::Result<()>
where
    F: Fn(&Request) -> Response + Send + Sync + 'static,
{
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    // 读到请求头结束
    loop {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    let head = String::from_utf8_lossy(&buf).to_string();
    let mut lines = head.lines();
    let request_line = lines.next().unwrap_or_default();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_string();
    let path = parts.next().unwrap_or("/").to_string();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let req = Request {
        method,
        path,
        headers,
    };
    let resp = handler(&req);

    // HEAD 不返回体（标准行为）
    let body = if req.method.eq_ignore_ascii_case("HEAD") {
        Vec::new()
    } else {
        resp.body.clone()
    };
    let has_len = resp
        .headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("content-length"));
    let mut out = format!("HTTP/1.1 {} {}\r\n", resp.status, status_text(resp.status));
    for (k, v) in &resp.headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    if !has_len {
        out.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    out.push_str("Connection: close\r\n\r\n");
    stream.write_all(out.as_bytes())?;
    if !body.is_empty() {
        stream.write_all(&body)?;
    }
    stream.flush()
}

fn status_text(code: u16) -> &'static str {
    match code {
        200 => "OK",
        206 => "Partial Content",
        405 => "Method Not Allowed",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "OK",
    }
}
