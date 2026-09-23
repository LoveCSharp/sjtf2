# Design

## Context

从零构建（`src/main.rs` 目前只有 hello world）。行为参照 `E:\projects\sjtf\sjtf.cli`（约 3400 行 C#，见 proposal.md — Why）。本文只记录"如何实现"级决策；行为契约以 specs/ 五个能力文件为准。

两个已定用户决策：**全同步 IO**、**Rhai map 直传脚本边界**、**解压格式全集**。

## Goals / Non-Goals

**Goals:**
- 行为对齐原 .NET 版（specs/ 各文件的可观察行为），单文件原生二进制，无外部运行时依赖。
- 下载引擎唯一化：内置分块下载器成为唯一路径，aria2 代码路径整体不存在。
- Rhai 宿主可用、可发现、错误信息可读；内置 fetch 源与 9 个钩子脚本完整迁移为 `.rhai`。

**Non-Goals:**
- 不改 `E:\projects\sjtf` 旧项目、不保留 .js 兼容层（BREAKING，见 proposal）。
- 不做 GUI/TUI、不做增量续传（part 复用）、不做并行安装多包（与原版一致逐包串行）。
- 不引入 tokio/async 运行时。

## Decisions

### D1：全同步 IO（`reqwest::blocking` + `std::thread::scope`）

Rhai 无 async/await，`http_get` 注册函数本质是阻塞调用；若整体用 tokio，host 函数内部仍需 `block_on` 包一层，反而更丑。全同步的额外好处：main 与所有模块都是普通函数，`Program.cs` 里 6 个 `async Task` 钩子执行器、`InstallOneAsync` 等流水线全部变成直白顺序代码。下载并发用 `std::thread::scope`（Rust 1.63+）起 N 个线程，各持一个 cloned `reqwest::blocking::Client`，写各自 part 文件；进度用 `AtomicU64` + 一个渲染循环线程（100ms 节流，与 .NET `ChunkProgress` 相同节奏）。

*备选*：tokio 全家桶 —— 否决（上述理由）。

### D2：Rhai host 与脚本边界

- **Engine**：每次执行脚本新建 `rhai::Engine`（脚本短小、进程短命，缓存无意义）。设置 `max_operations` / `max_call_levels` 上限防死循环挂起（specs/rhai-scripting 资源上限要求）。
- **数据注入**：用 `rhai::Scope` 注入变量（而非 `engine.set_value` 全局）：`pkg`/`config` 为 `serde_json::Value → Rhai Dynamic map` 递归转换的结果；`os`/`arch`/`install_*` 为字符串。
- **fetch() 返回**：Rhai map，Rust 侧按契约读键（缺失 `version`/`url`/`type` 报错，其余默认值）。
- **JSON 桥**：自写 `json_parse`/`json_stringify`（serde_json ↔ Rhai map/array/string/int/float/bool/unit，约 60 行），不引第三方 rhai-json（减少供应链面；GitHub API 响应解析是硬需求但结构简单）。
- **FS 函数语义**：`create_directory`/`remove_file`/`remove_directory`/`write_file` 失败 `throw`（Rhai 原生异常可 `try/catch`），取代 .NET 的"null-or-error-string"约定；钩子脚本用 `try/catch` 表达同样的降级逻辑。
- **错误呈现**：`rhai::EvalAltResult` 的 Display 已包含错误类型与行号，直接透出并带 `[label]` 上下文。
- **版本锁定**：`rhai = "=1.26.1"`（2026-09-10 发布，MSRV 1.66，1180 万下载/418 万月下载，生态健康）。精确次版本防 1.27 的 API 漂移直接打破构建。
- **官方 book 已确认的语言学事实**（2026-09-23 核对，替代原 spike 猜测）：字符串函数位于 `MoreStringPackage`（仅 raw Engine 排除，`Engine::new()` 默认含）——`starts_with`/`ends_with`/`contains`/`index_of`/`sub_string`/`split(delim)`/`replace`/`trim`/`to_upper`/`to_lower`/`truncate`/`crop`/`pad`/`append`；字符串还支持 `"子串" in str` 操作符判断包含；`try`/`catch`/`throw` 原生支持（D2 FS 函数 throw 语义成立的依据）；map 属性访问 `pkg.repo`、索引 `m["k"]`、`#{...}` 字面量、`for x in arr` 均支持。注意：JS 的 `includes(s)` 在 rhai **无对应**，子串判断一律用 `contains(s)`。
- **否决 `Engine::parse_json` 注入**：它是 Rust 侧方法而非脚本函数；只接受顶层为对象的 JSON（数组/字面量直接类型错误）；官方明言是 "cheap alternative to true JSON parsing"（内部把 JSON 当脚本解析）。pkg/config 注入与脚本侧 `json_parse` 统一走自写 serde_json 转换器——两个方向全覆盖且语义严格。

### D3：`regex_test` 用 fancy-regex

`pkgs.json` 的资产模式 133 处 JS lookahead（含负向 `(?!.*)`），`regex` crate 明确不支持 lookaround，会让绝大多数 github 包匹配失败。`fancy-regex`（回溯引擎，API 与 regex 近似）编译 `(?i)` 前缀实现 JS `"i"` flag 语义。资产名都很短（<100 字符），回溯开销可忽略。宿主函数签名 `regex_test(pattern: String, text: String) -> Bool`，非法模式编译失败时抛异常（脚本作者可见）。

*备选*：`regex` crate + 手工 lookahead 翻译 —— 否决（不可泛化）；预编译 Rust 正则替换 pkgs.json 模式 —— 否决（破坏用户自定义包格式兼容）。

### D4：模块布局（一一对应原 .NET 文件）

```
src/main.rs        入口：首跑检查 → clap 解析 → 命令分发（原 Program.cs）
src/cli.rs          clap derive 结构（命令/别名/参数/--all）
src/config.rs       Config 结构 + toml 反序列化 + 首跑生成 + UA 嵌套读取（原 Config.cs）
src/paths.rs        SjtfRoot/CacheDir/DataDir（std::env::current_exe 解析，原 Paths.cs）
src/arch.rs         os/arch 标识（原 Arch.cs）
src/packages.rs     pkgs 加载/合并/分类/远程更新（原 Packages.cs）
src/installed.rs    installed.json 读写+旧格式迁移（原 Installed.cs）
src/fetch_source.rs 源注册表（扫描 *_fetch_latest.rhai）+ DownloadPlan（原 FetchSource.cs+ScriptFetchSource.cs）
src/script/mod.rs   rhai Engine 构建、Scope 注入、hooked 调用（原 ScriptEngine.cs）
src/script/host.rs  注册函数实现（http/json/regex/fs/log）
src/script/json.rs  serde_json ↔ Rhai 值互转
src/install.rs      install/uninstall/upgrade 三条流水线 + 6 钩子（原 Program.cs 流水线+InstallHelpers.cs 钩子部分）
src/placement.rs    PlaceAsset + installer 执行 + chmod（原 InstallHelpers.cs 落盘部分）
src/download.rs     chunked + single-stream（原 HttpFileDownloader.cs）
src/progress.rs     进度渲染与滑窗测速（原 ConsoleProgress.cs+ChunkProgress.cs+StreamCopy.cs）
src/extract.rs      格式分发解压 + 剥根 + CopyDir（原 ArchiveExtractor.cs）
src/shims.rs        symlink/shell_script/desktop_shortcut + 卸载删除（原 Tools.cs+InstallHelpers.cs shim 部分）
src/model.rs        DownloadPlan 等共享类型
src/util.rs         innermost-error、format_size、清理部分下载（原 Tools.cs/Formatters.cs）
```

错误处理统一 `anyhow::Result`，顶层按"最内层 cause 消息"打印（对齐 .NET `GetInnermostException` 的可读性）。

### D5：数据模型

- `config.toml` → `serde` 派生结构体；**不加** `deny_unknown_fields` —— 历史配置的 `[aria2]`/`aria2_enable` 静默忽略（specs/config-and-data）。
- UA 特殊：`[http.request.header].user_agent` 是嵌套路径，结构体映射不到，改从反序列化出的 `toml::Value` 树手动导航读取（与原版怪癖对齐）。
- `pkgs.json` / `pkgs_custom.json` → `serde_json::Value`（object）；合并为 map 替换；分类集合用 `HashSet<String>` + `eq_ignore_ascii_case`。**顺序**：serde_json 默认 BTreeMap（键有序）→ list 输出与 installed.json 落盘天然有序，无需 preserve_order feature。
- `installed.json` → 自定义反序列化（string | object 双形态，读时统一为对象）+ BTreeMap 保证写出顺序。
- `DownloadPlan` → struct（对应原 record DownloadPlan）。

### D6：下载引擎细节

分块规划算法逐行移植 `HttpFileDownloader.DownloadChunkedAsync`（clamp → min-split 收缩 → 余数分摊 → 末块吸收剩余）。part 文件落 `cache/{dest}.parts_{ms}/chunk_%04d`，并发完成后按序 concat，`finally` 清理。chunk 下载校验返回 Content-Length 与请求长度一致（与原版同语义，不一致即失败）。失败路径清理目标文件 + `.parts_*` 目录（对齐 `Tools.CleanupPartialDownload`）。

UA 与超时：client 级 UA 从 config 读取构造；探测请求 15s 超时（对齐 `PeekFilename`）。

### D7：解压格式分发

按扩展名分派：`.zip` → `zip` crate；`.tar`/`.tar.gz`/`.tgz` → `tar` + `flate2`；`.tar.bz2`/`.tbz2` → `bzip2`；`.tar.xz`/`.txz` → `xz2`；`.tar.zst`/`.tzst` → `zstd`；`.7z` → `sevenz-rust2`（0.23，承接自已停更的 sevenz-rust；fork README 自述 "fork of the original, unmaintained sevenz-rust"）。所有条目写入前做路径规范化校验（拒绝绝对路径与 `..` 逃逸）。剥根逻辑移植 `ExpandArchiveRealRoot`（≤100 层）。进度：解压条目按字节数刷新（与原版一致）。

7z 必须走 `ArchiveReader` 逐条目流式 API（拿到每个 entry 的 name/size 做逃逸校验与进度），**不用** `decompress_file()` 一行式（无条目级控制）。默认 codec 覆盖 LZMA/LZMA2/PPMD/BZIP2/COPY；brotli/deflate/lz4/zstd 为可选 feature，默认不开，真遇到再开。

### D8：Rhai 脚本迁移映射

| Jint (.js) | Rhai (.rhai) |
|---|---|
| `pkgJSON` / `configJSON` 全局字符串 + `JSON.parse` | scope 变量 `pkg` / `config`（map 直取） |
| `await httpGet...` | 同步 `http_get...` |
| `new RegExp(re,"i").test(name)` | `regex_test(re, name)` |
| `JSON.stringify({...})` 返回 | 直接返回 `#{...}` map |
| `createDirectory(p)` 返回错误串 | `create_directory(p)` 抛错 + `try/catch` |
| `digest.indexOf(":")` + `substring(...)` | `digest.split(":")` |
| `x.startsWith(s)` / `x.includes(s)` | `x.starts_with(s)` / `x.contains(s)`（rhai 无 `includes`，子串判断用 `contains`；方法名已按 rhai 1.26.1 官方 book 确认，见 D2） |
| `new Date().toISOString()` | `timestamp()`（tasks 6.1 回归脚本中验证） |
| `installDir + "\\data"` | `install_dir + "\\data"`（Rhai 字符串拼接同 `+`） |

入口函数名保留 camelCase（`beforeInstall` 等）以最小化宿主查找逻辑与文档差异；fetch 源入口仍为 `fetch()`。`logError` → `log_error`，其余同义 snake_case。

### D9：CLI 与输出

`clap` derive；别名全部支持（`visible_alias` 多值）。表格输出手搓：`MinimalHeavyHead` 近似（重字符表头线 + 左对齐列），无颜色（.NET 的 Spectre markup 颜色降级为纯文本，属可观察差异但非契约——specs 未要求颜色）。

### D10：构建与工程

单 bin crate（暂无 lib 目标，模块够小；单测放各模块 `#[cfg(test)]`）。`justfile` 提供 `build`/`test`/`fmt`/`clippy`/三个 target 交叉构建。TLS 固定 `rustls-tls`（native-tls 会让 linux/mac 交叉编译依赖 openssl）。MSRV 跟随 edition 2024 的稳定版即可，文档注明。

关键依赖精确锁定：`rhai = "=1.26.1"`、`sevenz-rust2 = "0.23"`（后者 MSRV 1.93，本地工具链 1.98.1 满足）。精确次版本防 rhai/七z 未来小版本的 API 漂移直接打破构建；升级依赖是显式决策而非 `cargo update` 的副作用。

## Risks / Trade-offs

- **fancy-regex 回溯性能**：病态模式（多层嵌套量词）理论指数级 → 实际输入是 <100 字符资产名、60 个包，命中率与耗时均可测；缓解：`regex_test` 内不设超时但在脚本引擎 operation 上限内有界。（2026-09-23 验证：0.19.2，2026-09-13 发布，2.3 亿总下载/6400 万月下载，生态健康，风险维持原判）
- **sevenz-rust2 停更/分叉风险** → 已决策：采用 sevenz-rust2 0.23（fork README 自述接管自已停更的 sevenz-rust；2026-09-18 仍在发版，125 万下载/75 万月下载，Apache-2.0）。残余风险：MSRV 1.93 要求较新工具链（本地 1.98.1 满足，交叉编译机需 Rust ≥ 1.93）；fork 未来可能再分叉 → 缓解：七z 只是 extract.rs 内的一个 match 分支，替换成本低。
- **Rhai 版本 API 漂移**：字符串等方法名跨大版本有变动史 → 缓解：`=1.26.1` 精确锁定 + tasks 6.1 回归脚本覆盖关键 API（rhai 1.26.1 于 2026-09-10 发布，1180 万下载/418 万月下载，生态健康）。
- **json_parse 数值精度**：JSON 大数转 f64 丢精度 → 实际只解析上游 API 响应（字段全为字符串）与 pkg 数字（split/size 类小整数），风险可接受；脚本作者被引导以字符串消费数字。
- **reqwest::blocking Client 线程安全**：`blocking::Client` 可 clone 且内部共享连接池 → 每 chunk 线程 clone 一份（等价 .NET 每 chunk 共享 HttpClient）。
- **Windows 符号链接权限**：仍需开发者模式/管理员 → 与原版同等约束，文档保留提示。
- **行为降级点**：表格无颜色、Progress 细节差异（如 0% 首行的绘制时机）→ 属可观察但非契约差异，specs 未约束，实现时尽量贴近。
- **测试盲区**：真实下载/安装依赖 GitHub 网络 → 缓解：单测覆盖 chunk 数学/扩展名/合并/剥根/digest 重试；集成测试用本地 `TcpListener` 假 HTTP server（Range/Content-Disposition/坏摘要全注入）。

## Migration Plan

1. 数据与脚本资源：`data/` 三文件从旧项目拷贝；`scripts/fetch/*.js`（2 个）与 `scripts/hooks/*.js`（9 个）改写为 `.rhai`。
2. 代码按 tasks.md 顺序自底向上落地，每完成一群跑 `cargo test`。
3. Golden 验证：对同一份 pkgs.json，在 Windows 上以旧 .NET 版和 Rust 版分别跑 `packages list` / `list` / `install fnm`（可及网络时），比对输出与 installed.json。
4. 回滚策略：无用户数据迁移（installed.json 格式双向兼容——Rust 版读旧格式、写新格式，旧版同样能读），回滚即停用 Rust 二进制；脚本 `.rhai` 与 `.js` 可并存两套目录。

## Open Questions

- 集成测试的假 HTTP server 用裸 `TcpListener` 还是轻量测试依赖 —— 实现期自定，纯实现细节。

（Rhai 方法名清单已于 2026-09-23 按官方 book 确认并合入 D2；sevenz 方案已决策为 sevenz-rust2 0.23，见 D7 与 Risks。）
