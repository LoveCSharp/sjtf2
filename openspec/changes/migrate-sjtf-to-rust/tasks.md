# Tasks

## 1. 工程骨架

- [x] 1.1 在 Cargo.toml 中加入全部依赖（clap、`rhai = "=1.26.1"`、fancy-regex、reqwest{blocking, rustls-tls}、serde、serde_json、toml、anyhow、sha2、sha1、md5、zip、tar、flate2、bzip2、xz2、zstd、`sevenz-rust2 = "0.23"`；注意 sevenz-rust2 MSRV 1.93，本地 1.98.1 满足），运行 `cargo fetch` 验证全部可解析
- [x] 1.2 创建 src/ 模块骨架（design.md D4 清单，每文件最小占位），运行 `cargo build` 验证编译通过
- [x] 1.3 添加 justfile（build/test/fmt/clippy/三个 target 交叉构建），运行 `just build` 验证等价 `cargo build --release` 成功

## 2. 基础支撑模块

- [x] 2.1 实现 `arch.rs`（os/arch 标识），单测覆盖 windows/linux/macos 与 x86_64/aarch64/arm 映射
- [x] 2.2 实现 `util.rs`（innermost-error 提取、format_size、部分下载清理），单测覆盖 B/KB/MB/GB 格式化
- [x] 2.3 实现 `paths.rs`（current_exe 解析根目录、data/、cache/），运行 `cargo run -- list`（任意命令）验证 data/ 与 cache/ 在 exe 同级目录被创建
- [x] 2.4 实现 `config.rs`：serde 结构 + clamp + UA 从 `[http.request.header].user_agent` 嵌套读取；单测覆盖默认值、clamp 边界、UA 缺省回落
- [x] 2.5 实现 `config.rs` 首跑生成：不存在时写默认 config.toml（无 `[aria2]` 段）并让 main 以退出码 1 中止；手动验证：删 data/config.toml 后运行任意命令，确认生成内容、stderr 提示、exit 1
- [x] 2.6 实现 `config.rs` 未知字段容忍：单测喂含 `[aria2]`/`aria2_enable` 的配置，验证解析成功且不产生任何 aria2 行为
- [x] 2.7 实现 `installed.rs`：双格式反序列化（string|object）+ BTreeMap 有序写出；单测覆盖 legacy 迁移、uninstall 字段省略、键排序
- [x] 2.8 实现 `packages.rs`：加载、缺失时按 remote_url 自动下载、pkgs_custom 整包覆盖与 `*co`/`*c` 分类（大小写不敏感）、`packages update` 下载；单测覆盖合并/分类/不写回原文件

## 3. 下载引擎

- [x] 3.1 实现 `progress.rs`：滑窗测速 + 单行进度条渲染（含 `[x/y chunks]` 形式）；单测覆盖速度计算与行覆盖逻辑
- [x] 3.2 实现 `download.rs` 能力探测与单流回退：HEAD/GET 探测、无 Accept-Ranges / 无 Content-Length / 非成功状态回退单流；用本地 TcpListener 假 server 集成测试覆盖四种回退
- [x] 3.3 实现分块规划函数（clamp→min-split 收缩→余数分摊→末块吸收），单测覆盖 13 字节分 4 块 = 4/3/3/3、文件小于 2×min_split 不分块、连接数收缩
- [x] 3.4 实现分块并发下载（thread::scope + AtomicU64 进度 + part 文件 + 按序 concat + finally 清理），集成测试用假 server 提供 Range 响应，验证合并结果与源一致、`.parts_*` 目录被清理
- [x] 3.5 实现 chunk 长度校验（响应 Content-Length 与请求长度不一致即失败）与失败路径清理（目标文件 + `.parts_*`），集成测试覆盖
- [x] 3.6 实现扩展名推断（Content-Disposition 优先（含 filename*）→ URL → 复合 tar），单测覆盖 `.tar.gz`/`.tar.Bz2`/query 剥离/无扩展名

## 4. 解压与落盘

- [x] 4.1 实现 `extract.rs` 格式分发：zip / tar.gz / tar / tar.bz2 / tar.xz / tar.zst / 7z（七z 用 sevenz-rust2 `ArchiveReader` 逐条目解压，禁用 `decompress_file`——需要条目级 name/size 做逃逸校验与进度）；为每种格式构造最小测试包跑通解压；brotli/zstd 等 codec 为可选 feature 默认不含，遇到再开
- [x] 4.2 实现剥根（≤100 层单目录）与 CopyDir，单测/集成测试覆盖：单层根剥离、多层根剥离、多条目不剥离
- [x] 4.3 实现条目路径逃逸防护（绝对路径、`..`），测试验证恶意条目被拒绝
- [x] 4.4 实现 `placement.rs`：portable-compressed-archive 走 extract；portable-executable 复制为 `{name}.exe`；installer 执行含 `{DOWNLOADED_CACHE_FILE_FULL_PATH}` 与 `{PKG_INSTALL_DIR}`/`{INSTALL_DIR}` 替换、非零退出报错；未知 type 报错；单测覆盖占位符替换与错误分支
- [x] 4.5 实现 `file_mode_0755` 与 shim 可执行位（unix only，缺失文件 warning），测试在 unix 环境验证权限位

## 5. Shims 与卸载删除

- [x] 5.1 实现 `shims.rs` symlink 创建（子目录键、覆盖旧链接、unix 可执行位），测试验证嵌套键与覆盖
- [x] 5.2 实现 shell_script 写文件（UTF-8 无 BOM、占位符替换、unix 可执行位），单测覆盖替换与无 BOM
- [x] 5.3 实现 desktop_shortcut（仅 Windows：解析 Desktop、生成 `.lnk`、`path,index` 图标、单条目失败 warning 不中断、非 Windows 跳过）；Windows 上手工验证生成与图标索引
- [x] 5.4 实现卸载期删除（symlink + shell_script + 历史顶层 `symlinks` 键 + `.lnk`），测试验证各类键被清理、不存在时静默跳过

## 6. Rhai 宿主

- [x] 6.1 回归脚本：rhai 方法名已按官方 book 确认（design.md D2），写最小验证脚本跑通 `starts_with`/`ends_with`/`contains`/`index_of`/`sub_string`/`split`/`replace` + `try/catch` + map 属性访问 + `for x in arr` + `timestamp()`，作为后续 rhai 版本变动的第一道防线
- [x] 6.2 实现 `script/json.rs`（serde_json ↔ Rhai 互转），单测覆盖嵌套 map/array/整数/浮点/布尔/null 往返
- [x] 6.3 实现 `script/host.rs` 注册函数：log/log_error、file_exists/directory_exists/create_directory/remove_file/remove_directory/directory_list/write_file（FS 失败抛错），单测/集成测试覆盖各函数与错误抛掷
- [x] 6.4 实现 http_get/http_get_with_headers（阻塞、UA 注入、状态码非成功抛错），集成测试用假 server 验证 UA 与 header 覆盖
- [x] 6.5 实现 regex_test（fancy-regex + `(?i)`），测试覆盖 pkgs.json 中三类真实模式（正向 lookahead、负向 lookahead、纯字面量）
- [x] 6.6 实现 `script/mod.rs`：Engine 构建（operation/调用深度上限）、Scope 注入（pkg/config/os/arch/install_root/install_full，钩子加 install_dir）、按名调用入口函数、错误带 label 透出；集成测试跑通最小 fetch 脚本返回 map

## 7. fetch 源与脚本迁移

- [x] 7.1 实现 `fetch_source.rs`：扫描 `scripts/fetch/*_fetch_latest.rhai` 注册（大小写不敏感）、未知源报错并列已发现源名、DownloadPlan 解析（必需字段校验 + 默认值）；单测覆盖注册表与契约错误
- [x] 7.2 迁移 `scripts/fetch/github_fetch_latest.js` → `.rhai`（token/proxy/digest 冒号分割/uninstall_program 占位符替换），用真实或录制的 GitHub API 响应集成测试
- [x] 7.3 迁移 `scripts/fetch/update_code_visualstudio_com_fetch_latest.js` → `.rhai`，用录制响应测试
- [x] 7.4 迁移 9 个钩子脚本（vscode/atuin/windows-terminal/sd × after_install、vscode×before_upgrade）为 `.rhai`，逐个以对应 fake 安装目录跑通（create_directory/writeFile→try-catch 语义）；sd 钩子的 `new Date().toISOString()` 迁移为 `timestamp()` 或去除该演示性时间戳

## 8. CLI 与流水线

- [x] 8.1 实现 `cli.rs`：clap derive 全命令+别名+`--all`，`cargo run -- --help` 与各别名解析验证
- [x] 8.2 实现 `install.rs` install 流水线：fetch 解析 → skip-if-uptodate（含 type 刷新）→ 下载 → 钩子 → 落盘 → shim → 记录 → 消息输出；单测覆盖 skip 分支与 type 刷新
- [x] 8.3 实现下载+摘要校验+重试+清理编排（接入 3.6），测试覆盖空 digest 跳过、一次不符重下、二次不符报错清缓存
- [x] 8.4 实现 install/uninstall/upgrade/favorites 编排与逐包错误隔离（anyError → exit 1），测试覆盖单包失败续跑与退出码
- [x] 8.5 实现 uninstall：先删 shim → installer 走卸载程序（占位符、缺失报错引导）/ portable 递归删目录 → 钩子 → 移除记录；测试覆盖 type 缺失报错与历史 symlinks 分支
- [x] 8.6 实现 upgrade：版本比较、同版本短路、仅在版本变化触发 before/after_upgrade；测试验证钩子触发时机
- [x] 8.7 实现 `packages list`/`list` 表格输出（排序、`*co`/`*c` 后缀、空集合 `(none)`），与实际数据快照比对

## 9. 文档与资源

- [x] 9.1 拷贝 `data/`（pkgs.json/favorites.json/pkgs_custom.json）到 sjtf2，验证 `packages list` 输出与旧版 .NET 在相同输入下一致
- [x] 9.2 更新 README.md/en：移除 aria2 与 Jint 相关内容、`.rhai` 脚本规则、config.toml 示例（无 `[aria2]`）、构建章节改 cargo
- [x] 9.3 更新 SCRIPTS.md/en：Rhai 宿主 API 全表（map 边界、阻塞 http、regex_test lookahead 兼容、throw 语义）、六钩子规则、贡献者指南
- [x] 9.4 更新 GITHUB_PKG.md/en 中脚本与配置相关段落（`.js` → `.rhai`、去掉 aria2_enable 说明）
- [x] 9.5 保留 Windows 符号链接权限提示与"无沙箱"安全约束说明到 SCRIPTS.md

## 10. 验证与收尾

- [x] 10.1 `cargo test` 全绿；`cargo clippy -- -D warnings` 与 `cargo fmt --check` 通过
- [x] 10.2 Golden 对比：Windows 上旧 .NET 版与 Rust 版对同一 pkgs.json 跑 `packages list`/`list`，输出逐行一致
- [x] 10.3 端到端：干净环境（无 aria2）跑 `sjtf install fnm`，验证下载、解压、shim、installed.json 记录；`sjtf list` 可见；`sjtf uninstall fnm` 清理干净
- [x] 10.4 端到端：`sjtf upgrade --all` 与 `sjtf favorites`（用小 favorites.json）验证升级与卸载非收藏包
- [x] 10.5 `cargo build --release` 三 target（win-x64/linux-x64/osx-arm64）交叉编译通过，产物拷贝 scripts/ 与 data/ 后冒烟运行
- [x] 10.6 运行 `openspec validate migrate-sjtf-to-rust --strict` 通过

