# shims Specification

## Purpose

定义安装期为包创建的三种 shim（符号链接、shell 脚本、桌面快捷方式）与卸载期的删除行为，以及 unix 可执行位设置规则。

## Requirements

### Requirement: symlink shim

`shim.{os}.symlink` 的每个键值对 SHALL 在 `{install_root}/shims/` 下创建符号链接：键为链接文件名（支持 `tools/fnm.exe` 这类子目录路径，父目录自动创建），值为安装目录内的相对目标路径。创建前 SHALL 删除已存在的同名链接。unix 上链接文件 SHALL 设置可执行位。Windows 上符号链接需要开发者模式或管理员权限，失败时的错误处理与权限提示 SHALL 保留在文档中。

#### Scenario: 嵌套键创建子目录
- **WHEN** symlink 配置为 `"tools/fnm.exe": "fnm.exe"`
- **THEN** 生成 `shims/tools/` 目录并在其中创建指向 `{install_dir}/fnm.exe` 的链接

### Requirement: shell_script shim

`shim.{os}.shell_script` 的每个键值对 SHALL 在 `shims/` 下创建同名文件（支持子目录键），内容为对应值，其中 `{PKG_INSTALL_DIR}` 替换为包安装目录、`{INSTALL_DIR}` 替换为安装根目录（大小写不敏感）。文件 SHALL 以 UTF-8 无 BOM 写入，unix 上设置可执行位。

#### Scenario: 占位符替换
- **WHEN** shell_script 内容为 `@"{PKG_INSTALL_DIR}\fnm.exe" %*`
- **THEN** 生成的 `.cmd` 文件中占位符为实际安装目录路径

### Requirement: desktop_shortcut shim（仅 Windows）

`shim.windows.desktop_shortcut` 的每个条目 SHALL 在当前用户桌面目录生成 `.lnk` 快捷方式：键为快捷方式名（自动补 `.lnk`）；值为对象，含 `target`（安装目录内相对可执行文件）、`working_dir`（支持占位符替换）、`arguments`、`icon`（相对路径，或 `路径,索引` 形式表示 exe 内图标索引）。单个条目创建失败 SHALL 打印 warning 并继续其余条目，不使安装失败。非 Windows 平台该配置被忽略并打印跳过提示。桌面目录不可解析时跳过并 warning。

#### Scenario: 图标索引
- **WHEN** icon 为 `WindowsTerminal.exe,0`
- **THEN** 快捷方式图标位置为安装目录下该 exe 路径加索引 0

### Requirement: 卸载期 shim 删除

卸载包时 SHALL 先删除该包的 shim：`shim.{os}.symlink` 与 `shim.{os}.shell_script` 声明的每个文件（路径与创建规则一致）；对历史遗留的包级顶层 `symlinks` 键同样按其键名删除 `shims/` 下对应文件。删除不存在的文件时静默跳过。随后 SHALL 删除该包在桌面创建的 `.lnk` 快捷方式（仅 Windows）。

#### Scenario: 卸载清理 shell 脚本
- **WHEN** 包定义了 `shim.windows.shell_script` 的 `fnm.cmd` 且已安装
- **THEN** 卸载时 `shims/fnm.cmd` 被删除

#### Scenario: 卸载清理历史 symlinks 键
- **WHEN** 包定义含顶层 `symlinks` 键（历史格式）
- **THEN** 卸载时 `shims/` 下对应文件被删除
