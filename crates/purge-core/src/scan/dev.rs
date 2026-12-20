//! Dev Tools: global caches, Go's module cache, Docker's build cache, Android
//! emulators and SDK packages, older IDE data and older tool versions.

use super::{sized, ScanContext, Sink};
use crate::env::Env;
use crate::fsutil::{child_dirs, children, file_name, is_real_dir, is_real_file, which};
use crate::i18n::{fill, tr};
use crate::model::{Category, Item, Removal, Rule};
use crate::safety::{link_base, refuse_links, GateContext, Refusal, SafetyLevel};
use std::path::{Path, PathBuf};

pub fn scan(ctx: &ScanContext, sink: Sink) {
    let mut items = super::caches::catalog_items(ctx, true);
    items.extend(gomod_item(ctx));
    items.extend(avd_items(ctx));
    items.extend(sdk_package_items(ctx));
    items.extend(old_ide_items(ctx));
    for tool in OLD_VERSION_TOOLS {
        for p in old_versions(tool, &ctx.env) {
            if ctx.excluded(&p) {
                continue;
            }
            items.push(old_version_item(tool, p, &ctx.env));
        }
    }
    sized(items, sink);
    if let Some(it) = docker_build_cache(ctx) {
        sink(it);
    }
}

// ---- Go ----

fn go_env_file(env: &Env) -> Vec<(String, String)> {
    std::fs::read_to_string(env.config.join("go/env"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            l.split_once('=')
                .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        })
        .collect()
}

/// Go's module cache, found the way Go finds it: GOMODCACHE, else the first
/// GOPATH entry plus pkg/mod, else ~/go/pkg/mod. Read from the environment,
/// then Go's env file.
pub fn go_mod_cache(env: &Env) -> Option<PathBuf> {
    let file = go_env_file(env);
    let get = |k: &str| -> Option<String> {
        if !env.sandboxed {
            if let Ok(v) = std::env::var(k) {
                if !v.is_empty() {
                    return Some(v);
                }
            }
        }
        file.iter()
            .find(|(fk, _)| fk == k)
            .map(|(_, v)| v.clone())
            .filter(|v| !v.is_empty())
    };
    let p = if let Some(m) = get("GOMODCACHE") {
        PathBuf::from(m)
    } else if let Some(gp) = get("GOPATH") {
        PathBuf::from(gp.split(':').next().unwrap_or_default()).join("pkg/mod")
    } else {
        env.h("go/pkg/mod")
    };
    p.is_absolute().then_some(p)
}

/// The module cache is offered only with evidence it is Go's: a cache/download
/// folder or module folders named `<path>@v…`.
fn looks_like_go_cache(p: &Path) -> bool {
    if is_real_dir(&p.join("cache/download")) {
        return true;
    }
    walkdir::WalkDir::new(p)
        .max_depth(3)
        .follow_links(false)
        .into_iter()
        .flatten()
        .any(|e| e.file_type().is_dir() && e.file_name().to_string_lossy().contains("@v"))
}

fn gomod_valid(p: &Path, env: &Env) -> Result<(), Refusal> {
    if !is_real_dir(p) {
        return Err(Refusal::Missing);
    }
    if !env.is_in_home(p) || crate::safety::is_protected(p, env) {
        return Err(Refusal::NotRecognized);
    }
    refuse_links(p, &env.home)?;
    if !looks_like_go_cache(p) {
        return Err(Refusal::NotRecognized);
    }
    Ok(())
}

fn gomod_item(ctx: &ScanContext) -> Option<Item> {
    let p = go_mod_cache(&ctx.env)?;
    if gomod_valid(&p, &ctx.env).is_err() || ctx.excluded(&p) {
        return None;
    }
    Some(
        Item::new(
            p.clone(),
            tr("Go Module Cache"),
            Category::DevTools,
            Rule::GoModCache,
        )
        .with_safety(SafetyLevel::CheckFirst)
        .section(tr("Global Caches"))
        .icon("brand:go")
        .explain("go-mod")
        .detail(ctx.env.display(&p)),
    )
}

pub fn recheck_gomod(path: &Path, ctx: &GateContext) -> Result<(), Refusal> {
    match go_mod_cache(&ctx.env) {
        Some(p) if p == path => gomod_valid(path, &ctx.env),
        Some(_) | None => Err(Refusal::NotRecognized),
    }
}

/// Go leaves its module folders read-only; give the owner write permission so
/// the Trash can be emptied later.
pub fn make_writable(p: &Path) {
    use std::os::unix::fs::PermissionsExt;
    for e in walkdir::WalkDir::new(p)
        .follow_links(false)
        .into_iter()
        .flatten()
    {
        if e.file_type().is_symlink() {
            continue;
        }
        if let Ok(m) = e.metadata() {
            let mode = m.permissions().mode();
            if mode & 0o200 == 0 {
                let _ = std::fs::set_permissions(
                    e.path(),
                    std::fs::Permissions::from_mode(mode | 0o200),
                );
            }
        }
    }
}

// ---- Docker ----

fn docker_build_cache(ctx: &ScanContext) -> Option<Item> {
    if ctx.env.sandboxed || which("docker").is_none() {
        return None;
    }
    let out = crate::process::run_ok(
        &[
            "docker",
            "system",
            "df",
            "--format",
            "{{.Type}}\t{{.Reclaimable}}",
        ],
        15,
    )?;
    let line = out.lines().find(|l| l.starts_with("Build Cache"))?;
    let rec = line.split('\t').nth(1)?.split_whitespace().next()?;
    let size = parse_si_size(rec)?;
    if size == 0 {
        return None;
    }
    let mut it = Item::new(
        PathBuf::new(),
        tr("Docker Build Cache"),
        Category::DevTools,
        Rule::Privileged {
            action: "docker-build".into(),
        },
    )
    .removal(Removal::Command {
        argv: vec![
            "docker".into(),
            "builder".into(),
            "prune".into(),
            "-f".into(),
        ],
    })
    .section(tr("Global Caches"))
    .icon("brand:docker")
    .explain("docker-build")
    .detail("docker builder prune".to_string());
    it.paths = vec![];
    it.id = "docker-build-cache".into();
    it.size = size;
    Some(it)
}

/// Docker prints SI units: "1.2GB", "300kB", "0B".
pub fn parse_si_size(s: &str) -> Option<u64> {
    let s = s.trim();
    let split = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(s.len());
    let v: f64 = s[..split].parse().ok()?;
    let m = match s[split..].to_ascii_uppercase().as_str() {
        "B" | "" => 1.0,
        "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => return None,
    };
    Some((v * m) as u64)
}

// ---- Android ----

pub fn android_sdk(env: &Env) -> Option<PathBuf> {
    let mut c = vec![];
    if !env.sandboxed {
        for k in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
            if let Ok(v) = std::env::var(k) {
                c.push(PathBuf::from(v));
            }
        }
    }
    c.push(env.h("Android/Sdk"));
    c.into_iter()
        .find(|p| p.is_absolute() && is_real_dir(p) && env.is_in_home(p))
}

fn ini_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        l.split_once('=')
            .filter(|(k, _)| k.trim() == key)
            .map(|(_, v)| v.trim().to_string())
    })
}

/// AVDs: (name, folder, ini file).
pub fn avds(env: &Env) -> Vec<(String, PathBuf, PathBuf)> {
    let root = env.h(".android/avd");
    children(&root)
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "ini") && is_real_file(p))
        .filter_map(|ini| {
            let name = ini.file_stem()?.to_string_lossy().into_owned();
            let dir = root.join(format!("{name}.avd"));
            is_real_dir(&dir).then_some((name, dir, ini))
        })
        .collect()
}

fn running_avds() -> Vec<String> {
    let mut v = vec![];
    for p in crate::process::processes() {
        if !p.comm.contains("qemu") && !p.comm.contains("emulator") {
            continue;
        }
        for (i, a) in p.cmdline.iter().enumerate() {
            if a == "-avd" {
                if let Some(n) = p.cmdline.get(i + 1) {
                    v.push(n.clone());
                }
            } else if let Some(n) = a.strip_prefix('@') {
                v.push(n.to_string());
            }
        }
    }
    v
}

fn avd_items(ctx: &ScanContext) -> Vec<Item> {
    let running = running_avds();
    avds(&ctx.env)
        .into_iter()
        .filter(|(_, dir, _)| !ctx.excluded(dir))
        .map(|(name, dir, ini)| {
            let cfg = std::fs::read_to_string(dir.join("config.ini")).unwrap_or_default();
            let display =
                ini_value(&cfg, "avd.ini.displayname").unwrap_or_else(|| name.replace('_', " "));
            let target = ini_value(&cfg, "image.sysdir.1").unwrap_or_default();
            let mut it = Item::new(
                dir.clone(),
                display,
                Category::DevTools,
                Rule::AndroidAvd { name: name.clone() },
            )
            .with_safety(SafetyLevel::CheckFirst)
            .section(tr("Android Emulators"))
            .icon("brand:android")
            .explain("android-avd")
            .detail(target.trim_end_matches('/').to_string());
            it.paths.push(ini);
            if running.contains(&name) {
                it.selectable = false;
                it.note = Some(tr("Running"));
            }
            it
        })
        .collect()
}

fn version_key(s: &str) -> Vec<u64> {
    s.split(|c: char| !c.is_ascii_digit())
        .filter(|p| !p.is_empty())
        .filter_map(|p| p.parse().ok())
        .collect()
}

/// SDK packages Purge may offer: system images no AVD uses, and every
/// build-tools or NDK version but the newest.
pub fn sdk_packages(env: &Env) -> Vec<PathBuf> {
    let Some(sdk) = android_sdk(env) else {
        return vec![];
    };
    let used: Vec<PathBuf> = avds(env)
        .iter()
        .filter_map(|(_, dir, _)| {
            ini_value(
                &std::fs::read_to_string(dir.join("config.ini")).unwrap_or_default(),
                "image.sysdir.1",
            )
        })
        .map(|rel| sdk.join(rel.trim_end_matches('/')))
        .collect();
    let mut out = vec![];
    for api in child_dirs(&sdk.join("system-images")) {
        for tag in child_dirs(&api) {
            for abi in child_dirs(&tag) {
                if !used.iter().any(|u| u == &abi) {
                    out.push(abi);
                }
            }
        }
    }
    for kind in ["build-tools", "ndk"] {
        let mut vers = child_dirs(&sdk.join(kind));
        vers.sort_by_key(|p| version_key(&file_name(p)));
        vers.pop();
        out.extend(vers);
    }
    out
}

fn sdk_package_items(ctx: &ScanContext) -> Vec<Item> {
    let Some(sdk) = android_sdk(&ctx.env) else {
        return vec![];
    };
    sdk_packages(&ctx.env)
        .into_iter()
        .filter(|p| !ctx.excluded(p))
        .map(|p| {
            let rel = p
                .strip_prefix(&sdk)
                .map(|r| r.display().to_string())
                .unwrap_or_default();
            Item::new(
                p.clone(),
                rel.replace('/', " › "),
                Category::DevTools,
                Rule::AndroidSdkPackage,
            )
            .with_safety(SafetyLevel::CheckFirst)
            .section(tr("Android SDK"))
            .icon("brand:android")
            .explain("android-sdk-package")
            .detail(ctx.env.display(&p))
        })
        .collect()
}

pub fn recheck_avd(name: &str, path: &Path, ctx: &GateContext) -> Result<(), Refusal> {
    let found = avds(&ctx.env)
        .into_iter()
        .find(|(n, _, _)| n == name)
        .ok_or(Refusal::NotRecognized)?;
    if path != found.1 && path != found.2 {
        return Err(Refusal::NotRecognized);
    }
    if running_avds().iter().any(|r| r == name) {
        return Err(Refusal::Running(name.to_string()));
    }
    refuse_links(path, &ctx.env.home)
}

pub fn recheck_sdk_package(path: &Path, ctx: &GateContext) -> Result<(), Refusal> {
    if !sdk_packages(&ctx.env).iter().any(|p| p == path) {
        return Err(Refusal::NotRecognized);
    }
    if ctx.in_use.touches(path) {
        return Err(Refusal::InUse);
    }
    refuse_links(path, &ctx.env.home)
}

// ---- IDE versions ----

fn split_product_version(name: &str) -> Option<(String, Vec<u64>)> {
    let i = name.find(|c: char| c.is_ascii_digit())?;
    let (prod, ver) = name.split_at(i);
    if prod.is_empty() {
        return None;
    }
    Some((prod.to_string(), version_key(ver)))
}

/// Older JetBrains data folders (`~/.local/share/JetBrains/<Product><version>`)
/// when a newer version of the same product is there.
pub fn old_ide_dirs(env: &Env) -> Vec<PathBuf> {
    let root = env.data.join("JetBrains");
    let dirs = child_dirs(&root);
    let mut out = vec![];
    for d in &dirs {
        let Some((prod, ver)) = split_product_version(&file_name(d)) else {
            continue;
        };
        let newer = dirs.iter().any(|o| {
            split_product_version(&file_name(o)).is_some_and(|(p2, v2)| p2 == prod && v2 > ver)
        });
        if newer {
            out.push(d.clone());
        }
    }
    out
}

fn old_ide_items(ctx: &ScanContext) -> Vec<Item> {
    old_ide_dirs(&ctx.env)
        .into_iter()
        .filter(|p| !ctx.excluded(p))
        .map(|p| {
            Item::new(
                p.clone(),
                fill(&tr("{name} plugins and data"), &[("name", &file_name(&p))]),
                Category::DevTools,
                Rule::OldIdeVersion,
            )
            .with_safety(SafetyLevel::CheckFirst)
            .section(tr("Older Versions"))
            .icon("brand:jetbrains")
            .explain("old-ide-version")
            .detail(ctx.env.display(&p))
        })
        .collect()
}

pub fn recheck_old_ide(path: &Path, ctx: &GateContext) -> Result<(), Refusal> {
    if !old_ide_dirs(&ctx.env).iter().any(|p| p == path) {
        return Err(Refusal::NotRecognized);
    }
    let base = if path.starts_with(&ctx.env.home) {
        &ctx.env.home
    } else {
        &ctx.env.data
    };
    refuse_links(path, base)
}

// ---- version managers ----

pub const OLD_VERSION_TOOLS: &[&str] = &["nvm", "pyenv", "rustup", "uv-python", "vscode-server"];

fn tool_title(tool: &str) -> &'static str {
    match tool {
        "nvm" => "Node.js",
        "pyenv" => "Python (pyenv)",
        "rustup" => "Rust toolchain",
        "uv-python" => "Python (uv)",
        "vscode-server" => "VS Code Server",
        _ => "Tool",
    }
}

fn tool_brand(tool: &str) -> &'static str {
    match tool {
        "nvm" => "nodedotjs",
        "pyenv" | "uv-python" => "python",
        "rustup" => "rust",
        "vscode-server" => "vscodium",
        _ => "",
    }
}

/// The version nvm's `default` alias names. `Some(None)` when there is no
/// default (or it is the system Node); `None` when the alias can't be
/// followed, so nothing should be offered.
fn nvm_default(env: &Env, vers: &[PathBuf]) -> Option<Option<PathBuf>> {
    let alias_dir = env.h(".nvm/alias");
    let read = |name: &str| -> Option<String> {
        if name.is_empty() || name.starts_with('/') || name.split('/').any(|c| c == "..") {
            return None;
        }
        std::fs::read_to_string(alias_dir.join(name))
            .ok()
            .map(|t| t.trim().to_string())
    };
    let Some(mut alias) = read("default") else {
        return Some(None);
    };
    for _ in 0..6 {
        let a = alias.trim_start_matches('v');
        if a.is_empty() || a == "system" {
            return Some(None);
        }
        if a == "node" || a == "stable" {
            return Some(vers.last().cloned());
        }
        if a.starts_with(|c: char| c.is_ascii_digit()) {
            return vers
                .iter()
                .rev()
                .find(|p| {
                    let n = file_name(p);
                    let n = n.trim_start_matches('v');
                    n == a || n.starts_with(&format!("{a}."))
                })
                .cloned()
                .map(Some);
        }
        // lts/*, lts/iron or a name of the user's own: another alias file.
        alias = read(&alias)?;
    }
    None
}

fn exe_in_use(dir: &Path) -> bool {
    crate::process::processes()
        .iter()
        .any(|p| p.exe.as_ref().is_some_and(|e| e.starts_with(dir)))
}

/// Versions a manager keeps that are not the default, not pinned, not the
/// newest, and not running.
pub fn old_versions(tool: &str, env: &Env) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = match tool {
        "nvm" => {
            let root = env.h(".nvm/versions/node");
            let mut vers = child_dirs(&root);
            vers.sort_by_key(|p| version_key(&file_name(p)));
            let newest = vers.last().cloned();
            match nvm_default(env, &vers) {
                // A default Purge can't work out: offer nothing.
                None => vec![],
                Some(default) => vers
                    .into_iter()
                    .filter(|p| Some(p) != newest.as_ref() && Some(p) != default.as_ref())
                    .collect(),
            }
        }
        "pyenv" => {
            let root = env.h(".pyenv/versions");
            let mut vers: Vec<PathBuf> = child_dirs(&root)
                .into_iter()
                .filter(|p| {
                    is_real_file(&p.join("bin/python"))
                        || crate::fsutil::is_link(&p.join("bin/python"))
                })
                .collect();
            vers.sort_by_key(|p| version_key(&file_name(p)));
            let newest = vers.last().cloned();
            let global: Vec<String> = std::fs::read_to_string(env.h(".pyenv/version"))
                .unwrap_or_default()
                .split_whitespace()
                .map(String::from)
                .collect();
            vers.into_iter()
                .filter(|p| {
                    let n = file_name(p);
                    // "3.11" in the version file means the newest 3.11.x.
                    let is_global = global
                        .iter()
                        .any(|g| n == *g || n.starts_with(&format!("{g}.")));
                    // pyenv-virtualenv keeps environments inside the version.
                    let has_envs = !children(&p.join("envs")).is_empty();
                    Some(p) != newest.as_ref() && !is_global && !has_envs
                })
                .collect()
        }
        "rustup" => {
            let root = env.h(".rustup/toolchains");
            let settings =
                std::fs::read_to_string(env.h(".rustup/settings.toml")).unwrap_or_default();
            let mut keep: Vec<String> = vec![];
            for l in settings.lines() {
                if let Some((k, v)) = l.split_once('=') {
                    let v = v.trim().trim_matches('"').to_string();
                    if k.trim() == "default_toolchain" || l.trim_start().starts_with('"') {
                        keep.push(v);
                    }
                }
            }
            child_dirs(&root)
                .into_iter()
                .filter(|p| {
                    let n = file_name(p);
                    let channel = ["stable-", "beta-", "nightly-"].iter().any(|c| {
                        n.starts_with(c)
                            && !n[c.len()..].starts_with(|ch: char| ch.is_ascii_digit())
                    });
                    !channel
                        && !keep
                            .iter()
                            .any(|k| n == *k || n.starts_with(&format!("{k}-")))
                })
                .collect()
        }
        "uv-python" => {
            let root = env.data.join("uv/python");
            let dirs: Vec<PathBuf> = child_dirs(&root)
                .into_iter()
                .filter(|p| file_name(p).starts_with("cpython-"))
                .collect();
            let minor = |p: &PathBuf| {
                version_key(&file_name(p))
                    .into_iter()
                    .take(2)
                    .collect::<Vec<_>>()
            };
            dirs.iter()
                .filter(|p| {
                    let v = version_key(&file_name(p));
                    dirs.iter()
                        .any(|o| minor(o) == minor(p) && version_key(&file_name(o)) > v)
                })
                .cloned()
                .collect()
        }
        "vscode-server" => {
            let mut v = child_dirs(&env.h(".vscode-server/bin"));
            v.extend(child_dirs(&env.h(".vscode-server/cli/servers")));
            v.sort_by_key(|p| crate::fsutil::mtime(p).unwrap_or(0));
            v.pop();
            v
        }
        _ => vec![],
    };
    out.retain(|p| !exe_in_use(p));
    out
}

fn old_version_item(tool: &str, p: PathBuf, env: &Env) -> Item {
    Item::new(
        p.clone(),
        format!("{} {}", tool_title(tool), file_name(&p)),
        Category::DevTools,
        Rule::OldToolVersion {
            tool: tool.to_string(),
        },
    )
    .with_safety(SafetyLevel::CheckFirst)
    .section(tr("Older Versions"))
    .icon(format!("brand:{}", tool_brand(tool)))
    .explain("old-tool-version")
    .detail(env.display(&p))
}

pub fn recheck_old_version(tool: &str, path: &Path, ctx: &GateContext) -> Result<(), Refusal> {
    if !OLD_VERSION_TOOLS.contains(&tool) || !old_versions(tool, &ctx.env).iter().any(|p| p == path)
    {
        return Err(Refusal::NotRecognized);
    }
    let base = link_base(path, &ctx.env, &[]).ok_or(Refusal::NotRecognized)?;
    refuse_links(path, base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_versions_keep_default_and_newest() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        for v in ["v16.20.0", "v18.19.0", "v20.11.0", "v22.1.0"] {
            std::fs::create_dir_all(env.h(".nvm/versions/node").join(v)).unwrap();
        }
        std::fs::create_dir_all(env.h(".nvm/alias")).unwrap();
        std::fs::write(env.h(".nvm/alias/default"), "20").unwrap();
        let old: Vec<String> = old_versions("nvm", &env)
            .iter()
            .map(|p| file_name(p))
            .collect();
        assert_eq!(old, vec!["v16.20.0", "v18.19.0"]);

        // An lts alias is followed to the version it names.
        std::fs::create_dir_all(env.h(".nvm/alias/lts")).unwrap();
        std::fs::write(env.h(".nvm/alias/default"), "lts/*").unwrap();
        std::fs::write(env.h(".nvm/alias/lts/*"), "lts/iron").unwrap();
        std::fs::write(env.h(".nvm/alias/lts/iron"), "v20.11.0").unwrap();
        let old: Vec<String> = old_versions("nvm", &env)
            .iter()
            .map(|p| file_name(p))
            .collect();
        assert_eq!(old, vec!["v16.20.0", "v18.19.0"]);
        // One that can't be followed offers nothing.
        std::fs::write(env.h(".nvm/alias/default"), "lts/hydrogen").unwrap();
        assert!(old_versions("nvm", &env).is_empty());
        // "node" is the newest.
        std::fs::write(env.h(".nvm/alias/default"), "node").unwrap();
        assert_eq!(old_versions("nvm", &env).len(), 3);

        for v in ["3.10.4", "3.11.2", "3.12.1"] {
            std::fs::create_dir_all(env.h(".pyenv/versions").join(v).join("bin")).unwrap();
            std::fs::write(env.h(".pyenv/versions").join(v).join("bin/python"), "").unwrap();
        }
        std::fs::write(env.h(".pyenv/version"), "3.11\n").unwrap();
        std::fs::create_dir_all(env.h(".pyenv/versions/3.10.4/envs/myproject")).unwrap();
        // 3.11.2 is the global one, 3.10.4 holds a virtualenv, 3.12.1 is newest.
        assert!(old_versions("pyenv", &env).is_empty());
        std::fs::remove_dir_all(env.h(".pyenv/versions/3.10.4/envs")).unwrap();
        let old: Vec<String> = old_versions("pyenv", &env)
            .iter()
            .map(|p| file_name(p))
            .collect();
        assert_eq!(old, vec!["3.10.4"]);

        for v in [
            "cpython-3.11.4-linux-x86_64-gnu",
            "cpython-3.11.9-linux-x86_64-gnu",
            "cpython-3.12.1-linux-x86_64-gnu",
        ] {
            std::fs::create_dir_all(env.data.join("uv/python").join(v)).unwrap();
        }
        let old: Vec<String> = old_versions("uv-python", &env)
            .iter()
            .map(|p| file_name(p))
            .collect();
        assert_eq!(old, vec!["cpython-3.11.4-linux-x86_64-gnu"]);

        for v in [
            "stable-x86_64-unknown-linux-gnu",
            "1.70.0-x86_64-unknown-linux-gnu",
            "nightly-2023-01-01-x86_64-unknown-linux-gnu",
        ] {
            std::fs::create_dir_all(env.h(".rustup/toolchains").join(v)).unwrap();
        }
        std::fs::write(
            env.h(".rustup/settings.toml"),
            "default_toolchain = \"stable-x86_64-unknown-linux-gnu\"\n",
        )
        .unwrap();
        let mut old: Vec<String> = old_versions("rustup", &env)
            .iter()
            .map(|p| file_name(p))
            .collect();
        old.sort();
        assert_eq!(
            old,
            vec![
                "1.70.0-x86_64-unknown-linux-gnu",
                "nightly-2023-01-01-x86_64-unknown-linux-gnu"
            ]
        );
    }

    #[test]
    fn gomod_needs_go_evidence() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        let m = env.h("go/pkg/mod");
        std::fs::create_dir_all(&m).unwrap();
        assert!(gomod_valid(&m, &env).is_err());
        std::fs::create_dir_all(m.join("github.com/x/y@v1.0.0")).unwrap();
        assert!(gomod_valid(&m, &env).is_ok());
        assert_eq!(parse_si_size("1.5GB"), Some(1_500_000_000));
    }

    #[test]
    fn ide_versions() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        for d in ["IntelliJIdea2023.3", "IntelliJIdea2024.2", "PyCharm2024.1"] {
            std::fs::create_dir_all(env.data.join("JetBrains").join(d)).unwrap();
        }
        let old: Vec<String> = old_ide_dirs(&env).iter().map(|p| file_name(p)).collect();
        assert_eq!(old, vec!["IntelliJIdea2023.3"]);
    }
}
