// scripts/hooks/vscode-windows-x86_64-after_install.rhai
// VS Code after-install hook (migrated from the .NET version's same-named .js).
// Ensures the data directory exists. The .NET version's createDirectory
// returned an error string for the caller to check; rhai's FS functions throw
// directly, so try/catch expresses the same degraded semantics.

fn afterInstall() {
    let data_dir = install_dir + "\\data";
    try {
        create_directory(data_dir);
    } catch (err) {
        log_error("warning: failed to create data directory: " + err + "\n");
    }
}
