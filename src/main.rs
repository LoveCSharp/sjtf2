//! sjtf - command-line skeleton tool (Rust port).
mod arch;
mod cli;
mod config;
mod download;
mod extract;
mod fetch_source;
mod install;
mod installed;
mod model;
mod packages;
mod paths;
mod placement;
mod progress;
mod script;
mod shims;
mod test_support;
mod util;

#[cfg(test)]
mod script_migration_tests;

fn main() {
    // Full command wiring arrives in Task 8.x; the skeleton only builds.
    println!("sjtf - skeleton (commands arrive in Task 8)");
}
