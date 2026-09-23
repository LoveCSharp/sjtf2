// scripts/hooks/vscode-windows-x86_64-before_upgrade.rhai
// VS Code before-upgrade hook (migrated from the .NET version's same-named .js).
// Lists the install directory and removes everything except data/, so that
// PlaceAsset can lay down the new portable VS Code layout cleanly.
//
// Migration notes:
// 1. The .NET version's directoryList returned JSON with an error field on
//    failure; the rhai host convention is an empty items array when the
//    directory does not exist, so the original list.error branch is gone.
// 2. The "null-or-error-string" convention of removeDirectory/removeFile
//    becomes try/catch degradation (both throw now).
// 3. The per-entry cleanup logic is extracted into the top-level function
//    clean_entry: the original inline for/if/try nesting sits close to
//    rhai's compile-time expression-depth limit (default max_expr_depth = 32);
//    extracting it drops the depth significantly (verified by running).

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
