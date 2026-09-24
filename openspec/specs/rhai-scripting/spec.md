# rhai-scripting Specification

## Purpose

定义 Rhai 脚本引擎宿主的行为：fetch 源脚本的发现与解析契约、六种钩子的时机与路径规则、宿主注入的数据与函数集、以及脚本失败时的错误语义。脚本以进程权限运行（无沙箱），这是面向包维护者的既定安全约束。

## Requirements

### Requirement: fetch 源脚本发现

fetch 源 SHALL 通过扫描 `<sjtf根>/scripts/fetch/` 下所有 `*_fetch_latest.rhai` 文件自动发现，源名为文件名去掉 `_fetch_latest` 后缀的部分（大小写不敏感匹配）。`pkgs.json` 中 `fetch_source` 引用了不存在的源时 SHALL 报错并列出已发现的源名。新增源只需放入文件，无需改动程序。

#### Scenario: 自定义源
- **WHEN** 放入 `scripts/fetch/myrepo_fetch_latest.rhai` 且某包 `fetch_source` 为 `myrepo`
- **THEN** 安装该包时自动执行该脚本，程序重启或重新运行即可发现

### Requirement: fetch() 返回值契约

fetch 源脚本 SHALL 定义无参函数 `fetch()` 并返回一个 map。必需字段：`version`（字符串）、`url`（字符串）、`type`（三类包类型之一）。可选字段及默认值：`digest`（默认空串）、`digest_algorithm`（默认 `sha256`）、`install_program`、`install_params`、`uninstall_program`、`uninstall_params`（均默认空串）。缺少必需字段或类型不符 SHALL 报错指明缺失字段。

#### Scenario: 缺少必需字段
- **WHEN** 脚本返回的 map 无 `url`
- **THEN** 报错指明结果缺少 url，该包安装中止

### Requirement: 脚本作用域变量

执行 fetch 源脚本时 SHALL 提供作用域变量：`pkg`（包定义 map）、`config`（config.toml 映射的 map）、`os`（windows/linux/macos）、`arch`（x86_64/aarch64/arm）、`install_root`（安装根目录）、`install_full`（该包未来的安装目录绝对路径）。执行钩子脚本时额外提供 `install_dir`（当前安装目录）。

#### Scenario: 钩子中拼接路径
- **WHEN** after_install 钩子访问 `install_dir`
- **THEN** 得到该包当前安装目录的绝对路径字符串

### Requirement: 宿主函数集

宿主 SHALL 注册以下函数，脚本可直接调用：

- `log(msg)`：带 `[脚本标签]` 前缀打印到 stdout
- `log_error(msg)`：打印到 stderr
- `http_get(url)`：同步 HTTP GET，返回响应体字符串；自动附加配置的 User-Agent；HTTP 错误状态 SHALL 以异常抛出
- `http_get_with_headers(url, headers)`：同上，headers 为 map，键值对追加/覆盖默认请求头
- `json_parse(text)`：解析 JSON 字符串为 Rhai 值（map/array/字符串/数字/布尔/null）
- `json_stringify(value)`：将 Rhai 值序列化为 JSON 字符串
- `regex_test(pattern, text)`：以大小写不敏感的正则测试文本；正则方言 SHALL 兼容 pkgs.json 中使用的 JS 风格模式（含 lookahead断言）；返回布尔
- `create_directory(path)` / `remove_file(path)` / `remove_directory(path)`：执行成功不返回错误；失败 SHALL 抛出可被脚本 `try/catch` 捕获的异常
- `directory_list(path)`：返回 `#{ path, items: [{name, is_directory, size}] }` 的 map；目录不存在时 items 为空数组
- `file_exists(path)` / `directory_exists(path)`：返回布尔
- `write_file(path, content)`：以 UTF-8 无 BOM 写入文本文件；失败抛异常

#### Scenario: github 源匹配资产
- **WHEN** 用 `^(?=.*windows)(?=.*x86_64).*\.zip$` 对资产名 `foo-windows-x86_64.zip` 调用 `regex_test`
- **THEN** 返回 `true`

#### Scenario: 负向断言
- **WHEN** 用 `(?!.*baseline).*\.zip$` 对 `app-baseline.zip` 调用 `regex_test`
- **THEN** 返回 `false`

#### Scenario: HTTP 错误抛出
- **WHEN** `http_get` 收到 404
- **THEN** 抛出异常，脚本可 `try/catch` 处理或以错误终止

#### Scenario: 文件系统函数失败可捕获
- **WHEN** 在只读目录调用 `write_file`
- **THEN** 抛出异常，脚本 catch 后可继续执行

### Requirement: 六种钩子

钩子文件位于 `scripts/hooks/{name}-{os}-{arch}-{phase}.rhai`，phase 取值为 `before_install` / `after_install` / `before_upgrade` / `after_upgrade` / `before_uninstall` / `after_uninstall`。文件存在时 SHALL 执行对应的无参函数（`beforeInstall` / `afterInstall` / `beforeUpgrade` / `afterUpgrade` / `beforeUninstall` / `afterUninstall`）；文件缺失时静默跳过。安装与卸载钩子在每次对应操作时都会触发；升级钩子仅在版本确实发生变化时触发。钩子之间互不回退。钩子中的未捕获异常 SHALL 使该包操作失败（打印错误、继续其余包、退出码 1），但已完成的磁盘操作不回滚。

#### Scenario: 钩子按平台路径匹配
- **WHEN** Windows x86_64 上安装 vscode 且存在 `scripts/hooks/vscode-windows-x86_64-after_install.rhai`
- **THEN** 落盘后执行其中的 `afterInstall()`；换成 linux 机器则同一文件不触发

#### Scenario: 升级钩子仅在版本变化时
- **WHEN** 已安装 v1.0.0，最新仍为 v1.0.0
- **THEN** before_upgrade / after_upgrade 钩子均不执行

### Requirement: uninstall_program 占位符由脚本侧替换

fetch 源脚本 SHALL 在返回值前自行将 `uninstall_program` 中的 `{PKG_INSTALL_DIR}` 替换为 `install_full`；卸载时程序直接按记录值调用，不再做替换。

#### Scenario: 脚本替换占位符
- **WHEN** fetch 脚本返回 `uninstall_program` 含 `{PKG_INSTALL_DIR}` 且已用 install_full 替换
- **THEN** 卸载时按已替换的绝对路径执行卸载程序

### Requirement: 脚本执行环境约束

脚本 SHALL 以当前进程权限运行（无沙箱隔离），这是文档化的既定约束；变更脚本目录内容即改变安装行为，运维责任由使用者承担。单个脚本执行 SHALL 有合理的资源上限（如操作数/调用深度），防止意外死循环挂起安装流程。

#### Scenario: 死循环脚本
- **WHEN** 钩子脚本包含无限循环
- **THEN** 引擎在达到资源上限后中止该脚本并报错，安装流程不会永久挂起
