//! 控制台进度渲染与滑窗测速。对齐 .NET 版 ConsoleProgress.cs / ChunkProgress.cs：
//! 20 格条、100ms 级刷新、\r 覆盖 + 残尾补齐。

use crate::util::format_size;
use std::collections::VecDeque;
use std::time::Instant;

const BAR_WIDTH: usize = 20;
const BLOCK: &str = "█";

/// 滑窗速度估计：保留 window 秒内的 (时刻, 累计字节) 采样。
pub struct SpeedWindow {
    samples: VecDeque<(Instant, u64)>,
    window: std::time::Duration,
}

impl SpeedWindow {
    pub fn new(window_secs: f64) -> Self {
        Self {
            samples: VecDeque::new(),
            window: std::time::Duration::from_secs_f64(window_secs),
        }
    }

    /// 记入一次采样并返回当前估计速度（字节/秒）；不足两个有效采样返回 0。
    pub fn sample(&mut self, downloaded: u64) -> f64 {
        let now = Instant::now();
        self.samples.push_back((now, downloaded));
        while let Some(&(t, _)) = self.samples.front() {
            if now.duration_since(t) > self.window {
                self.samples.pop_front();
            } else {
                break;
            }
        }
        if self.samples.len() < 2 {
            return 0.0;
        }
        let (t0, b0) = *self.samples.front().unwrap();
        let (t1, b1) = *self.samples.back().unwrap();
        let dt = t1.duration_since(t0).as_secs_f64();
        if dt <= 0.0 {
            0.0
        } else {
            (b1 - b0) as f64 / dt
        }
    }
}

/// 生成单行进度文本（纯函数，便于测试）。
pub fn format_progress_line(
    label: &str,
    downloaded: u64,
    total: Option<u64>,
    speed_bps: f64,
    chunks: Option<(usize, usize)>,
) -> String {
    let speed = format!("{}/s", format_size(speed_bps as u64));
    match total {
        Some(total) => {
            let percent = if total > 0 {
                (100.0 * downloaded as f64 / total as f64) as usize
            } else {
                0
            };
            let mut filled = if total > 0 {
                BAR_WIDTH * downloaded as usize / total as usize
            } else {
                0
            };
            filled = filled.clamp(0, BAR_WIDTH);
            let bar = format!("{}{}", BLOCK.repeat(filled), " ".repeat(BAR_WIDTH - filled));
            let mut line = format!(
                "{label} [{bar}] {percent:3}% {}/{} ({speed})",
                format_size(downloaded),
                format_size(total),
            );
            if let Some((done, all)) = chunks {
                line.push_str(&format!(" [{done}/{all} chunks]"));
            }
            line
        }
        None => format!(
            "{label} {} downloaded... ({speed})",
            format_size(downloaded)
        ),
    }
}

/// 行覆盖渲染器：记住上一行长度，短行用空格补齐，避免残影。
pub struct ProgressRenderer {
    pub last_len: usize,
}

impl ProgressRenderer {
    pub fn new() -> Self {
        Self { last_len: 0 }
    }

    pub fn write_line(&mut self, text: &str) {
        let pad = self.last_len.saturating_sub(text.chars().count());
        let suffix = " ".repeat(pad);
        print!("\r{text}{suffix}");
        use std::io::Write;
        let _ = std::io::stdout().flush();
        self.last_len = text.chars().count();
    }

    pub fn end_line(&mut self) {
        println!();
        self.last_len = 0;
    }
}

impl Default for ProgressRenderer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_line_known_total() {
        let line = format_progress_line("fnm: downloading", 512, Some(1024), 1024.0, None);
        // {percent:3} 右对齐宽度 3（.NET 的 {percent,3} 语义）→ " 50%"
        assert_eq!(
            line,
            "fnm: downloading [██████████          ]  50% 512 B/1.0 KB (1.0 KB/s)"
        );
    }

    #[test]
    fn progress_line_clamps_fill() {
        let line = format_progress_line("x", 10, Some(1), 0.0, None);
        assert!(
            line.contains("[████████████████████]"),
            "bar must clamp: {line}"
        );
        // percent 不 clamp（.NET 同语义：raw percent 右对齐），10/1 → 1000%
        assert!(line.contains("1000%"), "got: {line}");
    }

    #[test]
    fn progress_line_unknown_total() {
        let line = format_progress_line("x", 2048, None, 512.0, None);
        assert_eq!(line, "x 2.0 KB downloaded... (512 B/s)");
    }

    #[test]
    fn progress_line_with_chunks() {
        let line = format_progress_line("x", 4096, Some(8192), 0.0, Some((2, 4)));
        assert!(line.ends_with(" [2/4 chunks]"), "got: {line}");
        assert!(line.contains("50%"));
    }

    #[test]
    fn speed_window_needs_two_samples() {
        let mut w = SpeedWindow::new(2.0);
        assert_eq!(w.sample(0), 0.0); // 仅一个采样 → 0
        let s = w.sample(100); // 两个采样（间隔极小）→ 有限值（实测为大数或 0，不为 NaN）
        assert!(s.is_finite(), "speed must be finite, got {s}");
    }

    #[test]
    fn speed_window_computes_rate() {
        let mut w = SpeedWindow::new(60.0);
        w.sample(0);
        std::thread::sleep(std::time::Duration::from_millis(120));
        let speed = w.sample(120);
        assert!(
            speed > 500.0 && speed < 2000.0,
            "speed out of range: {speed}"
        );
    }

    #[test]
    fn renderer_pads_previous_line() {
        let mut r = ProgressRenderer::new();
        // 只验证内部状态推进与复位，不捕获 stdout
        r.write_line("0123456789");
        r.write_line("short");
        r.end_line();
        assert_eq!(r.last_len, 0);
    }
}
