//! App Uninstaller: installed apps from desktop entries (deb, Flatpak, Snap,
//! AppImage and apps in your own folders), and the leftovers matched to each.
//!
//! Matching is strict: a leftover is a folder or file named exactly after one
//! of the app's own names (desktop id, Flatpak id, Snap name, package name,
//! window class, program name). A name another installed app also answers to is
//! held back, unticked, and marked "Kept, still used by".

use super::{ScanContext, Sink};
use crate::env::Env;
use crate::fsutil::{child_dirs, children, disk_size, file_name, is_real_dir, is_real_file, which};
use crate::i18n::{fill, tr};
use crate::model::{Category, Item, Removal, Rule};
use crate::process::run_ok;
use crate::safety::{refuse_links, GateContext, Refusal, SafetyLevel};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    Deb {
        package: String,
        source_package: String,
    },
    Flatpak {
        id: String,
        system: bool,
    },
    Snap {
        name: String,
    },
    AppImage {
        file: PathBuf,
    },
    Local {
        bundle: Vec<PathBuf>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct App {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    pub desktop_file: PathBuf,
    pub exec: String,
    pub wm_class: Option<String>,
    pub source: Source,
    pub size: u64,
}

impl App {
    /// Every name this app answers to, lower-cased, for leftover matching.
    pub fn names(&self) -> Vec<String> {
        let mut v = vec![];
        let stem = self.id.trim_end_matches(".desktop").to_string();
        v.push(stem.clone());
        if let Some((a, _)) = stem.split_once('_') {
            v.push(a.to_string()); // snap desktop ids: firefox_firefox
        }
        if let Some(w) = &self.wm_class {
            v.push(w.clone());
        }
        if let Some(b) = exec_program(&self.exec).and_then(|p| {
            Path::new(&p)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
        }) {
            if !b.to_lowercase().ends_with(".appimage") && !is_wrapper(&b) {
                v.push(b);
            }
        }
        v.push(self.name.clone());
        match &self.source {
            Source::Deb { package, .. } => v.push(package.clone()),
            Source::Flatpak { id, .. } => v.push(id.clone()),
            Source::Snap { name } => v.push(name.clone()),
            Source::AppImage { .. } | Source::Local { .. } => {}
        }
        let mut out: Vec<String> = v
            .into_iter()
            .map(|s| s.to_lowercase())
            .filter(|s| s.len() >= 3 && !GENERIC_NAMES.contains(&s.as_str()))
            .collect();
        out.sort();
        out.dedup();
        out
    }

    pub fn kind_label(&self) -> String {
        match &self.source {
            Source::Deb { .. } => tr("APT package"),
            Source::Flatpak { .. } => "Flatpak".into(),
            Source::Snap { .. } => "Snap".into(),
            Source::AppImage { .. } => "AppImage".into(),
            Source::Local { .. } => tr("Installed in your folders"),
        }
    }

    /// How the app itself is removed.
    pub fn removal(&self) -> Option<Removal> {
        match &self.source {
            Source::Deb { package, .. } => Some(Removal::Helper {
                action: "apt-remove".into(),
                arg: package.clone(),
            }),
            Source::Flatpak { id, system } => Some(Removal::Command {
                argv: vec![
                    "flatpak".into(),
                    "uninstall".into(),
                    "--noninteractive".into(),
                    "-y".into(),
                    if *system {
                        "--system".into()
                    } else {
                        "--user".into()
                    },
                    id.clone(),
                ],
            }),
            Source::Snap { name } => Some(Removal::Helper {
                action: "snap-remove".into(),
                arg: name.clone(),
            }),
            Source::AppImage { .. } | Source::Local { .. } => Some(Removal::Trash),
        }
    }

    pub fn bundle_paths(&self, env: &Env) -> Vec<PathBuf> {
        let user_desktop = self
            .desktop_file
            .starts_with(&env.home)
            .then(|| self.desktop_file.clone());
        match &self.source {
            Source::AppImage { file } => {
                std::iter::once(file.clone()).chain(user_desktop).collect()
            }
            Source::Local { bundle } => bundle.iter().cloned().chain(user_desktop).collect(),
            Source::Deb { .. } | Source::Flatpak { .. } | Source::Snap { .. } => vec![],
        }
    }
}

/// Names too generic to ever count as a match.
pub const GENERIC_NAMES: &[&str] = &[
    "gtk-2.0",
    "gtk-3.0",
    "gtk-4.0",
    "dconf",
    "pulse",
    "systemd",
    "autostart",
    "fontconfig",
    "menus",
    "mimeapps.list",
    "user-dirs.dirs",
    "ibus",
    "gnome-session",
    "applications",
    "icons",
    "fonts",
    "themes",
    "trash",
    "recently-used.xbel",
    "keyrings",
    "flatpak",
    "snap",
    "nautilus",
    "gnome-shell",
    "evolution",
    "tracker",
    "tracker3",
    "gvfs-metadata",
    "session",
    "sessions",
    "settings",
    "help",
    "files",
    "terminal",
    "text editor",
    "app",
    "application",
    "electron",
    "java",
    "python",
    "python3",
    "node",
    "env",
    "bash",
    "sh",
    "chrome",
    "browser",
    "mozilla",
    "config",
    "data",
    "cache",
    "share",
    "local",
    "state",
    "bin",
    "lib",
    "desktop",
    "documents",
    "downloads",
    "music",
    "pictures",
    "videos",
    "public",
    "templates",
    "update",
    "updater",
    "launcher",
    "wine",
    "steam",
    "x11",
    "xorg",
    "xdg",
    "gnome",
    "kde",
    "plasma",
    "vlc",
    "user",
    "default",
    "common",
];

/// Core desktop packages never offered for removal.
const PROTECTED_PACKAGES: &[&str] = &[
    "gnome-shell",
    "gnome-control-center",
    "gnome-session",
    "gnome-settings-daemon",
    "nautilus",
    "gdm3",
    "ubuntu-session",
    "gnome-terminal",
    "ptyxis",
    "xdg-desktop-portal",
    "yelp",
    "software-properties-gtk",
    "update-manager",
    "gnome-software",
    "snap-store",
    "apport-gtk",
    "gnome-initial-setup",
    "gnome-system-monitor",
    "gnome-disk-utility",
    "gnome-keyring",
    "seahorse",
    "network-manager-gnome",
    "gnome-shell-extension-prefs",
    "gnome-shell-extension-manager",
    "xwayland",
    "pkexec",
    "policykit-1",
    "plymouth",
    "language-selector-gnome",
    "im-config",
    "ibus",
];

static REGISTRY: Mutex<Vec<App>> = Mutex::new(Vec::new());
/// Apps already removed whose leftovers are being reviewed in this process
/// (from the deleted-app watcher). The gate looks them up here.
static REMOVED: Mutex<Vec<App>> = Mutex::new(Vec::new());

/// Whether an app's own files are gone from disk: its desktop entry, and for
/// an AppImage or a local app the file or folder itself. An app merely
/// missing from a listing (a package query that failed) is not gone.
pub fn files_gone(app: &App) -> bool {
    let missing = |p: &Path| !p.as_os_str().is_empty() && !crate::fsutil::exists_no_follow(p);
    let entry_gone = app.desktop_file.as_os_str().is_empty() || missing(&app.desktop_file);
    match &app.source {
        Source::AppImage { file } => missing(file) && entry_gone,
        Source::Local { bundle } => bundle.iter().all(|b| missing(b)) && entry_gone,
        Source::Deb { .. } | Source::Flatpak { .. } | Source::Snap { .. } => {
            missing(&app.desktop_file)
        }
    }
}

/// Remember a removed app for the review of its leftovers.
pub fn remember_removed(app: &App) {
    let mut r = REMOVED.lock().unwrap_or_else(|e| e.into_inner());
    r.retain(|a| a.id != app.id);
    r.push(app.clone());
}

fn removed_app(app_id: &str) -> Option<App> {
    REMOVED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|a| a.id == app_id)
        .cloned()
}

pub fn desktop_dirs(env: &Env) -> Vec<PathBuf> {
    let mut v = vec![env.data.join("applications")];
    if !env.sandboxed {
        let dirs =
            std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
        for d in dirs.split(':').filter(|d| !d.is_empty()) {
            v.push(PathBuf::from(d).join("applications"));
        }
        for extra in [
            "/var/lib/flatpak/exports/share/applications",
            "/var/lib/snapd/desktop/applications",
            "/usr/share/applications",
            "/usr/local/share/applications",
        ] {
            v.push(PathBuf::from(extra));
        }
    }
    v.push(env.data.join("flatpak/exports/share/applications"));
    let mut seen = vec![];
    v.retain(|p| {
        let c = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
        let fresh = !seen.contains(&c);
        seen.push(c);
        fresh && p.is_dir()
    });
    v
}

/// Parse the [Desktop Entry] group of a .desktop file.
pub fn parse_desktop(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut in_entry = false;
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            in_entry = l == "[Desktop Entry]";
            continue;
        }
        if !in_entry || l.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = l.split_once('=') {
            map.entry(k.trim().to_string())
                .or_insert_with(|| v.trim().to_string());
        }
    }
    map
}

/// Programs that start other programs: an interpreter, a shell, a launcher.
/// Their name says nothing about which app runs.
const WRAPPERS: &[&str] = &[
    "env",
    "sh",
    "bash",
    "dash",
    "zsh",
    "perl",
    "ruby",
    "node",
    "nodejs",
    "java",
    "mono",
    "gjs",
    "electron",
    "wine",
    "pkexec",
    "sudo",
    "flatpak",
    "snap",
    "bwrap",
    "firejail",
    "xdg-open",
    "gtk-launch",
    "dbus-launch",
    "dbus-run-session",
    "nice",
    "ionice",
    "taskset",
    "gamemoderun",
    "prime-run",
];

pub fn is_wrapper(program: &str) -> bool {
    let b = program.to_lowercase();
    WRAPPERS.contains(&b.as_str())
        || b.strip_prefix("python")
            .is_some_and(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

/// The program an Exec line starts (first word, quotes removed, `env` skipped).
pub fn exec_program(exec: &str) -> Option<String> {
    exec_words(exec).into_iter().next()
}

/// The words of an Exec line, quotes removed, a leading `env` and its
/// settings skipped.
pub fn exec_words(exec: &str) -> Vec<String> {
    let mut words = vec![];
    let mut cur = String::new();
    let mut quoted = false;
    for c in exec.chars() {
        match c {
            '"' => quoted = !quoted,
            ' ' if !quoted => {
                if !cur.is_empty() {
                    words.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    let mut it = words.into_iter().peekable();
    if it.peek().is_some_and(|w| w == "env" || w.ends_with("/env")) {
        it.next();
        while it
            .peek()
            .is_some_and(|w| w.contains('=') || w.starts_with('-'))
        {
            it.next();
        }
    }
    it.collect()
}

fn dpkg_owners(files: &[PathBuf]) -> HashMap<PathBuf, String> {
    let mut map = HashMap::new();
    if files.is_empty() || which("dpkg-query").is_none() {
        return map;
    }
    for chunk in files.chunks(200) {
        let mut argv = vec!["dpkg-query".to_string(), "-S".to_string()];
        argv.extend(chunk.iter().map(|p| p.to_string_lossy().into_owned()));
        let Ok(o) = crate::process::run(&argv, std::time::Duration::from_secs(30)) else {
            continue;
        };
        for l in o.stdout.lines() {
            if let Some((pkgs, path)) = l.split_once(": ") {
                let pkg = pkgs
                    .split(',')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .split(':')
                    .next()
                    .unwrap_or("")
                    .to_string();
                map.insert(PathBuf::from(path.trim()), pkg);
            }
        }
    }
    map
}

#[derive(Default, Clone)]
struct DebInfo {
    source: String,
    priority: String,
    essential: bool,
    size_kb: u64,
}

fn deb_info(pkgs: &[String]) -> HashMap<String, DebInfo> {
    let mut map = HashMap::new();
    if pkgs.is_empty() {
        return map;
    }
    let mut argv = vec![
        "dpkg-query".to_string(),
        "-W".to_string(),
        "-f=${Package}\t${source:Package}\t${Priority}\t${Essential}\t${Installed-Size}\n"
            .to_string(),
    ];
    argv.extend(pkgs.iter().cloned());
    if let Ok(o) = crate::process::run(&argv, std::time::Duration::from_secs(30)) {
        for l in o.stdout.lines() {
            let c: Vec<&str> = l.split('\t').collect();
            if c.len() >= 5 {
                map.insert(
                    c[0].to_string(),
                    DebInfo {
                        source: c[1].to_string(),
                        priority: c[2].to_string(),
                        essential: c[3] == "yes",
                        size_kb: c[4].parse().unwrap_or(0),
                    },
                );
            }
        }
    }
    map
}

fn flatpak_sizes() -> HashMap<String, u64> {
    let mut m = HashMap::new();
    if let Some(out) = run_ok(
        &["flatpak", "list", "--app", "--columns=application,size"],
        20,
    ) {
        for l in out.lines() {
            if let Some((id, size)) = l.split_once('\t') {
                m.insert(
                    id.trim().to_string(),
                    crate::scan::system::parse_human_size(&size.replace(['\u{a0}', ' '], ""))
                        .unwrap_or(0),
                );
            }
        }
    }
    m
}

fn snap_size(name: &str) -> u64 {
    children(Path::new("/var/lib/snapd/snaps"))
        .iter()
        .filter(|p| {
            file_name(p).starts_with(&format!("{name}_"))
                && p.extension().is_some_and(|e| e == "snap")
        })
        .map(|p| disk_size(p))
        .sum()
}

/// The folders added in Settings that may be used: never home, above it, a
/// hidden folder in it, or a protected one (see `is_usable_app_folder`).
fn usable_extra(env: &Env, extra: &[PathBuf]) -> Vec<PathBuf> {
    extra
        .iter()
        .filter(|p| crate::safety::is_usable_app_folder(p, env))
        .cloned()
        .collect()
}

/// Folders apps may sit in as single files or folders: ~/Applications, the
/// folders added in Settings, and an Applications folder at the top of a drive.
pub fn app_folders(env: &Env, extra: &[PathBuf]) -> Vec<PathBuf> {
    let mut v = vec![
        env.h("Applications"),
        env.h("Apps"),
        env.h(".local/bin"),
        env.h("AppImages"),
    ];
    v.extend(usable_extra(env, extra));
    if !env.sandboxed {
        for media in ["/media", "/run/media"] {
            for user in child_dirs(Path::new(media)) {
                for drive in child_dirs(&user) {
                    v.push(drive.join("Applications"));
                }
            }
        }
    }
    v.retain(|p| is_real_dir(p));
    v
}

fn is_appimage(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("appimage"))
}

/// Discover installed apps.
pub fn discover(env: &Env, extra_folders: &[PathBuf]) -> Vec<App> {
    let mut apps: Vec<App> = vec![];
    let mut system_desktops = vec![];
    let mut seen_ids = std::collections::HashSet::new();
    for dir in desktop_dirs(env) {
        for f in children(&dir) {
            if f.extension().is_none_or(|e| e != "desktop") {
                continue;
            }
            let id = file_name(&f);
            if !seen_ids.insert(id.clone()) {
                continue; // a user copy shadows the system one
            }
            let Ok(text) = std::fs::read_to_string(&f) else {
                continue;
            };
            let d = parse_desktop(&text);
            if d.get("Type").map(|s| s.as_str()) != Some("Application")
                || d.get("NoDisplay").is_some_and(|v| v == "true")
                || d.get("Hidden").is_some_and(|v| v == "true")
                || d.contains_key("OnlyShowIn")
            {
                continue;
            }
            let exec = d.get("Exec").cloned().unwrap_or_default();
            let name = d
                .get("Name")
                .cloned()
                .unwrap_or_else(|| id.trim_end_matches(".desktop").to_string());
            if id
                .to_lowercase()
                .starts_with(crate::integration::APP_ID_LOWER)
                || id == "purge.desktop"
            {
                continue;
            }
            let fs = f.to_string_lossy();
            let program = exec_program(&exec).unwrap_or_default();
            let source = if let Some(fid) = d.get("X-Flatpak") {
                Source::Flatpak {
                    id: fid.clone(),
                    system: !fs.starts_with(&*env.home.to_string_lossy()),
                }
            } else if fs.contains("/snapd/desktop/") {
                let n = d
                    .get("X-SnapInstanceName")
                    .cloned()
                    .unwrap_or_else(|| id.split('_').next().unwrap_or("").to_string());
                Source::Snap { name: n }
            } else if is_appimage(Path::new(&program)) && Path::new(&program).is_absolute() {
                Source::AppImage {
                    file: PathBuf::from(&program),
                }
            } else if f.starts_with(&env.home) {
                let prog = PathBuf::from(&program);
                let bundle = if prog.is_absolute() && env.is_in_home(&prog) {
                    local_bundle(env, &prog, extra_folders)
                } else {
                    vec![]
                };
                if bundle.is_empty() {
                    // A user desktop entry for a system app: not an app of its own.
                    continue;
                }
                Source::Local { bundle }
            } else {
                system_desktops.push(apps.len());
                Source::Deb {
                    package: String::new(),
                    source_package: String::new(),
                }
            };
            apps.push(App {
                id,
                name,
                icon: d.get("Icon").cloned(),
                desktop_file: f.clone(),
                exec,
                wm_class: d.get("StartupWMClass").cloned(),
                source,
                size: 0,
            });
        }
    }
    // deb packages for system desktop files
    if !system_desktops.is_empty() {
        let files: Vec<PathBuf> = system_desktops
            .iter()
            .map(|i| {
                std::fs::canonicalize(&apps[*i].desktop_file)
                    .unwrap_or_else(|_| apps[*i].desktop_file.clone())
            })
            .collect();
        let owners = dpkg_owners(&files);
        let pkgs: Vec<String> = owners
            .values()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let info = deb_info(&pkgs);
        let mut drop = vec![];
        for (k, i) in system_desktops.iter().enumerate() {
            match owners.get(&files[k]) {
                Some(pkg) => {
                    let inf = info.get(pkg).cloned().unwrap_or_default();
                    if inf.essential
                        || inf.priority == "required"
                        || inf.priority == "important"
                        || PROTECTED_PACKAGES.contains(&pkg.as_str())
                    {
                        drop.push(*i);
                        continue;
                    }
                    apps[*i].size = inf.size_kb * 1024;
                    apps[*i].source = Source::Deb {
                        package: pkg.clone(),
                        source_package: if inf.source.is_empty() {
                            pkg.clone()
                        } else {
                            inf.source.clone()
                        },
                    };
                }
                None => drop.push(*i),
            }
        }
        let mut idx = 0;
        apps.retain(|_| {
            let keep = !drop.contains(&idx);
            idx += 1;
            keep
        });
    }
    // AppImages without a desktop entry
    for folder in app_folders(env, extra_folders) {
        for f in children(&folder) {
            if is_appimage(&f)
                && is_real_file(&f)
                && !apps
                    .iter()
                    .any(|a| matches!(&a.source, Source::AppImage { file } if file == &f))
            {
                let stem = f
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let name = stem.split(['-', '_']).next().unwrap_or(&stem).to_string();
                apps.push(App {
                    id: format!("appimage:{}", f.display()),
                    name,
                    icon: None,
                    desktop_file: PathBuf::new(),
                    exec: f.to_string_lossy().into_owned(),
                    wm_class: None,
                    source: Source::AppImage { file: f.clone() },
                    size: 0,
                });
            }
        }
    }
    let fsizes = if apps
        .iter()
        .any(|a| matches!(a.source, Source::Flatpak { .. }))
    {
        flatpak_sizes()
    } else {
        HashMap::new()
    };
    for a in apps.iter_mut() {
        match &a.source {
            Source::Flatpak { id, .. } => a.size = fsizes.get(id).copied().unwrap_or(0),
            Source::Snap { name } => a.size = snap_size(name),
            Source::AppImage { file } => a.size = disk_size(file),
            Source::Local { bundle } => a.size = bundle.iter().map(|b| disk_size(b)).sum(),
            Source::Deb { .. } => {}
        }
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    *REGISTRY.lock().unwrap_or_else(|e| e.into_inner()) = apps.clone();
    apps
}

/// For an app run from a file in the home folder: its own folder when it has
/// one (under ~/Applications, ~/opt, ~/.local/opt or an added app folder), or
/// the program file itself when it sits in an app folder.
fn local_bundle(env: &Env, prog: &Path, extra: &[PathBuf]) -> Vec<PathBuf> {
    let mut parents: Vec<PathBuf> = vec![
        env.h("Applications"),
        env.h("opt"),
        env.h(".local/opt"),
        env.h("Apps"),
    ];
    parents.extend(usable_extra(env, extra));
    for p in parents {
        if let Ok(rel) = prog.strip_prefix(&p) {
            let first = rel.components().next().map(|c| p.join(c));
            if let Some(top) = first {
                let ok = (is_real_dir(&top) || is_real_file(&top))
                    && !crate::fsutil::is_link(&top)
                    && !file_name(&top).starts_with('.')
                    && !crate::safety::is_protected(&top, env);
                if ok {
                    return vec![top];
                }
            }
        }
    }
    vec![]
}

/// Display name of an installed app by Flatpak id or desktop id, from the last discovery.
pub fn display_name_for_id(id: &str) -> Option<String> {
    let reg = REGISTRY.lock().ok()?;
    reg.iter()
        .find(|a| {
            a.id.trim_end_matches(".desktop") == id
                || matches!(&a.source, Source::Flatpak { id: f, .. } if f == id)
                || matches!(&a.source, Source::Snap { name } if name == id)
        })
        .map(|a| a.name.clone())
}

pub fn registry() -> Vec<App> {
    REGISTRY.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn find_app(env: &Env, extra: &[PathBuf], app_id: &str) -> Option<App> {
    if let Some(a) = registry().into_iter().find(|a| a.id == app_id) {
        return Some(a);
    }
    discover(env, extra).into_iter().find(|a| a.id == app_id)
}

/// Brand icon slug for a folder or app name, when one is bundled.
pub fn brand_for_name(name: &str) -> Option<&'static str> {
    let n = name.to_lowercase();
    let table: &[(&str, &str)] = &[
        ("slack", "slack"),
        ("discord", "discord"),
        ("code", "vscodium"),
        ("cursor", "cursor"),
        ("signal", "signal"),
        ("google-chrome", "googlechrome"),
        ("chromium", "chromium"),
        ("brave", "brave"),
        ("microsoft-edge", "microsoftedge"),
        ("vivaldi", "vivaldi"),
        ("opera", "opera"),
        ("obsidian", "obsidian"),
        ("spotify", "spotify"),
        ("postman", "postman"),
        ("element", "element"),
        ("teams", "microsoftteams"),
        ("1password", "1password"),
        ("zoom", "zoom"),
        ("telegram", "telegram"),
        ("whatsapp", "whatsapp"),
        ("notion", "notion"),
        ("figma", "figma"),
        ("insomnia", "insomnia"),
        ("vscodium", "vscodium"),
        ("mattermost", "mattermost"),
        ("skype", "skype"),
        ("steam", "steam"),
    ];
    table.iter().find(|(k, _)| n.contains(k)).map(|(_, v)| *v)
}

// ---- running apps ----

/// Whether a process is this app. An app started through an interpreter or a
/// launcher (`python3 /usr/share/x/x.py`, `sh -c …`) is known by its script,
/// never by the interpreter's name, so other scripts are left alone.
pub fn process_matches(app: &App, p: &crate::process::ProcInfo) -> bool {
    let exe = p
        .exe
        .as_ref()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    match &app.source {
        Source::Flatpak { id, .. } => {
            p.cmdline.iter().any(|a| a == id) && (p.comm == "bwrap" || exe.contains("/app/"))
                || exe.starts_with(&format!("/var/lib/flatpak/app/{id}/"))
        }
        Source::Snap { name } => exe.starts_with(&format!("/snap/{name}/")),
        Source::AppImage { file } => {
            p.cmdline.first().is_some_and(|c| Path::new(c) == file)
                || exe.contains(&format!(
                    ".mount_{}",
                    file_name(file).chars().take(6).collect::<String>()
                ))
        }
        Source::Local { bundle } => bundle
            .iter()
            .any(|b| p.exe.as_ref().is_some_and(|e| e.starts_with(b))),
        Source::Deb { .. } => {
            let words = exec_words(&app.exec);
            let Some(prog) = words.first() else {
                return false;
            };
            let base = Path::new(prog)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            if base.is_empty() {
                return false;
            }
            if is_wrapper(&base) {
                // The script it runs, by its absolute path; without one, Purge
                // can't tell this app's processes apart and matches none.
                let Some(script) = words[1..]
                    .iter()
                    .find(|w| !w.starts_with('-') && !w.starts_with('%') && w.starts_with('/'))
                else {
                    return false;
                };
                return p.cmdline.iter().skip(1).any(|a| a == script);
            }
            p.comm == base.chars().take(15).collect::<String>()
                || p.exe
                    .as_ref()
                    .is_some_and(|e| e.file_name().is_some_and(|f| f.to_string_lossy() == base))
        }
    }
}

/// Process ids of the app, if it runs.
pub fn running_pids(app: &App) -> Vec<i32> {
    let me = std::process::id() as i32;
    crate::process::processes()
        .iter()
        .filter(|p| p.pid != me && process_matches(app, p))
        .map(|p| p.pid)
        .collect()
}

/// Ask a running app to quit, gracefully only. True when it is no longer running.
pub fn quit_app(app: &App) -> bool {
    let pids = running_pids(app);
    if pids.is_empty() {
        return true;
    }
    // SIGTERM only: an app gets to save and close. (`flatpak kill` would
    // send SIGKILL, so it isn't used.)
    pids.iter()
        .all(|p| crate::process::quit_gracefully(*p, std::time::Duration::from_secs(8)))
}

// ---- leftovers ----

/// Folders leftovers are looked for in, as (root, kind).
pub fn leftover_roots(env: &Env) -> Vec<PathBuf> {
    vec![
        env.config.clone(),
        env.data.clone(),
        env.cache.clone(),
        env.state.clone(),
    ]
}

pub struct Leftover {
    pub path: PathBuf,
    pub matched: String,
    pub hidden_home: bool,
    pub kept_by: Option<String>,
}

fn name_matches(entry: &str, names: &[String]) -> Option<String> {
    let e = entry.to_lowercase();
    let e = e
        .trim_end_matches(".desktop")
        .trim_end_matches(".conf")
        .trim_end_matches(".json")
        .trim_end_matches(".ini")
        .to_string();
    names.iter().find(|n| **n == e).cloned()
}

/// Leftovers of `app`, with names other installed apps share held back.
pub fn leftovers_for(env: &Env, app: &App, others: &[App]) -> Vec<Leftover> {
    let names = app.names();
    let mut out: Vec<Leftover> = vec![];
    let claimed_by = |matched: &str| -> Option<String> {
        others
            .iter()
            .filter(|o| o.id != app.id)
            .find(|o| o.names().iter().any(|n| n == matched))
            .map(|o| o.name.clone())
    };
    let mut push = |path: PathBuf, matched: String, hidden_home: bool| {
        if out.iter().any(|l| l.path == path) || crate::safety::is_protected(&path, env) {
            return;
        }
        let kept_by = claimed_by(&matched);
        out.push(Leftover {
            path,
            matched,
            hidden_home,
            kept_by,
        });
    };
    match &app.source {
        Source::Flatpak { id, .. } => {
            let p = env.h(".var/app").join(id);
            if is_real_dir(&p) {
                push(p, id.to_lowercase(), false);
            }
        }
        Source::Snap { name } => {
            let p = env.h("snap").join(name);
            if is_real_dir(&p) {
                push(p, name.to_lowercase(), false);
            }
        }
        Source::Deb { .. } | Source::AppImage { .. } | Source::Local { .. } => {}
    }
    for root in leftover_roots(env) {
        for c in children(&root) {
            if crate::fsutil::is_link(&c) {
                continue;
            }
            if let Some(m) = name_matches(&file_name(&c), &names) {
                push(c, m, false);
            }
        }
    }
    for c in children(&env.home) {
        let n = file_name(&c);
        if let Some(rest) = n.strip_prefix('.') {
            if crate::fsutil::is_link(&c) {
                continue;
            }
            if let Some(m) = name_matches(rest, &names) {
                push(c, m, true);
            }
        }
    }
    let stem = app.id.trim_end_matches(".desktop");
    for f in [
        env.config.join("autostart").join(format!("{stem}.desktop")),
        env.data
            .join("applications")
            .join(format!("{stem}.desktop")),
    ] {
        if is_real_file(&f) && f != app.desktop_file {
            push(f, stem.to_lowercase(), false);
        }
    }
    if let Some(icon) = app
        .icon
        .as_ref()
        .filter(|i| !i.contains('/') && i.len() >= 3)
    {
        for size in child_dirs(&env.data.join("icons/hicolor")) {
            for f in children(&size.join("apps")) {
                if f.file_stem().is_some_and(|s| s.to_string_lossy() == *icon) && is_real_file(&f) {
                    push(f, icon.to_lowercase(), false);
                }
            }
        }
    }
    out
}

fn app_item(env: &Env, app: &App, running: bool) -> Item {
    let bundle = app.bundle_paths(env);
    let path = bundle
        .first()
        .cloned()
        .unwrap_or_else(|| app.desktop_file.clone());
    let mut it = Item::new(
        path,
        app.name.clone(),
        Category::Apps,
        Rule::App {
            app_id: app.id.clone(),
        },
    )
    .with_safety(SafetyLevel::CheckFirst)
    .section(app.name.clone())
    .icon(
        app.icon
            .clone()
            .map(|i| format!("app:{i}"))
            .unwrap_or_else(|| "application-x-executable-symbolic".into()),
    )
    .detail(app.kind_label());
    it.paths = bundle;
    it.id = format!("app:{}", app.id);
    it.size = app.size;
    if let Some(r) = app.removal() {
        it = it.removal(r);
    }
    if running {
        it.note = Some(tr("Running. Purge will ask it to quit first."));
    }
    it
}

/// The review list for uninstalling `app`: the app first, then each leftover.
pub fn uninstall_plan(env: &Env, app: &App, others: &[App]) -> Vec<Item> {
    let mut items = vec![app_item(env, app, !running_pids(app).is_empty())];
    for l in leftovers_for(env, app, others) {
        let mut it = Item::new(
            l.path.clone(),
            file_name(&l.path),
            Category::Apps,
            Rule::AppLeftover {
                app_id: app.id.clone(),
            },
        )
        .with_safety(SafetyLevel::CheckFirst)
        .section(app.name.clone())
        .icon(if is_real_dir(&l.path) {
            "folder-symbolic"
        } else {
            "text-x-generic-symbolic"
        })
        .detail(env.display(&l.path));
        it.size = disk_size(&l.path);
        it.modified = crate::fsutil::mtime(&l.path);
        if let Some(other) = &l.kept_by {
            it.preselected = false;
            it.note = Some(fill(&tr("Kept, still used by {app}"), &[("app", other)]));
        } else if l.hidden_home {
            it.preselected = false;
            it.note = Some(tr(
                "A hidden folder in your home folder that may hold the app's settings.",
            ));
        }
        items.push(it);
    }
    items
}

/// Installed apps as Items (one per app, size = app + matched leftovers).
pub fn scan_installed(ctx: &ScanContext, sink: Sink) {
    let env = &ctx.env;
    let apps = discover(env, &ctx.settings.app_folders);
    use rayon::prelude::*;
    apps.par_iter().for_each(|app| {
        let leftovers: u64 = leftovers_for(env, app, &apps).iter().filter(|l| l.kept_by.is_none()).map(|l| disk_size(&l.path)).sum();
        let mut it = app_item(env, app, false);
        it.size += leftovers;
        if let Source::Deb { source_package, package } = &app.source {
            let siblings = apps.iter().filter(|o| matches!(&o.source, Source::Deb { source_package: s, .. } if s == source_package)).count();
            if siblings > 1 {
                it.labels.push(format!("suite:{source_package}"));
            }
            it.labels.push(format!("package:{package}"));
        }
        sink(it);
    });
}

// ---- gates ----

pub fn recheck_app(app_id: &str, path: &Path, ctx: &GateContext) -> Result<(), Refusal> {
    let env = &ctx.env;
    let app = find_app(env, &ctx.app_folders, app_id).ok_or(Refusal::NotRecognized)?;
    if !app.bundle_paths(env).iter().any(|p| p == path) {
        return Err(Refusal::NotRecognized);
    }
    if !running_pids(&app).is_empty() {
        return Err(Refusal::Running(app.name.clone()));
    }
    let base = if path.starts_with(&env.home) {
        env.home.clone()
    } else {
        app_folders(env, &ctx.app_folders)
            .into_iter()
            .find(|f| path.starts_with(f))
            .ok_or(Refusal::NotRecognized)?
    };
    refuse_links(path, &base)
}

pub fn recheck_leftover(app_id: &str, path: &Path, ctx: &GateContext) -> Result<(), Refusal> {
    let env = &ctx.env;
    let app = registry()
        .into_iter()
        .find(|a| a.id == app_id)
        .or_else(|| removed_app(app_id))
        .or_else(|| crate::scan::leftovers::handoff_app(env, app_id))
        .ok_or(Refusal::NotRecognized)?;
    let others: Vec<App> = registry().into_iter().filter(|a| a.id != app_id).collect();
    let l = leftovers_for(env, &app, &others)
        .into_iter()
        .find(|l| l.path == path)
        .ok_or(Refusal::NotRecognized)?;
    let _ = l;
    if !ctx.in_use.readable || ctx.in_use.touches(path) {
        return Err(Refusal::InUse);
    }
    refuse_links(path, &env.home)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_parsing() {
        assert_eq!(
            exec_program("env FOO=1 /opt/x/bin/x %U").as_deref(),
            Some("/opt/x/bin/x")
        );
        assert_eq!(
            exec_program("\"/home/u/Apps/My App.AppImage\" --no-sandbox").as_deref(),
            Some("/home/u/Apps/My App.AppImage")
        );
        let d = parse_desktop(
            "[Desktop Entry]\nName=Foo\nName[de]=Fu\nExec=foo\n[Desktop Action new]\nName=Bar\n",
        );
        assert_eq!(d.get("Name").map(|s| s.as_str()), Some("Foo"));
    }

    fn proc(pid: i32, comm: &str, exe: &str, cmdline: &[&str]) -> crate::process::ProcInfo {
        crate::process::ProcInfo {
            pid,
            exe: Some(PathBuf::from(exe)),
            comm: comm.into(),
            cmdline: cmdline.iter().map(|s| s.to_string()).collect(),
            cwd: None,
        }
    }

    fn deb_app(exec: &str) -> App {
        App {
            id: "foo.desktop".into(),
            name: "Foo".into(),
            icon: None,
            desktop_file: PathBuf::from("/usr/share/applications/foo.desktop"),
            exec: exec.into(),
            wm_class: None,
            source: Source::Deb {
                package: "foo".into(),
                source_package: "foo".into(),
            },
            size: 0,
        }
    }

    #[test]
    fn an_app_is_gone_only_when_its_files_are() {
        let t = tempfile::tempdir().unwrap();
        let entry = t.path().join("foo.desktop");
        std::fs::write(&entry, "[Desktop Entry]").unwrap();
        let mut app = deb_app("foo");
        app.desktop_file = entry.clone();
        assert!(!files_gone(&app));
        std::fs::remove_file(&entry).unwrap();
        assert!(files_gone(&app));
        let img = t.path().join("Foo.AppImage");
        std::fs::write(&img, b"elf").unwrap();
        app.source = Source::AppImage { file: img.clone() };
        assert!(!files_gone(&app));
        std::fs::remove_file(&img).unwrap();
        assert!(files_gone(&app));
    }

    #[test]
    fn interpreters_never_match_other_scripts() {
        let app = deb_app("python3 /usr/share/foo/foo.py %U");
        let other = proc(
            1,
            "python3",
            "/usr/bin/python3.12",
            &["python3", "/home/u/job.py"],
        );
        let mine = proc(
            2,
            "python3",
            "/usr/bin/python3.12",
            &["python3", "/usr/share/foo/foo.py"],
        );
        assert!(!process_matches(&app, &other));
        assert!(process_matches(&app, &mine));
        // No script to tell it by: nothing matches.
        let shell = deb_app("sh -c \"foo --gui\"");
        assert!(!process_matches(
            &shell,
            &proc(3, "sh", "/usr/bin/dash", &["sh"])
        ));
        // A plain program still matches by name.
        let plain = deb_app("/usr/bin/gimp %U");
        assert!(process_matches(
            &plain,
            &proc(4, "gimp", "/usr/bin/gimp", &["gimp"])
        ));
        assert!(is_wrapper("python3.12") && !is_wrapper("pythonista"));
    }

    #[test]
    fn home_as_an_app_folder_never_makes_a_bundle_of_it() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        let bin = env.h(".local/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("foo"), b"#!/bin/sh").unwrap();
        std::fs::create_dir_all(env.data.join("applications")).unwrap();
        std::fs::write(
            env.data.join("applications/foo.desktop"),
            format!(
                "[Desktop Entry]\nType=Application\nName=Foo\nExec={}\n",
                bin.join("foo").display()
            ),
        )
        .unwrap();
        for extra in [env.home.clone(), env.h(".local")] {
            let found = discover(&env, std::slice::from_ref(&extra));
            assert!(
                !found
                    .iter()
                    .any(|a| matches!(&a.source, Source::Local { .. })),
                "{found:?}"
            );
        }
    }

    #[test]
    fn appimage_app_and_strict_leftovers() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        let apps = env.h("Applications");
        std::fs::create_dir_all(&apps).unwrap();
        let img = apps.join("Obsidian-1.5.AppImage");
        std::fs::write(&img, vec![0u8; 10_000]).unwrap();
        std::fs::create_dir_all(env.data.join("applications")).unwrap();
        std::fs::write(
            env.data.join("applications/obsidian.desktop"),
            format!("[Desktop Entry]\nType=Application\nName=Obsidian\nExec={} %U\nIcon=obsidian\nStartupWMClass=obsidian\n", img.display()),
        )
        .unwrap();
        std::fs::create_dir_all(env.config.join("obsidian")).unwrap();
        std::fs::create_dir_all(env.config.join("obsidian-notes-unrelated")).unwrap();
        std::fs::create_dir_all(env.config.join("gtk-3.0")).unwrap();
        let found = discover(&env, &[]);
        assert_eq!(found.len(), 1, "{found:?}");
        let app = &found[0];
        assert!(matches!(&app.source, Source::AppImage { file } if file == &img));
        let plan = uninstall_plan(&env, app, &found);
        let paths: Vec<&Path> = plan
            .iter()
            .flat_map(|i| i.paths.iter().map(|p| p.as_path()))
            .collect();
        assert!(paths.contains(&img.as_path()));
        assert!(paths.contains(&env.config.join("obsidian").as_path()));
        assert!(!paths.contains(&env.config.join("obsidian-notes-unrelated").as_path()));
        assert!(!paths.contains(&env.config.join("gtk-3.0").as_path()));
        let g = GateContext::test(&env);
        for it in &plan {
            for p in &it.paths {
                crate::safety::recheck(it, p, &g).unwrap_or_else(|e| panic!("{p:?}: {e:?}"));
            }
        }
    }
}
