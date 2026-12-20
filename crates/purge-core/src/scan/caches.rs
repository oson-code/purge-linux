//! App Caches: the catalog, the XDG cache folder, Flatpak and Snap caches,
//! Chromium-shaped caches inside app profiles, unfinished downloads, crash
//! reports, and System Junk.

use super::{sized, ScanContext, Sink};
use crate::catalog::{self, CHROMIUM_CACHE_NAMES, CHROMIUM_DATA_MARKERS, XDG_CACHE_NEVER};
use crate::env::Env;
use crate::fsutil::{child_dirs, children, exists_no_follow, file_name, is_real_dir, is_real_file};
use crate::i18n::tr;
use crate::model::{Category, Item, Removal, Rule};
use crate::safety::{link_base, refuse_links, GateContext, Refusal, SafetyLevel};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub fn section_title(section: &str) -> String {
    match section {
        "junk" => tr("System Junk"),
        "dev" => tr("Global Caches"),
        _ => tr("App Caches"),
    }
}

/// A catalog path is offered only when it is there and no link sits on the way.
fn offerable(env: &Env, p: &Path) -> bool {
    exists_no_follow(p)
        && !crate::fsutil::is_link(p)
        && link_base(p, env, &[]).is_some_and(|b| refuse_links(p, b).is_ok())
}

/// Items from the catalog for one section group ("cache"+"junk", or "dev").
pub fn catalog_items(ctx: &ScanContext, dev: bool) -> Vec<Item> {
    let env = &ctx.env;
    let mut out = vec![];
    for e in catalog::entries() {
        let is_dev = e.section == "dev";
        if e.section.is_empty() || is_dev != dev {
            continue;
        }
        let paths: Vec<PathBuf> = e
            .expanded(env)
            .into_iter()
            .filter(|p| offerable(env, p) && !ctx.excluded(p))
            .collect();
        if paths.is_empty() {
            continue;
        }
        let category = if dev {
            Category::DevTools
        } else {
            Category::AppCaches
        };
        let rule = if dev {
            Rule::DevCache { key: e.key.clone() }
        } else {
            Rule::CacheCatalog { key: e.key.clone() }
        };
        let mut it = Item::new(paths[0].clone(), tr(&e.name), category, rule)
            .with_safety(e.safety())
            .section(section_title(&e.section))
            .icon(
                e.brand
                    .clone()
                    .map(|b| format!("brand:{b}"))
                    .unwrap_or_else(|| e.icon()),
            )
            .explain(e.key.clone())
            .detail(
                paths
                    .iter()
                    .map(|p| env.display(p))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        if e.empties_contents() {
            it = it.removal(Removal::TrashContents);
            it.paths.truncate(1);
        } else {
            it.paths = paths;
        }
        it.id = format!("catalog:{}", e.key);
        out.push(it);
    }
    out
}

/// Names a catalog entry already claims directly below the cache folder.
fn claimed_cache_names(env: &Env) -> Vec<String> {
    let mut v: Vec<String> = XDG_CACHE_NEVER.iter().map(|s| s.to_string()).collect();
    for (p, _) in catalog::allowlist(env) {
        if let Ok(rel) = p.strip_prefix(&env.cache) {
            if let Some(first) = rel.components().next() {
                v.push(first.as_os_str().to_string_lossy().into_owned());
            }
        }
    }
    v
}

/// Names apps' folders don't spell the way people know them.
const DISPLAY_NAMES: &[(&str, &str)] = &[
    ("google-chrome", "Google Chrome"),
    ("google-chrome-beta", "Google Chrome Beta"),
    ("chromium", "Chromium"),
    ("BraveSoftware", "Brave"),
    ("microsoft-edge", "Microsoft Edge"),
    ("Code", "Visual Studio Code"),
    ("Cursor", "Cursor"),
    ("VSCodium", "VSCodium"),
    ("discord", "Discord"),
    ("Slack", "Slack"),
    ("Signal", "Signal"),
    ("obsidian", "Obsidian"),
    ("spotify", "Spotify"),
    ("teams-for-linux", "Teams for Linux"),
    ("Element", "Element"),
    ("Postman", "Postman"),
    ("1Password", "1Password"),
    ("vivaldi", "Vivaldi"),
    ("opera", "Opera"),
];

pub fn pretty_name(raw: &str) -> String {
    if let Some((_, n)) = DISPLAY_NAMES.iter().find(|(k, _)| *k == raw) {
        return n.to_string();
    }
    let reverse_dns = raw.split('.').count() >= 3
        && raw.split('.').next().is_some_and(|f| {
            (2..=4).contains(&f.len()) && f.chars().all(|c| c.is_ascii_lowercase())
        });
    let base = if reverse_dns {
        raw.rsplit('.').next().unwrap_or(raw)
    } else {
        raw
    };
    let s = base.replace(['-', '_'], " ");
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => raw.to_string(),
    }
}

fn xdg_cache_items(ctx: &ScanContext) -> Vec<Item> {
    let env = &ctx.env;
    if !is_real_dir(&env.cache) || !env.cache.starts_with(&env.home) {
        return vec![];
    }
    let claimed = claimed_cache_names(env);
    children(&env.cache)
        .into_iter()
        .filter(|p| {
            let n = file_name(p);
            !claimed.iter().any(|c| c == &n) && !crate::fsutil::is_link(p) && !ctx.excluded(p)
        })
        .map(|p| {
            let n = file_name(&p);
            Item::new(
                p.clone(),
                pretty_name(&n),
                Category::AppCaches,
                Rule::XdgCacheEntry,
            )
            .with_safety(SafetyLevel::CheckFirst)
            .section(tr("App Caches"))
            .icon("folder-symbolic")
            .explain("xdg-cache")
            .detail(env.display(&p))
        })
        .collect()
}

/// Flatpak apps whose cache holds offline content.
const FLATPAK_CHECK_FIRST: &[&str] = &[
    "com.spotify.Client",
    "org.gnome.Evolution",
    "org.kde.kmail2",
    "com.valvesoftware.Steam",
];

fn catalog_claims_inside(env: &Env, dir: &Path) -> bool {
    catalog::allowlist(env)
        .iter()
        .any(|(p, _)| p.starts_with(dir))
}

fn flatpak_items(ctx: &ScanContext) -> Vec<Item> {
    let env = &ctx.env;
    let root = env.h(".var/app");
    let mut out = vec![];
    for app in child_dirs(&root) {
        let id = file_name(&app);
        let cache = app.join("cache");
        if !is_real_dir(&cache) || ctx.excluded(&cache) || catalog_claims_inside(env, &cache) {
            continue;
        }
        let safety = if FLATPAK_CHECK_FIRST.contains(&id.as_str()) {
            SafetyLevel::CheckFirst
        } else {
            SafetyLevel::Safe
        };
        out.push(
            Item::new(
                cache.clone(),
                crate::scan::apps::display_name_for_id(&id).unwrap_or_else(|| pretty_name(&id)),
                Category::AppCaches,
                Rule::FlatpakCache { app: id.clone() },
            )
            .with_safety(safety)
            .section(tr("App Caches"))
            .icon(format!("app:{id}"))
            .explain("flatpak-cache")
            .detail(env.display(&cache)),
        );
    }
    out
}

fn snap_cache_dirs(env: &Env, snap_dir: &Path) -> Vec<PathBuf> {
    let mut v = vec![];
    let common = snap_dir.join("common/.cache");
    if is_real_dir(&common) {
        v.push(common);
    }
    for rev in child_dirs(snap_dir) {
        let n = file_name(&rev);
        if n.chars().all(|c| c.is_ascii_digit()) && !n.is_empty() {
            let c = rev.join(".cache");
            if is_real_dir(&c) {
                v.push(c);
            }
        }
    }
    v.retain(|p| !catalog_claims_inside(env, p));
    v
}

fn snap_items(ctx: &ScanContext) -> Vec<Item> {
    let env = &ctx.env;
    let mut out = vec![];
    for snap in child_dirs(&env.h("snap")) {
        let name = file_name(&snap);
        let dirs: Vec<PathBuf> = snap_cache_dirs(env, &snap)
            .into_iter()
            .filter(|p| !ctx.excluded(p))
            .collect();
        if dirs.is_empty() {
            continue;
        }
        let mut it = Item::new(
            dirs[0].clone(),
            pretty_name(&name),
            Category::AppCaches,
            Rule::SnapCache { snap: name.clone() },
        )
        .with_safety(SafetyLevel::Safe)
        .section(tr("App Caches"))
        .icon(format!("app:{name}"))
        .explain("snap-cache")
        .detail(
            dirs.iter()
                .map(|p| env.display(p))
                .collect::<Vec<_>>()
                .join(", "),
        );
        it.paths = dirs;
        it.id = format!("snap-cache:{name}");
        out.push(it);
    }
    out
}

/// Roots that may hold Chromium/Electron data folders.
fn chromium_app_roots(env: &Env) -> Vec<PathBuf> {
    let mut parents = vec![env.config.clone()];
    for app in child_dirs(&env.h(".var/app")) {
        parents.push(app.join("config"));
    }
    let mut roots = vec![];
    for parent in parents {
        for a in child_dirs(&parent) {
            if file_name(&a).starts_with('.') {
                continue;
            }
            if has_chromium_marker(&a) {
                roots.push(a.clone());
                continue;
            }
            for b in child_dirs(&a) {
                if has_chromium_marker(&b) {
                    roots.push(b);
                }
            }
        }
    }
    roots
}

fn has_chromium_marker(dir: &Path) -> bool {
    CHROMIUM_DATA_MARKERS
        .iter()
        .any(|m| is_real_file(&dir.join(m)))
}

/// The HTTP cache layout Chromium writes, so a folder an app named "Cache"
/// for its own data is never mistaken for one.
fn has_chromium_http_layout(dir: &Path) -> bool {
    let d = if is_real_dir(&dir.join("Cache_Data")) {
        dir.join("Cache_Data")
    } else {
        dir.to_path_buf()
    };
    (is_real_file(&d.join("index")) && is_real_file(&d.join("data_0")))
        || is_real_file(&d.join("index-dir/the-real-index"))
}

fn chromium_cache_paths(root: &Path) -> Vec<PathBuf> {
    let mut profiles = vec![root.to_path_buf()];
    for c in child_dirs(root) {
        if is_real_file(&c.join("Preferences")) {
            profiles.push(c);
        }
    }
    let mut out = vec![];
    for p in profiles {
        for n in CHROMIUM_CACHE_NAMES {
            let c = p.join(n);
            if !is_real_dir(&c) {
                continue;
            }
            if *n == "Cache" && !has_chromium_http_layout(&c) {
                continue;
            }
            out.push(c);
        }
    }
    out
}

fn chromium_items(ctx: &ScanContext) -> Vec<Item> {
    let env = &ctx.env;
    let mut out = vec![];
    for root in chromium_app_roots(env) {
        let paths: Vec<PathBuf> = chromium_cache_paths(&root)
            .into_iter()
            .filter(|p| !ctx.excluded(p) && !catalog::allowlist(env).iter().any(|(a, _)| a == p))
            .collect();
        if paths.is_empty() {
            continue;
        }
        let rel = root
            .strip_prefix(&env.config)
            .map(|r| r.to_path_buf())
            .unwrap_or_else(|_| root.clone());
        let label = rel
            .components()
            .next()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .unwrap_or_default();
        let name = if root.starts_with(env.h(".var/app")) {
            let id = root
                .strip_prefix(env.h(".var/app"))
                .ok()
                .and_then(|r| r.components().next())
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .unwrap_or_default();
            crate::scan::apps::display_name_for_id(&id).unwrap_or_else(|| pretty_name(&id))
        } else {
            pretty_name(&label)
        };
        let mut it = Item::new(
            paths[0].clone(),
            name,
            Category::AppCaches,
            Rule::ChromiumCache,
        )
        .with_safety(SafetyLevel::Safe)
        .section(tr("App Caches"))
        .icon(
            crate::scan::apps::brand_for_name(&label)
                .map(|b| format!("brand:{b}"))
                .unwrap_or_else(|| "web-browser-symbolic".into()),
        )
        .explain("chromium-shape-cache")
        .detail(env.display(&root));
        it.id = format!("chromium:{}", root.display());
        it.paths = paths;
        out.push(it);
    }
    out
}

pub const UNFINISHED_EXTENSIONS: &[&str] = &["crdownload", "part", "partial", "opdownload"];

fn unfinished_items(ctx: &ScanContext) -> Vec<Item> {
    let env = &ctx.env;
    let downloads = env.user_dir("DOWNLOAD", "Downloads");
    let paths: Vec<PathBuf> = children(&downloads)
        .into_iter()
        .filter(|p| {
            is_real_file(p)
                && p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                    UNFINISHED_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str())
                })
                && !ctx.excluded(p)
        })
        .collect();
    if paths.is_empty() {
        return vec![];
    }
    let mut it = Item::new(
        paths[0].clone(),
        tr("Unfinished Downloads"),
        Category::AppCaches,
        Rule::UnfinishedDownload,
    )
    .with_safety(SafetyLevel::CheckFirst)
    .section(tr("System Junk"))
    .icon("folder-download-symbolic")
    .explain("unfinished-downloads")
    .detail(env.display(&downloads));
    it.id = "unfinished-downloads".into();
    it.paths = paths;
    vec![it]
}

fn crash_report_items(ctx: &ScanContext) -> Vec<Item> {
    if ctx.env.sandboxed {
        return vec![];
    }
    let uid = Env::uid();
    let paths: Vec<PathBuf> = children(Path::new("/var/crash"))
        .into_iter()
        .filter(|p| {
            p.extension().is_some_and(|e| e == "crash")
                && std::fs::symlink_metadata(p)
                    .map(|m| m.is_file() && m.uid() == uid)
                    .unwrap_or(false)
        })
        .collect();
    if paths.is_empty() {
        return vec![];
    }
    let mut it = Item::new(
        paths[0].clone(),
        tr("Crash Reports"),
        Category::AppCaches,
        Rule::CacheCatalog {
            key: "crash-reports".into(),
        },
    )
    .with_safety(SafetyLevel::Safe)
    .section(tr("System Junk"))
    .icon("dialog-warning-symbolic")
    .explain("crash-reports")
    .detail("/var/crash".to_string());
    it.id = "crash-reports".into();
    it.paths = paths;
    vec![it]
}

pub fn scan(ctx: &ScanContext, sink: Sink) {
    let mut items = catalog_items(ctx, false);
    items.extend(flatpak_items(ctx));
    items.extend(snap_items(ctx));
    items.extend(chromium_items(ctx));
    items.extend(xdg_cache_items(ctx));
    items.extend(unfinished_items(ctx));
    items.extend(crash_report_items(ctx));
    sized(items, sink);
    super::system::junk(ctx, sink);
}

// ---- gates ----

fn links_ok(path: &Path, ctx: &GateContext) -> Result<(), Refusal> {
    let base = link_base(path, &ctx.env, &[]).ok_or(Refusal::NotRecognized)?;
    refuse_links(path, base)
}

pub fn recheck_catalog(key: &str, path: &Path, ctx: &GateContext) -> Result<(), Refusal> {
    if key == "crash-reports" {
        let m = std::fs::symlink_metadata(path).map_err(|_| Refusal::Missing)?;
        let ok = path.parent() == Some(Path::new("/var/crash"))
            && path.extension().is_some_and(|e| e == "crash")
            && m.is_file()
            && m.uid() == Env::uid();
        return if ok {
            Ok(())
        } else {
            Err(Refusal::NotRecognized)
        };
    }
    let entry = catalog::get(key).ok_or(Refusal::NotRecognized)?;
    if !entry.expanded(&ctx.env).iter().any(|p| p == path) {
        return Err(Refusal::NotRecognized);
    }
    links_ok(path, ctx)
}

pub fn recheck_xdg(path: &Path, ctx: &GateContext) -> Result<(), Refusal> {
    let env = &ctx.env;
    if path.parent() != Some(env.cache.as_path()) || !env.cache.starts_with(&env.home) {
        return Err(Refusal::NotRecognized);
    }
    let n = file_name(path);
    if claimed_cache_names(env).contains(&n) {
        return Err(Refusal::NotRecognized);
    }
    links_ok(path, ctx)
}

pub fn recheck_flatpak(app: &str, path: &Path, ctx: &GateContext) -> Result<(), Refusal> {
    if app.is_empty() || app.contains('/') || path != ctx.env.h(".var/app").join(app).join("cache")
    {
        return Err(Refusal::NotRecognized);
    }
    links_ok(path, ctx)
}

pub fn recheck_snap(snap: &str, path: &Path, ctx: &GateContext) -> Result<(), Refusal> {
    let dir = ctx.env.h("snap").join(snap);
    if snap.is_empty()
        || snap.contains('/')
        || !snap_cache_dirs(&ctx.env, &dir).iter().any(|p| p == path)
    {
        return Err(Refusal::NotRecognized);
    }
    links_ok(path, ctx)
}

pub fn recheck_chromium(path: &Path, ctx: &GateContext) -> Result<(), Refusal> {
    let ok = chromium_app_roots(&ctx.env)
        .iter()
        .any(|root| chromium_cache_paths(root).iter().any(|p| p == path));
    if !ok {
        return Err(Refusal::NotRecognized);
    }
    // A running browser or Electron app keeps its cache files open; moving
    // them from under it helps nobody.
    if !ctx.in_use.readable || ctx.in_use.touches(path) {
        return Err(Refusal::InUse);
    }
    links_ok(path, ctx)
}

pub fn recheck_unfinished(path: &Path, ctx: &GateContext) -> Result<(), Refusal> {
    let downloads = ctx.env.user_dir("DOWNLOAD", "Downloads");
    let ext_ok = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| UNFINISHED_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()));
    if path.parent() != Some(downloads.as_path()) || !ext_ok || !is_real_file(path) {
        return Err(Refusal::NotRecognized);
    }
    if !ctx.in_use.readable || ctx.in_use.touches(path) {
        return Err(Refusal::InUse);
    }
    links_ok(path, ctx)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> (tempfile::TempDir, ScanContext) {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        (
            t,
            ScanContext {
                env,
                settings: Default::default(),
            },
        )
    }

    #[test]
    fn finds_catalog_xdg_flatpak_and_chromium_caches() {
        let (_t, c) = ctx();
        let env = &c.env;
        std::fs::create_dir_all(env.cache.join("thumbnails/normal")).unwrap();
        std::fs::write(env.cache.join("thumbnails/normal/x.png"), vec![0u8; 5000]).unwrap();
        std::fs::create_dir_all(env.cache.join("someapp")).unwrap();
        std::fs::write(env.cache.join("someapp/blob"), vec![0u8; 5000]).unwrap();
        std::fs::create_dir_all(env.cache.join("huggingface/hub")).unwrap();
        std::fs::write(env.cache.join("huggingface/hub/x"), vec![0u8; 5000]).unwrap();
        let fc = env.h(".var/app/org.example.App/cache");
        std::fs::create_dir_all(&fc).unwrap();
        std::fs::write(fc.join("f"), vec![0u8; 5000]).unwrap();
        let slack = env.config.join("Slack");
        std::fs::create_dir_all(slack.join("Cache/Cache_Data")).unwrap();
        std::fs::write(slack.join("Local State"), b"{}").unwrap();
        std::fs::write(slack.join("Cache/Cache_Data/index"), b"i").unwrap();
        std::fs::write(slack.join("Cache/Cache_Data/data_0"), vec![0u8; 5000]).unwrap();
        std::fs::create_dir_all(slack.join("GPUCache")).unwrap();
        std::fs::write(slack.join("GPUCache/x"), vec![0u8; 5000]).unwrap();
        // a folder named Cache without Chromium's layout is not offered
        let other = env.config.join("Other");
        std::fs::create_dir_all(other.join("Cache")).unwrap();
        std::fs::write(other.join("Local State"), b"{}").unwrap();
        std::fs::write(other.join("Cache/notes.db"), vec![0u8; 5000]).unwrap();

        let items = std::sync::Mutex::new(vec![]);
        scan(&c, &|i| items.lock().unwrap().push(i));
        let items = items.into_inner().unwrap();
        let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
        assert!(ids.contains(&"catalog:thumbnails"), "{ids:?}");
        assert!(items
            .iter()
            .any(|i| i.rule == Rule::XdgCacheEntry && i.path().ends_with("someapp")));
        assert!(!items.iter().any(|i| i.path().ends_with("huggingface")));
        assert!(items
            .iter()
            .any(|i| matches!(&i.rule, Rule::FlatpakCache { app } if app == "org.example.App")));
        let chromium: Vec<_> = items
            .iter()
            .filter(|i| i.rule == Rule::ChromiumCache)
            .collect();
        assert_eq!(chromium.len(), 1);
        assert_eq!(chromium[0].paths.len(), 2);
        assert!(!items
            .iter()
            .any(|i| i.paths.iter().any(|p| p.starts_with(&other))));

        // The gate accepts every offered path and refuses one swapped for a link.
        let g = GateContext::test(env);
        for i in &items {
            for p in &i.paths {
                crate::safety::recheck(i, p, &g).unwrap_or_else(|e| panic!("{p:?} {e:?}"));
            }
        }
        let gpu = slack.join("GPUCache");
        std::fs::remove_dir_all(&gpu).unwrap();
        std::os::unix::fs::symlink(env.h("Documents"), &gpu).unwrap();
        assert!(recheck_chromium(&gpu, &g).is_err());
    }
}
