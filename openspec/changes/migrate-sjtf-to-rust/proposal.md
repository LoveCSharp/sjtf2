# Proposal

## Why

`sjtf`（e:\projects\sjtf）是一个基于 .NET 10 的便携式 CLI 包管理器，功能完整但依赖外部 aria2 二进制和内嵌 Jint JavaScript 引擎。本次将其整体迁移到 Rust（sjtf2），获得单文件原生二进制、零外部运行时依赖；同时按需求去掉 aria2（下载引擎由内置多线程分块下载器独立承担），并把脚本引擎从 Jint 换成 Rhai（fetch 源脚本与六种钩子脚本全部重写为 `.rhai`）。

## What Changes

### 基线（行为对齐原 .NET 版）

- 命令面：`packages list|update`（别名 `pkgs`）、`list`（`ls`）、`install`（`i`）、`uninstall`（`u`/`rm`/`remove`）、`upgrade`（`up`，`--all`）、`favorites`（`favors`）、`--version`；退出码与逐包错误隔离语义。
- 配置与数据：`config.toml` 首跑生成后打印提示并 **exit 1**；`pkgs.json` ⊕ `pkgs_custom.json` 内存合并（同名整包覆盖、大小写不敏感、`*co`/`*c` 展示后缀）；`installed.json` 旧格式 `{name:"version"}` 读时迁移；`favorites.json` 同步（装/升收藏 + 卸载非收藏）。
- 安装流水线：fetch 源解析 `DownloadPlan` → skip-if-uptodate（含 type 刷新）→ 下载+摘要校验（失败重下一次）→ `before_install` 钩子 → 落盘 → 权限 → shim → `after_install` 钩子 → 记录。
- 解压：zip / tar.gz / tar.bz2 / tar.xz / tar.zst / 7z 全集；剥掉多余单层根目录（最多 100 层）。
- Shim：`symlink` / `shell_script`（UTF-8 无 BOM、占位符替换）/ `desktop_shortcut`（仅 Windows，经 `powershell.exe` + WScript.Shell 生成 `.lnk`）；unix `file_mode_0755`。
- 卸载：type 严格取自 `installed.json`（缺失报错引导重装）；installer 走卸载程序，portable 递归删除；先删 shim 再删目录；六个钩子语义不变（仅在对应时机、版本真变化时触发）。

### BREAKING：去掉 aria2

- 删除 aria2 集成全部代码（定位/下载/执行 aria2c、`[aria2]` 段、`aria2_enable`）。
- **BREAKING**：生成的默认 `config.toml` 不再包含 `[aria2]` 段与 `aria2_enable` 键；下载引擎唯一为内置多线程分块下载器（HEAD 探测 + `Accept-Ranges` 检查 + Range 并发 + part 合并）。`[download]` 的 `max_connection_per_server` / `split` / `min_split_size` 保留且语义不变。
- 老用户配置中残留的 `[aria2]` / `aria2_enable` 键解析时静默忽略（未知字段默认容忍），无需手动迁移。

### BREAKING：Jint → Rhai

- **BREAKING**：脚本扩展名 `.js` → `.rhai`；fetch 源发现规则改为 `scripts/fetch/*_fetch_latest.rhai`，钩子路径 `scripts/hooks/{name}-{os}-{arch}-{phase}.rhai`。
- **BREAKING**：脚本宿主 API 重建：阻塞的 `http_get` / `http_get_with_headers`（Rhai 无 async/await）；新增 `json_parse` / `json_stringify`（Jint 原生 JSON 需自建）；新增 `regex_test`（fancy-regex 实现以兼容 pkgs.json 中大量 JS lookahead 模式）；host 函数改 snake_case；FS 函数由「返回错误字符串」改为 throw + `try/catch`。
- **BREAKING**：数据边界从 JSON 字符串（`pkgJSON`/`configJSON` + `JSON.parse`）改为 Rhai map（作用域变量 `pkg`/`config`/`os`/`arch`/`install_dir`/`install_root`/`install_full`），`fetch()` 直接返回 map。
- 内置 fetch 源（`github`、`update_code_visualstudio_com`）与全部现有钩子（vscode / atuin / windows-terminal / sd 共 9 个文件）重写为 Rhai 语法。
- 文档（README / SCRIPTS / GITHUB_PKG，中英双语）随脚本 API 变更重写。

### 工程形态

- 单 bin crate（edition 2024），模块一一对应原 .NET 文件；全同步 IO（`reqwest::blocking` + `std::thread::scope`），无 async 运行时。
- 构建：`cargo build --release`；交叉目标 win-x64 / linux-x64 / osx-arm64；TLS 用 rustls 避免各平台原生依赖。
- `data/`（pkgs.json / favorites.json / pkgs_custom.json）与 `scripts/` 目录布局、exe 同级运行期解析规则与原版一致。

## Capabilities

### New Capabilities

- `cli`: 命令面、别名、参数/选项、usage 输出、退出码、逐包错误隔离、packages list/update、favorites 同步。
- `config-and-data`: `config.toml` 加载与首跑生成行为、`[download]` 参数、`install_dir`/`shims` 目录、`data/` 布局；`pkgs.json` ⊕ `pkgs_custom.json` 合并与 `*co`/`*c` 分类；`installed.json` 读写与旧格式迁移。
- `download-and-verify`: 内置分块下载（HEAD 探测、Accept-Ranges 判定、分块计算与并发、part 合并、清理）、扩展名推断（Content-Disposition/URL/复合 tar）、缓存命名、摘要校验与重试。
- `extraction-and-placement`: 解压全集格式、剥单层根目录、三类包落盘（portable-compressed-archive / portable-executable / installer）、installer/uninstaller 执行与占位符替换、`file_mode_0755`。
- `rhai-scripting`: Rhai 引擎宿主、fetch 源自动发现与 `DownloadPlan` 解析、六种钩子的时机与作用域、host 函数集（http/json/regex/fs/log）、错误语义。
- `shims`: symlink / shell_script / desktop_shortcut 三类 shim 的创建与卸载期删除、可执行位设置。

### Modified Capabilities

（无。`openspec/specs/` 当前为空，全部能力为新建。）

## Impact

- **代码**：从零实现 src/ 全部模块（约 20 个文件，~3000 行 Rust）；原 `E:\projects\sjtf\sjtf.cli` 的 .NET 源码不修改、不复用，仅作为行为参照。
- **脚本资源**：`scripts/fetch/*.js`（2 个）与 `scripts/hooks/*.js`（9 个）重写为 `.rhai`；数据文件原样拷贝。
- **文档**：README.md/en、SCRIPTS.md/en、GITHUB_PKG.md/en 中所有 `.js`、`aria2_enable`、`[aria2]`、`Jint` 相关内容更新；Windows 符号链接权限提示保留。
- **用户影响（BREAKING）**：自定义 `.js` 脚本必须迁移到 `.rhai`；`[aria2]` 配置与 `aria2_enable` 失效（容忍解析）；下载引擎行为唯一化（原先 aria2 可用时的 `--max-connection-per-server` 等参数映射到内置分块下载）。
- **新增依赖**：clap、rhai（锁 `=1.26.1`）、fancy-regex、reqwest(blocking, rustls-tls)、serde/serde_json/toml、sha2/sha1/md5、zip/tar/flate2/bzip2/xz2/zstd、sevenz-rust2 0.23（fork 接管自已停更的 sevenz-rust，MSRV 1.93）。
