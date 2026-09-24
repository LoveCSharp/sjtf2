# download-and-verify Specification

## Purpose

定义内置多线程分块下载器的行为（HEAD 探测、分块规划、并发下载、合并与清理）与下载后的摘要校验流程；这是系统唯一的下载引擎，不使用任何外部下载二进制。

## Requirements

### Requirement: 下载引擎唯一为内置分块下载器

系统 SHALL NOT 调用或下载任何外部下载工具（如 aria2c）。所有下载（包资产、pkgs.json 更新、探测请求）SHALL 由内置 HTTP 客户端完成，请求 SHALL 携带配置的 User-Agent。行为对用户可见的控制参数为 `[download]` 下的 `max_connection_per_server`、`split`、`min_split_size`。

#### Scenario: 环境无 aria2 也能下载
- **WHEN** 在不含任何外部下载二进制的环境中执行 `sjtf install fnm`
- **THEN** 下载正常完成，进度与分块行为仅由内置引擎决定

### Requirement: 服务器能力探测与回退

下载前 SHALL 探测目标 URL（HEAD 或等价的头部请求）。以下情形 SHALL 自动回退为单流下载：探测请求失败、响应非成功状态、无 Content-Length 或大小为 0、未声明支持 Range。

#### Scenario: 服务器不支持 Range
- **WHEN** 目标 URL 的响应头不含 `Accept-Ranges: bytes`
- **THEN** 使用单流下载完成，输出文件完整

### Requirement: 分块规划规则

当文件大小与连接数满足分块条件时，实际并发连接数 SHALL 按以下规则确定：`min(split, max_connection_per_server)`；若文件小于 `min_split_size * 2` 则不分块；若文件小于 `min_split_size * 连接数` 则连接数收缩为 `文件大小 / min_split_size`（至少 1）；结果 clamp 到 1~16。分块 SHALL 按余数向前分摊（前 remainder 块多 1 字节），最后一块吸收全部剩余字节。

#### Scenario: 13 字节分 4 块
- **WHEN** 文件大小 13 字节、实际连接数 4
- **THEN** 各块长度为 4、3、3、3，偏移分别为 0、4、7、10

### Requirement: 缓存命名与扩展名推断

下载文件 SHALL 命名为 `{name}-{os}-{arch}-{version}{ext}` 并存放于 `cache/`。扩展名推断顺序：先通过读取响应头 `Content-Disposition`（优先 RFC 5987 `filename*`）探测建议文件名并取其扩展名；失败或无扩展名时取 URL 最后路径段的扩展名；仍无则为空。推断 SHALL 识别复合 tar 扩展名（`.tar.gz`、`.tar.bz2`、`.tar.xz`、`.tar.zst` 等，大小写不敏感）。

#### Scenario: Content-Disposition 优先
- **WHEN** URL 无扩展名但响应头给出 `attachment; filename="tool-v1.0.tar.gz"`
- **THEN** 缓存文件扩展名为 `.tar.gz`

#### Scenario: 复合扩展名
- **WHEN** URL 为 `https://example.com/tool.tar.gz`
- **THEN** 识别扩展名为 `.tar.gz`（而非 `.gz`）

### Requirement: 摘要校验与重试

`DownloadPlan` 的期望摘要为空或纯空白时 SHALL 打印 `{name}: no verification info (digest is empty), skipping digest verification` 并继续。非空时 SHALL 计算实际摘要（sha256/sha1/sha512/md5，十六进制小写）并忽略大小写比较；不匹配时 SHALL 删除该文件并完整重新下载一次再校验；第二次仍不匹配 SHALL 报错（含期望值与实际值）并清理残留的部分下载产物（目标文件与分块临时目录）。

#### Scenario: 摘要不匹配重下一次
- **WHEN** 首次下载文件摘要与期望不符
- **THEN** 删除文件、提示 re-downloading 并重新下载，重新校验通过则继续安装

#### Scenario: 二次不匹配
- **WHEN** 重新下载后摘要仍不匹配
- **THEN** 命令以错误结束，缓存中不留该文件及其分块临时目录

### Requirement: 下载进度展示

分块下载过程中 SHALL 周期性刷新单行进度：已完成/总字节数、百分比、速度（滑动窗口计算）与 `[已完成/总分块]` 计数；单流下载在有总大小时显示同样进度，无总大小时显示已下载字节与速度。进度输出不得中断同屏其他信息的可读性（结束时换行）。

#### Scenario: 分块进度
- **WHEN** 使用 4 分块下载 100MB 文件
- **THEN** 进度行显示 `[x/4 chunks]` 计数并随下载推进至完成
