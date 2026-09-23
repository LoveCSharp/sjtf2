// scripts/fetch/github_fetch_latest.rhai
// GitHub Releases 获取源（迁移自 .NET 版 github_fetch_latest.js）。
//
// 宿主注入的作用域变量：
//   pkg          - 包定义 map（pkgs.json 中的条目）
//   config       - config.toml 转换出的 map
//   os / arch    - 当前平台标识（windows/linux/macos、x86_64/aarch64/arm）
//   install_root - 安装根目录（config.toml 的 install_dir）
//   install_full - 本包未来的安装目录绝对路径，用于替换 uninstall_program
//                  中的 {PKG_INSTALL_DIR}
//
// 宿主函数（阻塞，全同步）：
//   log / log_error / http_get / http_get_with_headers /
//   json_parse / json_stringify / regex_test
//
// 返回 map 契约（specs/rhai-scripting）：
//   version / url / type 必需；digest 默认 ""、digest_algorithm 默认
//   "sha256"、install_program / install_params / uninstall_program /
//   uninstall_params 默认 ""。缺必需字段由 Rust 侧报错。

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
