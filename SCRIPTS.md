# sjtf 脚本编写指南

[English](SCRIPTS.en.md) | [中文](SCRIPTS.md)

`sjtf` 支持一种获取源脚本加上六种钩子脚本（前/后 × 安装/升级/卸载）。脚本由内嵌的 [Rhai](https://rhai.rs/) 引擎执行（版本锁定 1.26.1）。Rhai 没有 async/await：所有宿主函数都是阻塞调用。宿主与脚本之间的数据以 map 与字符串直接传递，不再经过 JSON 字符串边界。

## 脚本类型概览

| 类型 | 路径 | 触发时机 | 作用 |
|---|---|---|---|
| 获取源脚本 | `scripts/fetch/{fetch_source}_fetch_latest.rhai` | 安装或升级时 | 从指定源解析最新版本、下载 URL 和摘要 |
| 安装前钩子 | `scripts/hooks/{name}-{os}-{arch}-before_install.rhai` | 安装落盘之前 | 安装前的清理（如终止运行中的进程等） |
| 安装后钩子 | `scripts/hooks/{name}-{os}-{arch}-after_install.rhai` | 安装落盘之后 | 包首次安装完成后执行后续处理 |
| 升级前钩子 | `scripts/hooks/{name}-{os}-{arch}-before_upgrade.rhai` | 升级落盘之前 | 升级前的清理工作 |
| 升级后钩子 | `scripts/hooks/{name}-{os}-{arch}-after_upgrade.rhai` | 升级落盘之后 | 包升级完成后执行后续处理 |
| 卸载前钩子 | `scripts/hooks/{name}-{os}-{arch}-before_uninstall.rhai` | 卸载逻辑之前 | 卸载前的清理工作 |
| 卸载后钩子 | `scripts/hooks/{name}-{os}-{arch}-after_uninstall.rhai` | 仅卸载 | 包卸载完成后执行清理工作 |

钩子采用**自动检测**机制：每次操作前/完成后，`sjtf` 在 `scripts/hooks/` 中查找对应的脚本。六种钩子彼此独立——文件不存在时静默跳过。无需在 `pkgs.json` 中配置任何字段。

## 目录结构

```
scripts/
├── fetch/
│   ├── github_fetch_latest.rhai
│   └── update_code_visualstudio_com_fetch_latest.rhai
└── hooks/
    ├── sd-windows-x86_64-before_install.rhai
    ├── sd-windows-x86_64-after_install.rhai
    ├── sd-windows-x86_64-before_upgrade.rhai
    ├── sd-windows-x86_64-after_upgrade.rhai
    ├── sd-windows-x86_64-before_uninstall.rhai
    ├── sd-windows-x86_64-after_uninstall.rhai
    ├── vscode-windows-x86_64-after_install.rhai
    └── vscode-windows-x86_64-before_upgrade.rhai
```

## 作用域变量

执行脚本前，宿主会注入以下变量（map 与字符串直传，脚本内无需解析 JSON）：

| 名称 | 类型 | 说明 |
|---|---|---|
| `pkg` | map | 当前包定义（`pkgs.json` 条目的映射） |
| `config` | map | `config.toml` 的映射，如 `config.github.token_classic` |
| `os` | string | 当前操作系统（`windows` / `linux` / `macos`） |
| `arch` | string | 当前架构（`x86_64` / `aarch64` / `arm`） |
| `install_root` | string | 全局安装根目录，即 `config.install_dir` |
| `install_full` | string | 该包未来的安装目录绝对路径；fetch 源用它替换 `uninstall_program` 中的 `{PKG_INSTALL_DIR}` |
| `install_dir` | string | 当前安装目录绝对路径（**仅钩子**可用） |

```rhai
let repo  = pkg.repo;                 // map 直取
let token = config.github.token_classic;
let dir   = install_dir + "\\data";   // 仅钩子可用
```

## 宿主函数

以下函数挂载在全局作用域，可直接调用。失败语义：FS 类（`create_directory` / `remove_file` / `remove_directory` / `write_file`）与 HTTP / JSON 类失败均**抛异常**，脚本用 `try/catch` 捕获（旧版"返回错误字符串"的约定已废弃）。

| 名称 | 签名 | 说明 | 失败方式 |
|---|---|---|---|
| `log(msg)` | `(string) => ()` | 带 `[脚本标签]` 前缀打印到 stdout | — |
| `log_error(msg)` | `(string) => ()` | 打印到 stderr | — |
| `http_get(url)` | `(string) => string` | 阻塞 HTTP GET，返回响应体字符串；自动附加 config 配置的 User-Agent | 非 2xx 状态或网络错误抛异常 |
| `http_get_with_headers(url, headers)` | `(string, map) => string` | 同上；`headers` 为 map，键值追加/覆盖默认请求头 | 同上 |
| `json_parse(text)` | `(string) => any` | JSON 字符串 → Rhai 值（map / array / 字符串 / 整数 / 浮点 / 布尔 / null） | 非法 JSON 抛异常（含上下文） |
| `json_stringify(value)` | `(any) => string` | Rhai 值 → JSON 字符串 | — |
| `regex_test(pattern, text)` | `(string, string) => bool` | 大小写不敏感的正则匹配；方言兼容 `pkgs.json` 中的 JS 风格模式（含 lookahead 断言） | — |
| `create_directory(path)` | `(string) => ()` | 递归创建目录 | 失败抛可捕获异常 |
| `remove_file(path)` | `(string) => ()` | 删除文件 | 失败抛可捕获异常 |
| `remove_directory(path)` | `(string) => ()` | 递归删除目录 | 失败抛可捕获异常 |
| `directory_list(path)` | `(string) => map` | 返回 `#{path, items: [{name, is_directory, size}]}`；目录不存在时 `items` 为空数组 | — |
| `file_exists(path)` | `(string) => bool` | 文件是否存在 | — |
| `directory_exists(path)` | `(string) => bool` | 目录是否存在 | — |
| `write_file(path, content)` | `(string, string) => ()` | 以 UTF-8 无 BOM 写入文本文件 | 失败抛可捕获异常 |

> `directory_list` 返回的是 map 而不是 JSON 字符串：`list.items[i].is_directory` 直接可读（键名为 snake_case 的 `is_directory`，旧版 JS 的 `isDirectory` 已改名）。

## Rhai 语言速查（相对 JavaScript 的差异）

| 场景 | Rhai 写法 |
|---|---|
| 取包字段 | `pkg.repo`、`pkg.fetch_asset.arch[os][arch]`（缺键返回 `()`，用 `x == ()` 或 `type_of(x)` 判断） |
| map 字面量 | `#{ version: tag, url: u }` |
| 保留字作键 | `entry["type"]`、`#{ "type": ... }`（`type` 是 Rhai 保留字，不能省略引号） |
| 子串包含 | `s.contains("x")`（**没有** `includes`） |
| 前缀 / 后缀 | `s.starts_with("ghp_")` / `s.ends_with(".zip")` |
| 分割 | `digest.split(":")`（旧版 `indexOf` + `substring` 的替代；返回数组） |
| 查找 / 截取 | `s.index_of("x")`、`s.sub_string(0, 4)` |
| 替换 | `s.replace(old, new)`（**原地修改**，返回 `()`，不要依赖返回值） |
| 遍历数组 | `for asset in assets { ... }` |
| 异常 | `throw "msg"` / `try { ... } catch (err) { ... }` |
| 时间戳 | `timestamp()`（替代 `new Date().toISOString()`） |

## 获取源脚本

### 作用

根据 `pkgs.json` 中 `fetch_source` 字段指定的源，动态获取包的最新版本信息。不同源的 API 格式不同，使用 Rhai 脚本实现可扩展性。

### 脚本位置

```
scripts/
└── fetch/
    └── {fetch_source}_fetch_latest.rhai
```

例如 `fetch_source` 为 `github` 时，脚本路径为 `scripts/fetch/github_fetch_latest.rhai`。

### 必须的返回值

脚本必须定义无参函数 `fetch()` 并**返回一个 map**（不是 JSON 字符串）：

```rhai
fn fetch() {
    // ... 从 pkg / config / http_get / json_parse / regex_test 推导
    return #{
        version: "v1.2.3",                    // （必需）上游版本字符串
        url: "https://...",                   // （必需）下载 URL
        "type": "portable-compressed-archive",// （必需）三类包类型之一（`type` 是保留字，键必须加引号）
        digest: "",                           // （可选，默认 ""）
        digest_algorithm: "sha256",           // （可选，默认 "sha256"）
        install_program: "",                  // （可选，默认 ""）
        install_params: "",                   // （可选，默认 ""）
        uninstall_program: "",                // （可选，默认 ""）
        uninstall_params: ""                  // （可选，默认 ""）
    };
}
```

| 字段 | 必需 | 默认值 | 说明 |
|---|---|---|---|
| `version` | 是 | — | 上游版本字符串，与 `installed.json` 比对 |
| `url` | 是 | — | 流水线要下载的 URL |
| `type` | 是 | — | 包类型，取自 `fetch_asset.arch.{os}.{arch}.type` |
| `digest` | 否 | `""` | 期望的十六进制摘要。为空或纯空白时跳过校验，打印 "no verification info (digest is empty), skipping digest verification" 后继续 |
| `digest_algorithm` | 否 | `"sha256"` | 摘要算法标识（sha256 / sha1 / sha512 / md5） |
| `install_program` | 否 | `""` | 安装程序可执行文件（`{DOWNLOADED_CACHE_FILE_FULL_PATH}` 由程序替换） |
| `install_params` | 否 | `""` | 安装程序参数（支持 `{PKG_INSTALL_DIR}` / `{INSTALL_DIR}`） |
| `uninstall_program` | 否 | `""` | 卸载程序可执行文件；`{PKG_INSTALL_DIR}` **必须由脚本**在返回前用 `install_full` 替换 |
| `uninstall_params` | 否 | `""` | 卸载程序参数 |

### 示例：GitHub Releases

```rhai
// scripts/fetch/github_fetch_latest.rhai
// 作用域变量：pkg（map）、config（map）、os、arch、install_root、install_full
// 宿主函数：http_get / http_get_with_headers（阻塞）、json_parse、regex_test

fn fetch() {
    let repo = pkg.repo;
    if repo == () {
        throw "pkg.repo is required";
    }

    let fetch_asset = pkg.fetch_asset;
    if fetch_asset == () {
        throw "pkg.fetch_asset is required";
    }

    let arch_table = fetch_asset.arch;
    if arch_table == () {
        throw "fetch_asset.arch is required";
    }

    let os_entry = arch_table[os];
    if os_entry == () {
        throw "no fetch_asset entry for os=" + os;
    }

    let asset_entry = os_entry[arch];
    if asset_entry == () {
        throw "no fetch_asset entry for os=" + os + " arch=" + arch;
    }

    let asset_re = asset_entry.file;
    if asset_re == () {
        throw "fetch_asset.arch." + os + "." + arch + ".file must be a string";
    }

    // "type" 是 rhai 保留字，只能用索引访问（map 字面量同理，键要加引号）
    let asset_type = asset_entry["type"];
    if asset_type == () || asset_type == "" {
        throw "fetch_asset.arch." + os + "." + arch + ".type must be a non-empty string";
    }

    let install_program = asset_entry.install_program;
    if install_program == () || install_program == "" {
        install_program = "";
    }

    let install_params = asset_entry.install_params;
    if install_params == () {
        install_params = "";
    }

    let uninstall_program = asset_entry.uninstall_program;
    if uninstall_program == () {
        uninstall_program = "";
    }
    // rhai 的 replace 是原地修改（返回 unit），所以分两步：先替换，再用变量
    if uninstall_program.contains("{PKG_INSTALL_DIR}") {
        uninstall_program.replace("{PKG_INSTALL_DIR}", install_full);
    }

    let uninstall_params = asset_entry.uninstall_params;
    if uninstall_params == () {
        uninstall_params = "";
    }

    let github_config = config.github;
    if github_config == () {
        github_config = #{};
    }
    let token = github_config.token_classic;
    if token == () {
        token = "";
    }
    let proxy = github_config.proxy;
    if proxy == () {
        proxy = "";
    }

    let api_url = "https://api.github.com/repos/" + repo + "/releases/latest";

    let headers = #{};
    if token.starts_with("ghp_") {
        headers.Authorization = "token " + token;
    }

    let body = http_get_with_headers(api_url, headers);
    let release = json_parse(body);
    if release == () {
        throw "GitHub API response is not valid JSON";
    }

    let tag = release.tag_name;
    if tag == () || tag == "" {
        throw "GitHub API response missing tag_name";
    }

    let assets = release.assets;
    if assets == () {
        throw "GitHub API response missing assets array";
    }

    let matched = ();
    for asset in assets {
        let asset_name = asset.name;
        if regex_test(asset_re, asset_name) {
            matched = asset;
            break;
        }
    }
    if matched == () {
        throw "no asset matching " + asset_re;
    }

    let digest = matched.digest;
    if digest == () {
        digest = "";
    }

    // digest 形如 "sha256:abcdef..."：冒号前是算法、之后是值
    let digest_algorithm = "sha256";
    let parts = digest.split(":");
    if parts.len > 1 {
        digest_algorithm = parts[0];
        digest = parts[1];
    }

    let download_url = matched.browser_download_url;
    if proxy != "" {
        download_url = proxy + "/" + download_url;
    }

    #{
        version: tag,
        url: download_url,
        digest: digest,
        digest_algorithm: digest_algorithm,
        "type": asset_type,
        install_program: install_program,
        install_params: install_params,
        uninstall_program: uninstall_program,
        uninstall_params: uninstall_params
    }
}
```

### 示例：VS Code 更新 API

```rhai
// scripts/fetch/update_code_visualstudio_com_fetch_latest.rhai
// "stable_latest_info_url" 指向 VS Code 的更新元数据 API：
// 返回 JSON，含真实下载 URL、productVersion 和 sha256hash。

fn fetch() {
    let fetch_asset = pkg.fetch_asset;
    if fetch_asset == () {
        throw "pkg.fetch_asset is required";
    }

    let arch_table = fetch_asset.arch;
    if arch_table == () {
        throw "fetch_asset.arch is required";
    }

    let os_entry = arch_table[os];
    if os_entry == () {
        throw "no fetch_asset entry for os=" + os;
    }

    let asset_entry = os_entry[arch];
    if asset_entry == () {
        throw "no fetch_asset entry for os=" + os + " arch=" + arch;
    }

    let update_url = asset_entry.stable_latest_info_url;
    if update_url == () {
        throw "fetch_asset.arch." + os + "." + arch + ".stable_latest_info_url must be a string";
    }

    let asset_type = asset_entry["type"];
    if asset_type == () || asset_type == "" {
        throw "fetch_asset.arch." + os + "." + arch + ".type must be a non-empty string";
    }

    let body = http_get(update_url);
    let info = json_parse(body);
    if info == () {
        throw "update API response is not valid JSON";
    }

    let version = info.productVersion;
    if version == () || version == "" {
        throw "update API response missing productVersion";
    }

    let download_url = info.url;
    if download_url == () || download_url == "" {
        throw "update API response missing url";
    }

    let digest = info.sha256hash;
    if digest == () {
        digest = "";
    }

    #{
        version: version,
        url: download_url,
        digest: digest,
        digest_algorithm: "sha256",
        "type": asset_type,
        install_program: "",  // vscode 不需要
        install_params: "",
        uninstall_program: "",
        uninstall_params: ""
    }
}
```

> 每个获取源脚本读取的字段取决于其协议：`github` 源读 `entry.file`（正则）；`update_code_visualstudio_com` 源读 `entry.stable_latest_info_url`（URL）。

### 新增自定义获取源

创建 `scripts/fetch/{name}_fetch_latest.rhai`，把 `pkgs.json` 中包的 `fetch_source` 设为 `{name}`。启动时扫描 `scripts/fetch/` 下所有 `*_fetch_latest.rhai` 自动发现（大小写不敏感），无需修改程序。`fetch_source` 引用不存在的源时报错并列出已发现的源名。

## 安装前钩子

落盘之前立即执行：终止同一组 shim 指向的运行中进程、清理上次安装残留、备份用户数据。每次安装都会触发（含重新安装），与是否存在 `after_install` 无关。

路径：`scripts/hooks/{name}-{os}-{arch}-before_install.rhai`；缺失静默跳过，无需 `pkgs.json` 配置。

```rhai
fn beforeInstall() {
    // ...
}
```

可用变量：`pkg`、`config`、`os`、`arch`、`install_root`、`install_dir`。

## 安装后钩子

包首次安装完成后执行：创建数据目录、生成包装脚本（仅为包装脚本时优先用 `shell_script` shim，它支持占位符且以 UTF-8 无 BOM 写入）。

路径：`scripts/hooks/{name}-{os}-{arch}-after_install.rhai`。

```rhai
fn afterInstall() {
    let dataDir = install_dir + "\\data";
    try {
        create_directory(dataDir);
    } catch (err) {
        log_error("warning: failed to create data directory: " + err + "\n");
    }
}
```

可用变量：`pkg`、`config`、`os`、`arch`、`install_root`、`install_dir`。

## 升级前钩子

升级落盘之前立即执行，**仅**在确实发生版本变更时触发（最新版本等于已安装版本则不运行；首次安装也不触发）。用于停守护进程、保留下一版本不再携带的用户数据等。

路径：`scripts/hooks/{name}-{os}-{arch}-before_upgrade.rhai`。缺失时升级正常进行——不回退到任何其他钩子，也不报错。

```rhai
fn beforeUpgrade() {
    // ...
}
```

可用变量：`pkg`、`config`、`os`、`arch`、`install_root`、`install_dir`。

### 完整示例：vscode before_upgrade

```rhai
// scripts/hooks/vscode-windows-x86_64-before_upgrade.rhai
// 作用域变量：pkg、config、os、arch、install_root、install_dir
// 宿主函数：directory_list（返回 map）、remove_directory / remove_file（失败抛异常）、log / log_error

fn clean_entry(full_path, is_dir) {
    if is_dir {
        try {
            remove_directory(full_path);
            log("vscode before_upgrade: removed dir " + full_path);
        } catch (err) {
            log_error("vscode before_upgrade: failed to remove dir " + full_path + ": " + err + "\n");
        }
    } else {
        try {
            remove_file(full_path);
            log("vscode before_upgrade: removed file " + full_path);
        } catch (err) {
            log_error("vscode before_upgrade: failed to remove file " + full_path + ": " + err + "\n");
        }
    }
}

fn beforeUpgrade() {
    let list = directory_list(install_dir);

    log("vscode before_upgrade: cleaning " + install_dir + " (keeping data/)");

    for item in list.items {
        if item.is_directory && item.name == "data" {
            continue;
        }
        let full_path = install_dir + "\\" + item.name;
        clean_entry(full_path, item.is_directory);
    }
}
```

> 目录不存在时 `directory_list` 的 `items` 为空数组，钩子自然跳过。逐项清理逻辑提取为顶层函数 `clean_entry`：行内的 for/if/try 嵌套接近 Rhai 编译期表达式深度上限（默认 `max_expr_depth = 32`），提取后可显著降低深度。

## 升级后钩子

升级完成后执行，**仅**在确实发生版本变更时触发。用于清理旧版本遗留缓存、迁移配置文件等。

路径：`scripts/hooks/{name}-{os}-{arch}-after_upgrade.rhai`。

```rhai
fn afterUpgrade() {
    let stale = install_dir + "\\cache\\old";
    try {
        remove_directory(stale);
    } catch (err) {
        log_error("warning: failed to remove stale cache: " + err + "\n");
    }
}
```

可用变量：`pkg`、`config`、`os`、`arch`、`install_root`、`install_dir`。

## 卸载前钩子

卸载逻辑（删 shim 与安装目录）之前立即执行。每次卸载都会触发（含重复卸载尝试）。卸载时 `install_dir` 仍指向真实目录（尚未删除），可清理其中的文件。

路径：`scripts/hooks/{name}-{os}-{arch}-before_uninstall.rhai`。

```rhai
fn beforeUninstall() {
    // ...
}
```

可用变量：`pkg`、`config`、`os`、`arch`、`install_root`、`install_dir`。

## 卸载后钩子

卸载完成后执行：清理安装过程中创建的文件（如 shim 包装脚本、残留数据）。

路径：`scripts/hooks/{name}-{os}-{arch}-after_uninstall.rhai`。

```rhai
fn afterUninstall() {
    let wrapper = install_root + "\\shims\\code.cmd";
    try {
        remove_file(wrapper);
    } catch (err) {
        log_error("warning: " + err + "\n");
    }
}
```

可用变量：`pkg`、`config`、`os`、`arch`、`install_root`、`install_dir`。

## 注意事项

1. **路径匹配**：钩子路径必须严格匹配 `{name}-{os}-{arch}-{phase}.rhai`（phase ∈ `before_install` / `after_install` / `before_upgrade` / `after_upgrade` / `before_uninstall` / `after_uninstall`），否则静默跳过。
2. **六种钩子彼此独立、互不回退**：任一操作都不会回退到其他钩子——任一文件缺失时该步骤静默跳过。
3. **错误处理**：宿主函数失败抛异常，脚本用 `try/catch` 表达降级逻辑；钩子中的未捕获异常使该包操作失败（打印错误、继续其余包、退出码 1），已完成的磁盘操作不回滚。
4. **卸载时 `install_dir` 仍可访问**：目录尚未被删除，可用于清理该目录内创建的文件。
5. **shims 目录自动创建**：`install_root/shims` 在程序启动时自动创建，脚本无需手动创建。
6. **入口函数 camelCase**：入口为 `fetch` / `beforeInstall` / `afterInstall` / `beforeUpgrade` / `afterUpgrade` / `beforeUninstall` / `afterUninstall`；宿主函数为 snake_case（`log_error` 等）。
7. **无沙箱保护**：脚本以当前进程权限运行，可调用任何已注册的宿主函数，请勿执行不受信任的脚本。引擎设有操作数与调用层数资源上限：死循环脚本会以错误中止（该错误不可被 `try/catch` 捕获），安装流程不会永久挂起。
8. **Windows 符号链接**：创建符号链接需要管理员权限或启用开发人员模式，否则 symlink shim 创建会失败。
