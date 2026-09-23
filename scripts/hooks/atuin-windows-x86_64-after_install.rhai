// scripts/hooks/atuin-windows-x86_64-after_install.rhai
// atuin after-install hook (migrated from the .NET version's same-named .js;
// the .NET file's header comment was copied from vscode, so the log wording
// follows the original for observable behavior parity).
// Ensures the config directory exists. The .NET version's createDirectory
// returned an error string for the caller to check; rhai's FS functions throw
// directly, so try/catch expresses the same degraded semantics.

fn afterInstall() {
    let config_dir = install_dir + "\\config";
    try {
        create_directory(config_dir);
    } catch (err) {
        log_error("warning: failed to create data directory: " + err + "\n");
    }
}
