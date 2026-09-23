# sjtf - 命令行骨架工具

[English](README.en.md) | [中文](README.md)

![Rust](https://img.shields.io/badge/Rust-1.93%2B-orange)
![Version](https://img.shields.io/badge/version-0.1.0-blue)
![License: MIT](https://img.shields.io/badge/License-MIT-green)

一个便携式 CLI 包管理器，用于从 GitHub 和其他源下载、校验和管理命令行工具。

## 功能特性

- 🚀 一键安装/卸载/升级命令行工具
- 🔌 基于 [Rhai](https://rhai.rs/) 的可扩展获取源（内置脚本引擎，支持 try/catch 与资源上限）
- ✅ SHA-256/SHA-1/SHA-512/MD5 摘要校验
- 🔗 自动创建 shim（符号链接 / shell 脚本）
- 🌐 跨平台：Windows、Linux、macOS
- 🪝 安装/升级前后、卸载前后共六种 Rhai 钩子
- ⬇️ 内置多线程分块下载（唯一下载引擎，无需 aria2 等外部工具）
- 📦 Rust 单文件原生二进制，零外部运行时依赖

## 快速开始

```bash
sjtf packages list    # 列出可用包
sjtf packages update  # 从远程更新 pkgs.json
sjtf list             # 列出已安装包
sjtf install fnm uv   # 安装包
sjtf uninstall fnm    # 卸载包
sjtf upgrade --all    # 升级所有已安装包
sjtf favorites        # 同步 favorites.json
sjtf --version        # 显示版本号
```

> Rust 版可执行文件名为 `sjtf2`（发布时可重命名为 `sjtf`）；以上命令以 `sjtf` 示意。

## 命令

| 命令 | 别名 | 参数 | 说明 |
|---------|---------|-----------|-------------|
| `packages list` | `pkgs list`、`pkgs ls` | — | 列出 `pkgs.json` 中定义的所有包 |
| `packages update` | `pkgs update`、`pkgs up` | — | 从远程下载最新的 `pkgs.json` |
| `list` | `ls` | — | 列出已安装的包 |
| `install` | `i` | `<name...>` | 安装一个或多个包 |
| `uninstall` | `u`、`rm`、`remove` | `<name...>` | 卸载一个或多个包 |
| `upgrade` | `up` | `[<name...>] \| --all` | 升级已安装的包到最新版本 |
| `favorites` | `favors` | — | 根据 `favorites.json` 同步已安装的包 |
| `--version` | | — | 显示版本信息 |

## 配置文件

`config.toml`、`pkgs.json`、`favorites.json`、`installed.json` 以及可选的 `pkgs_custom.json` 都位于可执行文件同级目录的 `data/` 子目录下：

- `config.toml`、`installed.json`：运行时由程序自动生成到 `data/`
- `pkgs.json`、`favorites.json`：随仓库提供于 `data/`，发布时与可执行文件同目录分发
- `pkgs_custom.json`：可选，随仓库提供于 `data/`。加载时对 `pkgs.json` 进行覆盖（见「包定义」一节）。

> **注意（Windows）：** 创建符号链接需要管理员权限或启用开发人员模式。否则 symlink 创建会失败。

### `config.toml`

主配置文件。首次运行时会自动生成，包含默认值。

**首次运行行为：** 当 `data/config.toml` 尚未存在时，sjtf 会生成默认值文件后立即**中止当前命令**，并提示用户在再次运行 sjtf 之前检查并调整配置（如 `install_dir`）。这样可以保证用户在安装/获取/shim 等任何操作使用默认值前，主动确认安装路径等关键设置。

```toml
[general]
install_dir = "D:\\sjtf_pkgs"     # 所有安装的根目录

[pkgs]
remote_url = "https://cdn.jsdelivr.net/gh/LoveCSharp/sjtf@main/pkgs.json"  # `sjtf packages update` 使用的远程 pkgs.json URL

[download]
max_connection_per_server = 10     # 内置分块下载：每服务器最大连接数（1 ~ 16）
split = 10                         # 内置分块下载：分块数（1 ~ 16）
min_split_size = 1                 # 内置分块下载：最小分块大小，单位 MB（1 ~ 1024）

[github]
token_classic = "put your classic token here"  # GitHub 个人访问令牌（可选，需 ghp_ 前缀）
proxy = "https://gh-proxy.com"                 # GitHub 代理（可选）

[http.request.header]
user_agent = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/151.0.0.0 Safari/537.36 Edg/151.0.0.0"
```

> **迁移提示：** 已无 aria2 相关配置。旧 `config.toml` 中残留的 `[aria2]` 段与 `aria2_enable` 键会被静默忽略，无需手动删除。

### `pkgs.json`

包定义文件。使用 `sjtf packages update` 可从 `config.toml` 配置的远程 URL 下载最新版本。

```json
{
  "fnm": {
    "description": "Fast and simple Node.js version manager",
    "repo": "Schniz/fnm",
    "fetch_asset": {
      "arch": {
        "windows": {
          "x86_64": {
            "file": "^(?=.*windows)(?=.*x86_64).*\\.zip$",
            "type": "portable-compressed-archive"
          }
        }
      }
    },
    "pkg_install_relative_dir": "langs/fnm",
    "shim": {
      "windows": {
        "symlink": {
          "fnm.exe": "fnm.exe"
        }
      }
    },
    "fetch_source": "github"
  }
}
```

#### `pkgs_custom.json`（可选覆盖层）

你可以创建 `data/pkgs_custom.json` 来添加或覆盖包定义，而无需修改 `pkgs.json`。加载时，`Packages.Load()` 会在内存中合并两个文件：

- 若 `pkgs_custom.json` 缺失，则只使用 `pkgs.json`。
- 同名包会被 `pkgs_custom.json` 中的条目**完全替换**（不做字段级深合并，整个包对象被覆盖）。
- 合并完全在内存中完成，`pkgs_custom.json` 永远不会被修改。
- `sjtf packages update` 只刷新 `pkgs.json`，自定义内容会保留。

同名匹配按大小写不敏感（`Packages.Load()` 使用 `OrdinalIgnoreCase`）。

在 `packages list` 与 `list` 的输出中，来自 `pkgs_custom.json` 的包名追加后缀以区分新增与覆盖：

- `name*co` — 包名同时存在于 `pkgs.json` 与 `pkgs_custom.json`，custom 项完整替换 base。
- `name*c` — 包名**仅**存在于 `pkgs_custom.json`（纯新增）。

示例 —— 覆盖 vscode 的 description：

```json
{
  "vscode": {
    "description": "我的定制版 VS Code",
    "repo": "microsoft/vscode",
    "fetch_asset": {
      "arch": {
        "windows": { "x86_64": { "file": "^(?=.*windows)(?=.*x64).*.zip$", "type": "portable-compressed-archive" } }
      }
    },
    "pkg_install_relative_dir": "editor/vscode",
    "shim": { "windows": { "shell_script": { "code.cmd": "@\"{PKG_INSTALL_DIR}\\bin\\code.cmd\" %*" } } },
    "fetch_source": "github"
  }
}
```

#### shim 配置

`shim` 按操作系统分层，仅在当前操作系统匹配时生效。

- `symlink`：键值对对象。**键** 为 `shims/` 下的符号链接文件名（支持子目录，如 `"tools/fnm.exe"`），**值** 为包安装目录内的相对目标路径。
- `shell_script`：键值对对象。为每个键创建同名文件，内容为对应的值。支持 `{PKG_INSTALL_DIR}` 和 `{INSTALL_DIR}` 占位符。文件以 UTF-8 无 BOM 写入。
- `desktop_shortcut`：（仅 Windows）键值对对象。每个条目在当前用户的 Desktop 目录下生成 `.lnk`。键 = 快捷方式文件名（不含 `.lnk`）；值 = 对象，含 `target`（相对安装目录的可执行文件路径）、`working_dir`（支持 `{PKG_INSTALL_DIR}` / `{INSTALL_DIR}` 占位符）、`arguments`（启动参数）、`icon`（相对安装目录的图片路径，可选 `,索引` 表示 exe 内的图标索引）。安装/升级时创建，卸载时删除。

```json
"shim": {
  "windows": {
    "symlink": {
      "fnm.exe": "fnm.exe"
    },
    "shell_script": {
      "fnm.cmd": "@\"{PKG_INSTALL_DIR}\\fnm.exe\" %*",
      "fnm.ps1": "& \"{PKG_INSTALL_DIR}\\fnm.exe\" @args"
    },
    "desktop_shortcut": {
      "Windows Terminal": {
        "target": "WindowsTerminal.exe",
        "working_dir": "{PKG_INSTALL_DIR}",
        "arguments": "",
        "icon": "WindowsTerminal.exe,0"
      }
    }
  }
}
```

嵌套 key 示例（`tools/fnm.exe` 会自动创建 `shims/tools/` 子目录）：

```json
"shim": {
  "windows": {
    "symlink": {
      "tools/fnm.exe": "fnm.exe"
    }
  }
}
```

#### 包类型

| 类型 | 说明 |
|------|------|
| `portable-compressed-archive` | ZIP/TAR.GZ/7Z 压缩包，自动解压到安装目录 |
| `portable-executable` | 独立可执行文件，直接复制到安装目录 |
| `installer` | 安装程序，执行 `install_params` 指定的参数 |

每个 `arch.{os}.{arch}` 条目是一个对象，包含 `file`（资产 URL 或正则）和 `type`，以及 `installer` 的可选字段：

| 字段 | 说明 |
|------|------|
| `file` | 资产 URL（静态端点）或用于匹配 release 资产名的 JavaScript 正则 |
| `type` | 上表中的包类型之一 |
| `install_program` | 安装程序可执行文件。支持占位符 `{DOWNLOADED_CACHE_FILE_FULL_PATH}`（替换为缓存文件绝对路径）；其他值按原值使用（仅 `installer`） |
| `install_params` | 安装程序参数，支持 `{PKG_INSTALL_DIR}` 和 `{INSTALL_DIR}` 占位符（仅 `installer`） |
| `uninstall_program` | 卸载程序文件名（相对于安装目录，仅 `installer`） |
| `uninstall_params` | 卸载程序参数，支持 `{PKG_INSTALL_DIR}` 和 `{INSTALL_DIR}` 占位符（仅 `installer`） |

> **注：** 使用 `update_code_visualstudio_com` fetch 源的包把 `file` 字段替换为 `stable_latest_info_url`，该字段指向 VS Code 的更新元数据 API（返回 JSON，含真实下载 URL、`productVersion` 和 `sha256hash`）。示例见 `data/pkgs.json` 中的 vscode 条目。

#### 包级字段

除了 `fetch_asset.arch.{os}.{arch}` 下的字段外，包对象顶层还支持以下字段：

| 字段 | 说明 |
|---|---|
| `file_mode_0755` | （仅 Linux/macOS）文件路径数组（相对于 `pkg_install_relative_dir`），安装完成后给这些文件设置 `0755` 权限。Windows 上为 no-op。 |

#### 安装前/后、升级前/后、卸载前/后脚本

将 Rhai 钩子放到 `scripts/hooks/{name}-{os}-{arch}-before_install.rhai`（或 `-after_install.rhai` / `-before_upgrade.rhai` / `-after_upgrade.rhai` / `-before_uninstall.rhai` / `-after_uninstall.rhai`）即可自动执行。六种钩子彼此独立——各自仅在对应操作时触发，文件缺失时静默跳过。详见 [SCRIPTS.md](SCRIPTS.md)。

### `installed.json`

自动生成的文件，记录已安装的包及其版本。首次执行安装/卸载/升级/list 等命令时会自动创建，无需手动创建。请勿手动编辑。

### `favorites.json`

`favorites` 命令使用的 JSON 数组，包含包名列表。

完整默认列表见 `data/favorites.json`（33 个条目），以下为片段示例：

```json
[
  "fnm",
  "uv",
  "jq",
  "vscode"
]
```

## 支持的架构

| 操作系统 | 架构 | 值 |
|---|---|---|
| Windows | x64 | `windows` / `x86_64` |
| Windows | ARM64 | `windows` / `aarch64` |
| Linux | x64 | `linux` / `x86_64` |
| macOS | ARM64 | `macos` / `aarch64` |

## 摘要算法

| 算法 | 标识符 |
|---|---|
| SHA-256 | `sha256` |
| SHA-1 | `sha1` |
| SHA-512 | `sha512` |
| MD5 | `md5` |

## 编写 GitHub 源包

详见 [GITHUB_PKG.md](GITHUB_PKG.md)，了解如何编写 `fetch_source: "github"` 的包，包括 `pkgs.json` 字段说明、资产正则匹配、shim 配置以及完整安装流程。关于内置的 VS Code 更新 API 等非 GitHub 源，请参见 [SCRIPTS.md](SCRIPTS.md)。

## 使用 Rhai 脚本扩展

`sjtf` 支持通过 [Rhai](https://rhai.rs/) 脚本自定义获取源和安装/卸载后处理。

- **内置获取源**：`github`、`update_code_visualstudio_com` 由 `scripts/fetch/` 下的脚本提供。新增自定义源：把 `{name}_fetch_latest.rhai` 放入 `scripts/fetch/`，启动时自动发现，无需修改程序。详见 [SCRIPTS.md](SCRIPTS.md)。
- **获取源脚本**：`scripts/fetch/{fetch_source}_fetch_latest.rhai`
- **安装前钩子**：`scripts/hooks/{name}-{os}-{arch}-before_install.rhai`
- **安装后钩子**：`scripts/hooks/{name}-{os}-{arch}-after_install.rhai`
- **升级前钩子**：`scripts/hooks/{name}-{os}-{arch}-before_upgrade.rhai`
- **升级后钩子**：`scripts/hooks/{name}-{os}-{arch}-after_upgrade.rhai`
- **卸载前钩子**：`scripts/hooks/{name}-{os}-{arch}-before_uninstall.rhai`
- **卸载后钩子**：`scripts/hooks/{name}-{os}-{arch}-after_uninstall.rhai`

详见 [SCRIPTS.md](SCRIPTS.md)。

## 构建

需要 Rust 工具链：edition 2024，MSRV 1.93（`sevenz-rust2` 的要求；本地 1.98.1 验证通过）。

```bash
cargo build --release    # 产物：target/release/sjtf2（Windows 为 sjtf2.exe）
cargo test               # 单元测试与集成测试
cargo fmt --all --check  # 格式检查
cargo clippy --all-targets -- -D warnings  # lint（警告即错误）
```

仓库提供 `justfile`，等价入口：`just build` / `just test` / `just fmt` / `just clippy`。

### 交叉编译

```bash
rustup target add x86_64-pc-windows-msvc x86_64-unknown-linux-gnu aarch64-apple-darwin

cargo build --release --target x86_64-pc-windows-msvc
cargo build --release --target x86_64-unknown-linux-gnu
cargo build --release --target aarch64-apple-darwin
```

TLS 固定 rustls，交叉产物无平台原生动态依赖。

### 运行期目录布局

可执行文件同级目录按需包含：

- `data/`：`pkgs.json`、`favorites.json`、`pkgs_custom.json`（可选）与运行期生成的 `config.toml`、`installed.json`
- `scripts/fetch/*_fetch_latest.rhai`、`scripts/hooks/{name}-{os}-{arch}-{phase}.rhai`：可选，按包实际需要分发
- `cache/`：下载缓存，运行期自动创建

## 许可证

MIT — 详见 [LICENSE](LICENSE) 文件。

> 本项目由 Rust 实现，无外部运行时依赖。主要开源依赖：
>
> - [rhai](https://crates.io/crates/rhai) — 内嵌脚本引擎（版本锁定 1.26.1）
> - [reqwest](https://crates.io/crates/reqwest)（rustls-tls）— HTTP 客户端，内置多线程分块下载
> - [fancy-regex](https://crates.io/crates/fancy-regex) — 兼容 JS lookahead 的正则引擎
> - [clap](https://crates.io/crates/clap) — 命令行解析
> - [sevenz-rust2](https://crates.io/crates/sevenz-rust2) — 7z 解压（MSRV 1.93）
