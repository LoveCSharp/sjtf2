# cli Specification

## Purpose

定义 sjtf 的命令行表面（命令、别名、参数、退出码）与 install/uninstall/upgrade/favorites 的编排行为，包括逐包错误隔离与跳过判定。

## Requirements

### Requirement: 命令面与别名

系统 SHALL 提供以下命令与别名：`packages`（别名 `pkgs`）含子命令 `list`（别名 `ls`）与 `update`（别名 `up`）；顶层 `list`（别名 `ls`）、`install`（别名 `i`）、`uninstall`（别名 `u`/`rm`/`remove`）、`upgrade`（别名 `up`）、`favorites`（别名 `favors`），以及打印版本号的 `--version`。不带参数运行时 SHALL 打印一行提示并以退出码 0 结束。`packages` 不带子命令时 SHALL 打印用法提示。`upgrade` 既无包名也无 `--all` 时 SHALL 打印用法提示并以退出码 0 结束。

#### Scenario: 无参数运行
- **WHEN** 运行 `sjtf`
- **THEN** 打印 `sjtf - run with --help to see available options.` 且退出码为 0

#### Scenario: 别名解析
- **WHEN** 运行 `sjtf pkgs ls`、`sjtf i fnm`、`sjtf rm fnm`、`sjtf up --all`、`sjtf favors`
- **THEN** 分别等价于 `packages list`、`install fnm`、`uninstall fnm`、`upgrade --all`、`favorites`

#### Scenario: upgrade 无参数无选项
- **WHEN** 运行 `sjtf upgrade`
- **THEN** 打印用法说明且退出码为 0，不执行任何升级

### Requirement: 多包操作的错误隔离

`install` / `uninstall` / `upgrade` / `favorites` 接受多个包名时 SHALL 逐个处理；单个包失败（含包不存在、fetch 失败、下载失败、脚本未捕获异常）SHALL 打印错误信息后继续处理其余包，最终退出码为 1。全部成功时退出码为 0。

#### Scenario: 一个失败一个成功
- **WHEN** `sjtf install good bad` 且 `bad` 解析失败
- **THEN** 打印 `install bad failed: ...`，`good` 正常完成安装，进程退出码为 1

### Requirement: install 的跳过与记录刷新

安装已安装且版本相同的包时 SHALL 打印 `{name}: {version} is already installed, skipping` 并不执行下载；但若已安装记录中的 type（或 installer 类型的 uninstall_program / uninstall_params）与本次解析结果不一致，SHALL 用新值刷新 installed.json 后再跳过。

#### Scenario: 版本相同但 type 变化
- **WHEN** 已安装 `fnm` 版本为 `v1.2.3` 且 installed.json 记录 type 为空，fetch 解析结果 type 为 `portable-compressed-archive`
- **THEN** installed.json 中 type 被刷新，打印跳过信息，不发生下载

### Requirement: upgrade 的版本比较

升级已安装包时 SHALL 先解析最新版本；与已安装版本相同则打印 `{name}: {version} is already the latest version` 并不改动磁盘。版本不同则执行完整升级流水线。

#### Scenario: 已是最新
- **WHEN** `sjtf upgrade fnm` 且 fnm 已是最新版本
- **THEN** 仅打印提示，不下载、不触发任何钩子

#### Scenario: --all 且无已安装包
- **WHEN** `sjtf upgrade --all` 且 installed.json 为空
- **THEN** 打印 `no packages installed` 且退出码为 0

### Requirement: favorites 同步

`favorites` 命令 SHALL 读取 `data/favorites.json`（JSON 字符串数组）：对已在 installed.json 中的收藏项执行升级，未安装的执行安装；随后卸载所有已安装但不在收藏列表中的包。文件缺失、不是 JSON 数组或为空数组时 SHALL 报错且退出码为 1。

#### Scenario: 收藏列表外置包被卸载
- **WHEN** favorites.json 为 `["fnm"]`，已安装 `fnm` 与 `jq`
- **THEN** `fnm` 走升级流程，`jq` 被卸载
