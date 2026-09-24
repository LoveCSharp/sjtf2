# config-and-data Specification

## Purpose

定义 config.toml、pkgs.json/pkgs_custom.json、installed.json、favorites.json 的加载、合并、迁移与首跑行为，以及安装根目录与数据目录的解析规则。

## Requirements

### Requirement: config.toml 首跑生成与中止

`data/config.toml` 不存在时 SHALL 按当前操作系统生成默认配置（Windows 默认 `install_dir = D:\sjtf_pkgs`，Linux 默认 `~/dev`，其他回退默认模板），随后**立即中止当前命令**：向 stderr 打印提示用户检查配置（如 `install_dir`）的信息，并以退出码 1 结束。已存在时正常继续。

#### Scenario: 首次运行任意命令
- **WHEN** `data/config.toml` 不存在时运行 `sjtf list`
- **THEN** 生成默认 config.toml，stderr 打印提示，退出码为 1，命令本身不执行

### Requirement: config.toml 配置项

配置 SHALL 支持：`[general].install_dir`（安装根目录，未设置时相关操作报错）；`[pkgs].remote_url`（`packages update` 远程源）；`[download].max_connection_per_server`（1~16，默认 10）、`split`（1~16，默认 10）、`min_split_size`（MB，1~1024，默认 1）；`[github].token_classic`（仅 `ghp_` 前缀视为有效）、`[github].proxy`；`[http.request.header].user_agent`（嵌套路径读取，缺省用内置默认 UA）。所有数值 SHALL 按上述范围 clamp。

#### Scenario: UA 从嵌套路径读取
- **WHEN** config.toml 中 `[http.request.header] user_agent = "Custom/1.0"`
- **THEN** 所有 HTTP 请求使用 `Custom/1.0` 作为 User-Agent

### Requirement: aria2 配置项已移除且被容忍

生成的默认 config.toml SHALL NOT 包含 `[aria2]` 段或 `aria2_enable` 键。对于历史配置中残留的 `[aria2]` 段、`aria2_enable` 及其他未知键，解析器 SHALL 静默忽略且不改变任何行为（下载引擎唯一为内置分块下载器）。

#### Scenario: 旧配置文件继续可用
- **WHEN** 用户 config.toml 仍包含 `aria2_enable = true` 与 `[aria2] windows_x86_64 = "..."`
- **THEN** 配置正常解析，下载使用内置分块下载器，不下载任何外部 aria2 二进制

### Requirement: 目录解析与启动准备

可执行文件同级目录 SHALL 作为 sjtf 根目录：`data/`（配置与包定义）与 `cache/`（下载与解压临时目录）位于其下；启动时 SHALL 确保 `data/`、`{install_root}/shims/` 存在。fetch 源脚本与钩子脚本分别从根目录下 `scripts/fetch/`、`scripts/hooks/` 发现。

#### Scenario: 启动创建 shims 目录
- **WHEN** `install_dir` 指向的目录下无 `shims/` 时运行任意命令（且配置已存在）
- **THEN** `shims/` 被自动创建

### Requirement: pkgs.json 加载与自定义覆盖

`pkgs.json` 缺失且配置了 `remote_url` 时 SHALL 自动从远程下载；未配置时 SHALL 报错。`data/pkgs_custom.json` 存在时 SHALL 在内存中与 pkgs.json 合并：同名 key（大小写不敏感）被 custom 条目**整包替换**（不做字段级深合并），合并结果不写回任何文件。分类 SHALL 记录：仅存在于 custom 的为新增（展示后缀 `*c`），同名覆盖的为 `*co`。合并行为 SHALL 不影响 `packages update`（仅刷新 pkgs.json）。

#### Scenario: 自定义覆盖同名包
- **WHEN** pkgs.json 有 `vscode` 且 pkgs_custom.json 也有 `vscode`
- **THEN** 加载后使用 custom 的完整定义，`packages list` 中显示为 `vscode*co`，两个文件内容均不被修改

### Requirement: installed.json 读写与旧格式迁移

installed.json SHALL 同时接受两种条目格式：对象 `{version, type, uninstall_program?, uninstall_params?}` 与旧版纯字符串 `{name: "version"}`；读取到旧格式时 SHALL 迁移为对象格式（type 为空串）。保存时 SHALL 写对象格式，`uninstall_program`/`uninstall_params` 仅在非空时写出，键顺序 SHALL 确定（按名称排序）。缺失时 SHALL 创建空 `{}`。

#### Scenario: 旧格式文件迁移
- **WHEN** installed.json 内容为 `{"fnm":"v1.0.0"}`
- **THEN** 读取后 fnm 的 version 为 `v1.0.0`、type 为空；下一次保存写为 `{"fnm":{"type":"","version":"v1.0.0"}}`

### Requirement: favorites.json 格式

favorites.json SHALL 为 JSON 字符串数组；解析失败或非数组时相关命令 SHALL 报错。

#### Scenario: 非法 favorites.json
- **WHEN** favorites.json 内容为 `{"a":1}`
- **THEN** `favorites` 命令报错且退出码为 1
