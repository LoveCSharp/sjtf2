# sjtf Scripting Guide

[English](SCRIPTS.en.md) | [中文](SCRIPTS.md)

`sjtf` supports one fetch-source script plus six hook scripts (before/after × install/upgrade/uninstall). Scripts run on the embedded [Rhai](https://rhai.rs/) engine (pinned to 1.26.1). Rhai has no async/await: every host function is a blocking call. Data crosses the host/script boundary as maps and strings directly — no JSON-string boundary.

## Script Types

| Type | Path | Fires | Purpose |
|---|---|---|---|
| Fetch source | `scripts/fetch/{fetch_source}_fetch_latest.rhai` | On install or upgrade | Resolve latest version, download URL, and digest from a source |
| Before-install hook | `scripts/hooks/{name}-{os}-{arch}-before_install.rhai` | Before placement (install) | Pre-install cleanup (e.g. stop running processes) |
| After-install hook | `scripts/hooks/{name}-{os}-{arch}-after_install.rhai` | After placement (install) | Post-install follow-up for first installs |
| Before-upgrade hook | `scripts/hooks/{name}-{os}-{arch}-before_upgrade.rhai` | Before placement (upgrade) | Pre-upgrade cleanup |
| After-upgrade hook | `scripts/hooks/{name}-{os}-{arch}-after_upgrade.rhai` | After placement (upgrade) | Post-upgrade follow-up |
| Before-uninstall hook | `scripts/hooks/{name}-{os}-{arch}-before_uninstall.rhai` | Before uninstall logic | Pre-uninstall cleanup |
| After-uninstall hook | `scripts/hooks/{name}-{os}-{arch}-after_uninstall.rhai` | Uninstall only | Cleanup after uninstall |

Hooks are **auto-detected**: before/after each operation, `sjtf` looks for the matching script under `scripts/hooks/`. The six hook kinds are independent — a missing file is silently skipped. No `pkgs.json` field is required.

## Directory Layout

```
scripts/
├── fetch/
│   ├── github_fetch_latest.rhai
│   └── update_code_visualstudio_com_fetch_latest.rhai
└── hooks/
    ├── sd-windows-x86_64-before_install.rhai
    ├── sd-windows-x86_64-after_install.rhai
    ├── sd-windows-x86_64-before_upgrade.rhai
    ├── sd-windows-x86_64-after_upgrade.rhai
    ├── sd-windows-x86_64-before_uninstall.rhai
    ├── sd-windows-x86_64-after_uninstall.rhai
    ├── vscode-windows-x86_64-after_install.rhai
    └── vscode-windows-x86_64-before_upgrade.rhai
```

## Scope Variables

Injected before each script runs (maps and strings pass directly — no JSON parsing inside scripts):

| Name | Type | Description |
|---|---|---|
| `pkg` | map | Current package definition (the `pkgs.json` entry as a map) |
| `config` | map | `config.toml` as a map, e.g. `config.github.token_classic` |
| `os` | string | Current OS (`windows` / `linux` / `macos`) |
| `arch` | string | Current architecture (`x86_64` / `aarch64` / `arm`) |
| `install_root` | string | Global install root, i.e. `config.install_dir` |
| `install_full` | string | Absolute path where this package will be installed; fetch sources use it to replace `{PKG_INSTALL_DIR}` in `uninstall_program` |
| `install_dir` | string | Absolute path of the current install directory (**hooks only**) |

```rhai
let repo  = pkg.repo;                 // map access
let token = config.github.token_classic;
let dir   = install_dir + "\\data";   // hooks only
```

## Host Functions

These functions are mounted in the global scope. Failure semantics: FS functions (`create_directory` / `remove_file` / `remove_directory` / `write_file`) and HTTP / JSON functions **throw** on failure — catch them with `try/catch` (the old "error string" convention is gone).

| Name | Signature | Description | On failure |
|---|---|---|---|
| `log(msg)` | `(string) => ()` | Prints to stdout with a `[script label]` prefix | — |
| `log_error(msg)` | `(string) => ()` | Prints to stderr | — |
| `http_get(url)` | `(string) => string` | Blocking HTTP GET, returns the body string; attaches the configured User-Agent | Throws on non-2xx or network error |
| `http_get_with_headers(url, headers)` | `(string, map) => string` | Same as `http_get`; `headers` is a map appended to/overriding default headers | Same |
| `json_parse(text)` | `(string) => any` | JSON string → Rhai value (map / array / string / int / float / bool / null) | Throws on invalid JSON (with context) |
| `json_stringify(value)` | `(any) => string` | Rhai value → JSON string | — |
| `regex_test(pattern, text)` | `(string, string) => bool` | Case-insensitive regex match; dialect compatible with the JS-style patterns used in `pkgs.json` (including lookahead) | — |
| `create_directory(path)` | `(string) => ()` | Creates a directory recursively | Throws (catchable) |
| `remove_file(path)` | `(string) => ()` | Deletes a file | Throws (catchable) |
| `remove_directory(path)` | `(string) => ()` | Deletes a directory recursively | Throws (catchable) |
| `directory_list(path)` | `(string) => map` | Returns `#{path, items: [{name, is_directory, size}]}`; `items` is an empty array when the directory does not exist | — |
| `file_exists(path)` | `(string) => bool` | Whether the file exists | — |
| `directory_exists(path)` | `(string) => bool` | Whether the directory exists | — |
| `write_file(path, content)` | `(string, string) => ()` | Writes a text file as UTF-8 without BOM | Throws (catchable) |

> `directory_list` returns a map, not a JSON string: `list.items[i].is_directory` is directly readable (the key is snake_case `is_directory`; the old JS `isDirectory` was renamed).

## Rhai Cheat Sheet (vs JavaScript)

| Need | Rhai |
|---|---|
| Read package fields | `pkg.repo`, `pkg.fetch_asset.arch[os][arch]` (a missing key yields `()`; check with `x == ()` or `type_of(x)`) |
| Map literal | `#{ version: tag, url: u }` |
| Reserved word as key | `entry["type"]`, `#{ "type": ... }` (`type` is a Rhai reserved word — quotes are mandatory) |
| Substring test | `s.contains("x")` (there is **no** `includes`) |
| Prefix / suffix | `s.starts_with("ghp_")` / `s.ends_with(".zip")` |
| Split | `digest.split(":")` (replaces `indexOf` + `substring`; returns an array) |
| Find / slice | `s.index_of("x")`, `s.sub_string(0, 4)` |
| Replace | `s.replace(old, new)` (**in-place**, returns `()`, don't rely on a return value) |
| Iterate array | `for asset in assets { ... }` |
| Errors | `throw "msg"` / `try { ... } catch (err) { ... }` |
| Timestamp | `timestamp()` (replaces `new Date().toISOString()`) |

## Fetch Source Scripts

### Purpose

Resolve the latest version dynamically based on the `fetch_source` field in `pkgs.json`. Since each source's API differs, extensibility comes from Rhai scripts.

### Location

```
scripts/
└── fetch/
    └── {fetch_source}_fetch_latest.rhai
```

E.g. for `fetch_source: "github"`, the script is `scripts/fetch/github_fetch_latest.rhai`.

### Required Return Value

The script must define a parameterless `fetch()` and **return a map** (not a JSON string):

```rhai
fn fetch() {
    // ... derive from pkg / config / http_get / json_parse / regex_test
    return #{
        version: "v1.2.3",                    // (required) upstream version string
        url: "https://...",                   // (required) download URL
        "type": "portable-compressed-archive",// (required) one of the three package types (quotes mandatory: `type` is a reserved word)
        digest: "",                           // (optional, default "")
        digest_algorithm: "sha256",           // (optional, default "sha256")
        install_program: "",                  // (optional, default "")
        install_params: "",                   // (optional, default "")
        uninstall_program: "",                // (optional, default "")
        uninstall_params: ""                  // (optional, default "")
    };
}
```

| Field | Required | Default | Description |
|---|---|---|---|
| `version` | yes | — | Upstream version string, compared against `installed.json` |
| `url` | yes | — | URL to download |
| `type` | yes | — | Package type, from `fetch_asset.arch.{os}.{arch}.type` |
| `digest` | no | `""` | Expected hex digest. When empty/blank, verification is skipped: prints "no verification info (digest is empty), skipping digest verification" and continues |
| `digest_algorithm` | no | `"sha256"` | Digest algorithm id (sha256 / sha1 / sha512 / md5) |
| `install_program` | no | `""` | Installer executable (`{DOWNLOADED_CACHE_FILE_FULL_PATH}` is replaced by the program) |
| `install_params` | no | `""` | Installer arguments (supports `{PKG_INSTALL_DIR}` / `{INSTALL_DIR}`) |
| `uninstall_program` | no | `""` | Uninstaller executable; `{PKG_INSTALL_DIR}` **must** be replaced by the script using `install_full` before returning |
| `uninstall_params` | no | `""` | Uninstaller arguments |

### Example: GitHub Releases

```rhai
// scripts/fetch/github_fetch_latest.rhai
// Scope: pkg (map), config (map), os, arch, install_root, install_full
// Host functions: http_get / http_get_with_headers (blocking), json_parse, regex_test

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
```

### Example: VS Code Update API

```rhai
// scripts/fetch/update_code_visualstudio_com_fetch_latest.rhai
// "stable_latest_info_url" points at the VS Code update metadata API:
// JSON containing the real download URL, productVersion, and sha256hash.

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
```

> Which fields a fetch source reads depends on its protocol: the `github` source reads `entry.file` (regex); the `update_code_visualstudio_com` source reads `entry.stable_latest_info_url` (URL).

### Adding a Custom Fetch Source

Create `scripts/fetch/{name}_fetch_latest.rhai` and set `fetch_source` to `{name}` for packages that use it. Sources are auto-discovered at startup by scanning `scripts/fetch/` for `*_fetch_latest.rhai` (case-insensitive) — no program changes needed. Referencing a nonexistent source errors out and lists the discovered source names.

## Before-install Hook

Runs immediately before placement: stop processes sharing the same shims, clean up leftovers from a previous attempt, back up user data. Fires on every install (including reinstalls), independent of `after_install`.

Path: `scripts/hooks/{name}-{os}-{arch}-before_install.rhai`; a missing file is silently skipped, no `pkgs.json` configuration.

```rhai
fn beforeInstall() {
    // ...
}
```

Variables: `pkg`, `config`, `os`, `arch`, `install_root`, `install_dir`.

## After-install Hook

Runs after a package's first install completes: create data directories, generate wrapper scripts (for pure wrappers prefer the `shell_script` shim — it supports placeholders and writes UTF-8 without BOM).

Path: `scripts/hooks/{name}-{os}-{arch}-after_install.rhai`.

```rhai
fn afterInstall() {
    let dataDir = install_dir + "\\data";
    try {
        create_directory(dataDir);
    } catch (err) {
        log_error("warning: failed to create data directory: " + err + "\n");
    }
}
```

Variables: `pkg`, `config`, `os`, `arch`, `install_root`, `install_dir`.

## Before-upgrade Hook

Runs immediately before upgrade placement, **only** when the version actually changes (not when latest equals installed; never on first install). Use it to stop daemons or preserve user data the next version no longer ships.

Path: `scripts/hooks/{name}-{os}-{arch}-before_upgrade.rhai`. When missing, the upgrade proceeds — no fallback to any other hook, no error.

```rhai
fn beforeUpgrade() {
    // ...
}
```

Variables: `pkg`, `config`, `os`, `arch`, `install_root`, `install_dir`.

### Complete Example: vscode before_upgrade

```rhai
// scripts/hooks/vscode-windows-x86_64-before_upgrade.rhai
// Scope: pkg, config, os, arch, install_root, install_dir
// Host functions: directory_list (returns a map), remove_directory / remove_file (throw on failure), log / log_error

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
```

> When the directory does not exist, `directory_list` returns an empty `items` array and the hook no-ops. The per-entry cleanup logic is extracted into the top-level function `clean_entry`: the inline for/if/try nesting sits close to Rhai's compile-time expression-depth limit (default `max_expr_depth = 32`); extracting it drops the depth significantly.

## After-upgrade Hook

Runs after an upgrade completes, **only** when the version actually changed. Use it to clean stale caches or migrate config files.

Path: `scripts/hooks/{name}-{os}-{arch}-after_upgrade.rhai`.

```rhai
fn afterUpgrade() {
    let stale = install_dir + "\\cache\\old";
    try {
        remove_directory(stale);
    } catch (err) {
        log_error("warning: failed to remove stale cache: " + err + "\n");
    }
}
```

Variables: `pkg`, `config`, `os`, `arch`, `install_root`, `install_dir`.

## Before-uninstall Hook

Runs immediately before uninstall logic (shim + install directory deletion). Fires on every uninstall (including repeated uninstall attempts). During uninstall `install_dir` still points at the real directory (not yet deleted).

Path: `scripts/hooks/{name}-{os}-{arch}-before_uninstall.rhai`.

```rhai
fn beforeUninstall() {
    // ...
}
```

Variables: `pkg`, `config`, `os`, `arch`, `install_root`, `install_dir`.

## After-uninstall Hook

Runs after a package is uninstalled: clean up files created during install (shim wrappers, leftover data).

Path: `scripts/hooks/{name}-{os}-{arch}-after_uninstall.rhai`.

```rhai
fn afterUninstall() {
    let wrapper = install_root + "\\shims\\code.cmd";
    try {
        remove_file(wrapper);
    } catch (err) {
        log_error("warning: " + err + "\n");
    }
}
```

Variables: `pkg`, `config`, `os`, `arch`, `install_root`, `install_dir`.

## Notes

1. **Path matching**: hook paths must match `{name}-{os}-{arch}-{phase}.rhai` exactly (phase ∈ `before_install` / `after_install` / `before_upgrade` / `after_upgrade` / `before_uninstall` / `after_uninstall`) or they are silently skipped.
2. **Six independent hooks, no fallback**: no operation ever falls back to another hook — a missing file means that step is silently skipped.
3. **Error handling**: host functions throw on failure; use `try/catch` for degradation. An uncaught exception in a hook fails that package's operation (error printed, remaining packages continue, exit code 1); completed disk operations are not rolled back.
4. **`install_dir` during uninstall**: the directory still exists, so you can clean files inside it.
5. **shims directory auto-created**: `install_root/shims` is created at startup; scripts never need to create it.
6. **camelCase entry points**: entries are `fetch` / `beforeInstall` / `afterInstall` / `beforeUpgrade` / `afterUpgrade` / `beforeUninstall` / `afterUninstall`; host functions are snake_case (`log_error`, etc.).
7. **No sandbox**: scripts run with the current process's privileges and can call any registered host function — do not run untrusted scripts. The engine enforces operation/call-level resource limits: an infinite loop aborts with an error that **cannot** be caught by `try/catch`, so installs never hang forever.
8. **Windows symlinks**: creating symbolic links requires Administrator privileges or Developer Mode; otherwise symlink shim creation fails.
