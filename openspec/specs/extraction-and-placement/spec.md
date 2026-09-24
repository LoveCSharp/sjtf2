# extraction-and-placement Specification

## Purpose

定义压缩包解压（多格式、剥根）与三类包（portable-compressed-archive / portable-executable / installer）的落盘行为，含 installer 执行与占位符替换、unix 文件权限设置。

## Requirements

### Requirement: 解压格式全集

`portable-compressed-archive` 包 SHALL 支持：zip、tar.gz、tgz、tar、tar.bz2/tbz2、tar.xz/txz、tar.zst、7z。格式判定基于文件扩展名。解压过程中的条目路径 SHALL 限制在目标目录内（禁止绝对路径或 `..` 逃逸）。

#### Scenario: 7z 安装包
- **WHEN** 包类型为 `portable-compressed-archive` 且文件为 `.7z`
- **THEN** 完整解压到安装目录，条目不越界

### Requirement: 剥离多余单层根目录

解压 SHALL 自动剥离外层单一目录：若解压结果目录下只有一个条目且该条目是目录，则以其为真实根，最多循环剥离 100 层，再将真实根内容复制到安装目录。多条目或无冗余层级时直接使用解压结果。

#### Scenario: 压缩包内含单一顶层目录
- **WHEN** zip 内所有文件位于单一顶层目录 `tool-1.2.3/` 下
- **THEN** `tool-1.2.3/` 的内容直接落到安装目录下，安装目录中不出现 `tool-1.2.3/` 这一层

### Requirement: portable-executable 落盘

`portable-executable` 包 SHALL 将下载文件复制到安装目录下，命名为 `{name}.exe`（覆盖已存在文件）。

#### Scenario: 单文件工具
- **WHEN** 包 `x` 类型为 `portable-executable`
- **THEN** 安装目录下生成 `x.exe`

### Requirement: installer 执行

`installer` 包 SHALL 执行 `install_program`（值为 `{DOWNLOADED_CACHE_FILE_FULL_PATH}` 时替换为下载文件的完整路径）并传入 `install_params`（其中 `{PKG_INSTALL_DIR}` 替换为包安装目录、`{INSTALL_DIR}` 替换为安装根目录，替换大小写不敏感）。安装程序退出码非 0 SHALL 导致该包安装失败。

#### Scenario: 占位符替换
- **WHEN** `install_program` 为 `{DOWNLOADED_CACHE_FILE_FULL_PATH}`、`install_params` 为 `/S /D={PKG_INSTALL_DIR}`
- **THEN** 以缓存文件路径为程序、安装目录为参数执行安装

#### Scenario: 安装器失败
- **WHEN** 安装程序退出码为 1
- **THEN** 该包安装失败并报错，installed.json 不记录该包

### Requirement: 不支持的包类型

type 取值不是上述三种时 SHALL 报错 `{name}: unsupported type "{type}"` 并中止该包的安装。

#### Scenario: 未知类型
- **WHEN** fetch 结果 type 为 `magic`
- **THEN** 报 unsupported type 错误，安装中止

### Requirement: 文件权限

`file_mode_0755`（相对安装目录的文件路径数组）在 Linux/macOS SHALL 将对应文件设置为 0755；文件不存在时打印 warning 并继续；设置失败打印 warning。Windows 上整个操作为 no-op。安装过程创建的 symlink 与 shell_script shim SHALL 同样在 unix 上获得可执行位。

#### Scenario: 缺失的权限路径
- **WHEN** `file_mode_0755` 列出的文件在安装目录中不存在
- **THEN** 打印 warning，安装继续并最终成功
