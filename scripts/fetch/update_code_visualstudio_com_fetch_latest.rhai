// scripts/fetch/update_code_visualstudio_com_fetch_latest.rhai
// VS Code 更新 API 获取源（迁移自 .NET 版 update_code_visualstudio_com_fetch_latest.js）。
//
// 与 github 源不同，本源的版本/URL/摘要全部来自 VS Code 的更新元数据 API：
// pkg.fetch_asset.arch.{os}.{arch}.stable_latest_info_url 指向该 API，
// 响应 JSON 含 productVersion / url / sha256hash。
//
// 宿主注入的作用域变量：pkg / config / os / arch / install_root / install_full
// 宿主函数：log / log_error / http_get / json_parse / json_stringify / regex_test
//
// 原 .NET 脚本计算了 install_program 等字段但返回值里硬编码为 ""（注释
// "vscode 不需要"）；迁移时同步去掉这些未使用的计算，返回值保持一致。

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
