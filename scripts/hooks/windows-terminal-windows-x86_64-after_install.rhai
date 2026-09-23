// scripts/hooks/windows-terminal-windows-x86_64-after_install.rhai
// Windows Terminal after-install hook (migrated from the .NET version's same-named .js).
// Writes an empty .portable marker file in the install directory so that
// Windows Terminal uses the local data folder instead of %APPDATA%.
// write_file throws on failure, so we degrade with try/catch.

fn afterInstall() {
    let marker_path = install_dir + "\\.portable";
    try {
        write_file(marker_path, "");
        log("windows-terminal: created .portable marker at " + marker_path);
    } catch (err) {
        log_error("windows-terminal: failed to create .portable marker: " + err + "\n");
    }
}
