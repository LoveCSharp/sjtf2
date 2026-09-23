// scripts/hooks/sd-windows-x86_64-before_upgrade.rhai
// sd before_upgrade hook (migrated from the .NET version's same-named .js).
//
// The .NET version printed the execution time via new Date().toISOString()
// purely as a "this hook really ran" trace. rhai's timestamp() returns an
// Instant (monotonic clock, not wall clock); concatenating it directly only
// renders the placeholder "<timestamp>". We use timestamp().elapsed
// (seconds since the timestamp was taken) instead: still an observable
// execution trace, and closer to the original script's intent than dropping
// the timestamp entirely.

fn beforeUpgrade() {
    let entered = timestamp();
    log("sd-windows-x86_64: before_upgrade executed at +" + entered.elapsed + " s");
}
