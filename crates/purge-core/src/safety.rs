//! Safety labels and the deletion gate.
//!
//! `recheck` is called by `FileDeleter` for every item right before it moves.
//! It re-runs, from disk, the rule that put the item on the list; a path that
//! no rule accepts any more is refused.

use crate::env::Env;
use crate::model::{Item, Rule};
use crate::process::InUse;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SafetyLevel {
    /// "Safe to Clean": Clean Safe Items and scheduled cleans take it without asking.
    Safe,
    /// "Check First".
    CheckFirst,
    /// "Not Sure": never in scan results, only in review sheets.
    Unknown,
}

impl SafetyLevel {
    pub fn title(self) -> String {
        use crate::i18n::tr;
        match self {
            SafetyLevel::Safe => tr("Safe to Clean"),
            SafetyLevel::CheckFirst => tr("Check First"),
            SafetyLevel::Unknown => tr("Not Sure"),
        }
    }

    pub fn sort_order(self) -> u8 {
        match self {
            SafetyLevel::Safe => 0,
            SafetyLevel::CheckFirst => 1,
            SafetyLevel::Unknown => 3,
        }
    }

    pub fn css_class(self) -> &'static str {
        match self {
            SafetyLevel::Safe => "tag-safe",
            SafetyLevel::CheckFirst => "tag-check",
            SafetyLevel::Unknown => "tag-unsure",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            SafetyLevel::Safe => "emblem-ok-symbolic",
            SafetyLevel::CheckFirst => "dialog-question-symbolic",
            SafetyLevel::Unknown => "dialog-question-symbolic",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refusal {
    Missing,
    Protected,
    Excluded,
    Link(PathBuf),
    NotRecognized,
    InUse,
    Running(String),
    Changed,
    NotLocal,
    /// An excluded folder lies inside it.
    HoldsExcluded,
    Failed(String),
}

impl Refusal {
    pub fn message(&self) -> String {
        use crate::i18n::{fill, tr};
        match self {
            Refusal::Missing => tr("It is already gone."),
            Refusal::Protected => tr("Purge never removes this folder."),
            Refusal::Excluded => tr("It is in a folder you excluded from scans."),
            Refusal::Link(p) => fill(
                &tr("Skipped for safety: {path} is a link to another folder."),
                &[("path", &p.display().to_string())],
            ),
            Refusal::NotRecognized => {
                tr("Skipped for safety: it no longer matches what Purge recognises.")
            }
            Refusal::InUse => tr("Skipped: an app is using it right now."),
            Refusal::Running(a) => fill(&tr("Skipped: {app} is running."), &[("app", a)]),
            Refusal::Changed => tr("Skipped: it changed since the scan."),
            Refusal::NotLocal => tr("Skipped: it is not on a disk attached to this computer."),
            Refusal::HoldsExcluded => tr("Skipped: it holds a folder you excluded from scans."),
            Refusal::Failed(m) => m.clone(),
        }
    }
}

/// What the gate needs besides the item: user settings and a process snapshot.
pub struct GateContext {
    pub env: Env,
    pub excluded: Vec<PathBuf>,
    pub added_folders: Vec<PathBuf>,
    pub app_folders: Vec<PathBuf>,
    pub in_use: InUse,
    /// Projects count as stale after this many days; 0 shows all.
    pub stale_days: u32,
    /// Set when the settings file is there but couldn't be read. The gate then
    /// refuses everything: it never cleans without the user's exclusions.
    pub settings_error: Option<String>,
}

impl GateContext {
    pub fn load(env: &Env) -> GateContext {
        let (s, settings_error) = match crate::store::Settings::load_checked(env) {
            Ok(s) => (s, None),
            Err(e) => (crate::store::Settings::default(), Some(e)),
        };
        GateContext {
            env: env.clone(),
            excluded: s.excluded.clone(),
            added_folders: s.other_folders.clone(),
            app_folders: s.app_folders.clone(),
            in_use: InUse::snapshot(),
            stale_days: s.stale_days,
            settings_error,
        }
    }

    /// A context for tests: no settings, nothing in use.
    #[cfg(test)]
    pub fn test(env: &Env) -> GateContext {
        GateContext {
            env: env.clone(),
            excluded: vec![],
            added_folders: vec![],
            app_folders: vec![],
            in_use: InUse {
                paths: vec![],
                readable: true,
            },
            stale_days: 90,
            settings_error: None,
        }
    }
}

/// Folders Purge never removes, whatever a rule says.
pub fn is_protected(path: &Path, env: &Env) -> bool {
    let p = path;
    if p.parent().is_none() || env.home.starts_with(p) {
        return true;
    }
    let exact: Vec<PathBuf> = [
        ".config",
        ".local",
        ".local/share",
        ".local/state",
        ".local/bin",
        ".cache",
        ".var",
        ".var/app",
        "snap",
        ".ssh",
        ".gnupg",
        ".pki",
        ".mozilla",
        ".thunderbird",
        ".android",
        ".cargo",
        ".rustup",
        ".npm",
        ".gradle",
        ".m2",
        "go",
        ".steam",
        ".local/share/Steam",
        ".local/share/Trash",
        ".local/share/flatpak",
        ".local/share/applications",
        ".local/share/icons",
        ".local/share/fonts",
        ".config/autostart",
        ".config/systemd",
        ".config/systemd/user",
    ]
    .iter()
    .map(|r| env.h(r))
    .chain([
        env.cache.clone(),
        env.config.clone(),
        env.data.clone(),
        env.state.clone(),
        env.trash_dir(),
        env.data.join("flatpak"),
        env.data.join("applications"),
        env.data.join("icons"),
        env.data.join("fonts"),
        env.config.join("autostart"),
        env.config.join("systemd"),
        env.config.join("systemd/user"),
    ])
    .chain(env.user_dirs().into_iter().map(|(_, d)| d))
    .collect();
    if exact.iter().any(|e| e == p) {
        return true;
    }
    let never_inside: Vec<PathBuf> = [
        ".ssh",
        ".gnupg",
        ".pki",
        ".password-store",
        ".local/share/keyrings",
        ".local/share/Trash",
    ]
    .iter()
    .map(|r| env.h(r))
    .chain([env.data.join("keyrings"), env.trash_dir()])
    .collect();
    if never_inside.iter().any(|n| p.starts_with(n)) {
        return true;
    }
    const SYSTEM: &[&str] = &[
        "/usr", "/etc", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32", "/boot", "/opt",
        "/var", "/srv", "/root", "/proc", "/sys", "/dev", "/run", "/snap", "/home", "/media",
        "/mnt", "/tmp", "/efi",
    ];
    if SYSTEM.iter().any(|s| Path::new(s) == p) {
        return true;
    }
    let depth = p.components().count();
    // Someone's home folder, and the mount points of drives: /media/<user>,
    // /media/<user>/<drive>, /run/media/<user>/<drive>.
    if (p.starts_with("/home") && depth <= 3)
        || (p.starts_with("/media") && depth <= 4)
        || (p.starts_with("/run/media") && depth <= 5)
    {
        return true;
    }
    // Inside a drive under /run/media is the user's own, like /media.
    if p.starts_with("/run/media") {
        return false;
    }
    // Inside system folders nothing is moved by a Trash rule, except the
    // user's own crash reports in /var/crash.
    if p.starts_with("/var/crash") && p != Path::new("/var/crash") {
        return false;
    }
    [
        "/usr", "/etc", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32", "/boot", "/proc",
        "/sys", "/dev", "/run", "/snap", "/var", "/root",
    ]
    .iter()
    .any(|s| p.starts_with(s))
}

/// Whether a folder the user adds under "Where Purge looks for apps" may be
/// used. Never the home folder or anything above it, a hidden folder in home,
/// or a folder Purge protects (your own Documents, Downloads, … are fine).
pub fn is_usable_app_folder(p: &Path, env: &Env) -> bool {
    if !is_plain_absolute(p) || env.home.starts_with(p) {
        return false;
    }
    let user_dir = env.user_dirs().iter().any(|(_, d)| d == p);
    if is_protected(p, env) && !user_dir {
        return false;
    }
    let hidden_in_home = p.strip_prefix(&env.home).is_ok_and(|rel| {
        rel.components()
            .next()
            .is_some_and(|c| c.as_os_str().to_string_lossy().starts_with('.'))
    });
    !hidden_in_home
}

/// Whether an excluded folder lies inside `path` (so moving `path` would
/// take it along).
pub fn holds_excluded(path: &Path, excluded: &[PathBuf]) -> bool {
    excluded.iter().any(|e| e != path && e.starts_with(path))
}

/// An absolute path made only of plain names: no `.` or `..` that could make
/// a prefix check mean something else than it says.
pub fn is_plain_absolute(path: &Path) -> bool {
    use std::path::Component;
    path.is_absolute()
        && path
            .components()
            .all(|c| matches!(c, Component::RootDir | Component::Normal(_)))
}

pub fn is_excluded(path: &Path, excluded: &[PathBuf]) -> bool {
    excluded.iter().any(|e| path.starts_with(e))
}

/// The base a link check starts from: the home folder, or an added folder.
pub fn link_base<'a>(path: &Path, env: &'a Env, added: &'a [PathBuf]) -> Option<&'a Path> {
    if path.starts_with(&env.home) {
        return Some(&env.home);
    }
    added
        .iter()
        .filter(|a| path.starts_with(a))
        .max_by_key(|a| a.components().count())
        .map(|a| a.as_path())
}

/// Refuse when the path itself or any folder on the way down from `base` is a
/// link. A path that is not below `base` can't be checked, so it is refused.
pub fn refuse_links(path: &Path, base: &Path) -> Result<(), Refusal> {
    if !path.starts_with(base) {
        return Err(Refusal::NotRecognized);
    }
    match crate::fsutil::link_between(base, path, true) {
        Some(l) => Err(Refusal::Link(l)),
        None => Ok(()),
    }
}

/// The gate. Called for every path of every item right before it moves.
pub fn recheck(item: &Item, path: &Path, ctx: &GateContext) -> Result<(), Refusal> {
    use crate::i18n::{fill, tr};
    let env = &ctx.env;
    if let Some(e) = &ctx.settings_error {
        return Err(Refusal::Failed(fill(
            &tr("Skipped: Purge couldn't read its settings, so it can't tell what you excluded. ({error})"),
            &[("error", e)],
        )));
    }
    if !is_plain_absolute(path) {
        return Err(Refusal::NotRecognized);
    }
    if !crate::fsutil::exists_no_follow(path) {
        return Err(Refusal::Missing);
    }
    if is_protected(path, env) {
        return Err(Refusal::Protected);
    }
    if is_excluded(path, &ctx.excluded) {
        return Err(Refusal::Excluded);
    }
    if holds_excluded(path, &ctx.excluded) {
        return Err(Refusal::HoldsExcluded);
    }
    match &item.rule {
        Rule::CacheCatalog { key } | Rule::DevCache { key } => {
            crate::scan::caches::recheck_catalog(key, path, ctx)
        }
        Rule::XdgCacheEntry => crate::scan::caches::recheck_xdg(path, ctx),
        Rule::FlatpakCache { app } => crate::scan::caches::recheck_flatpak(app, path, ctx),
        Rule::SnapCache { snap } => crate::scan::caches::recheck_snap(snap, path, ctx),
        Rule::ChromiumCache => crate::scan::caches::recheck_chromium(path, ctx),
        Rule::UnfinishedDownload => crate::scan::caches::recheck_unfinished(path, ctx),
        Rule::GoModCache => crate::scan::dev::recheck_gomod(path, ctx),
        Rule::OldToolVersion { tool } => crate::scan::dev::recheck_old_version(tool, path, ctx),
        Rule::Project { kind, root } => {
            crate::scan::projects::recheck(kind, root, path, item.safety, ctx)
        }
        Rule::OrphanWorktree => crate::scan::projects::recheck_worktree(path, ctx),
        Rule::AndroidAvd { name } => crate::scan::dev::recheck_avd(name, path, ctx),
        Rule::AndroidSdkPackage => crate::scan::dev::recheck_sdk_package(path, ctx),
        Rule::OldIdeVersion => crate::scan::dev::recheck_old_ide(path, ctx),
        Rule::LargeFile => crate::scan::large::recheck(path, ctx),
        Rule::AiModel { store } => crate::scan::ai::recheck(store, path, &item.paths, ctx),
        Rule::App { app_id } => crate::scan::apps::recheck_app(app_id, path, ctx),
        Rule::AppLeftover { app_id } => crate::scan::apps::recheck_leftover(app_id, path, ctx),
        Rule::OrphanLeftover { .. } => crate::scan::leftovers::recheck(path, ctx),
        Rule::CliTool { name } => crate::scan::clitools::recheck(name, path, ctx),
        Rule::Privileged { .. } => Err(Refusal::NotRecognized),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protects_home_and_user_dirs() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        assert!(is_protected(&env.home, &env));
        assert!(is_protected(Path::new("/"), &env));
        assert!(is_protected(&env.h("Documents"), &env));
        assert!(is_protected(&env.cache, &env));
        assert!(is_protected(&env.h(".ssh/id_ed25519"), &env));
        assert!(is_protected(Path::new("/usr/lib/x"), &env));
        assert!(!is_protected(&env.cache.join("thumbnails"), &env));
        assert!(is_protected(&env.h(".local"), &env));
        assert!(is_protected(&env.data.join("flatpak"), &env));
        assert!(is_protected(Path::new("/var/lib/x"), &env));
        assert!(is_protected(Path::new("/lib64/x"), &env));
        assert!(is_protected(Path::new("/home/someone"), &env));
        assert!(is_protected(Path::new("/run/media/u/Drive"), &env));
        assert!(!is_protected(Path::new("/var/crash/a.crash"), &env));
        assert!(!is_protected(
            Path::new("/run/media/u/Drive/Applications/x.AppImage"),
            &env
        ));
    }

    #[test]
    fn app_folders_that_could_hold_settings_are_refused() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        assert!(!is_usable_app_folder(&env.home, &env));
        assert!(!is_usable_app_folder(Path::new("/"), &env));
        assert!(!is_usable_app_folder(&env.h(".local"), &env));
        assert!(!is_usable_app_folder(&env.h(".local/share/foo"), &env));
        assert!(!is_usable_app_folder(Path::new("/usr/bin"), &env));
        assert!(is_usable_app_folder(&env.h("Downloads"), &env));
        assert!(is_usable_app_folder(&env.h("Tools"), &env));
        assert!(is_usable_app_folder(Path::new("/opt/apps"), &env));
    }

    #[test]
    fn plain_paths_and_held_exclusions() {
        assert!(is_plain_absolute(Path::new("/a/b")));
        assert!(!is_plain_absolute(Path::new("/a/../b")));
        // Rust already drops an inner `.`, so it can't fool a prefix check.
        assert!(is_plain_absolute(Path::new("/a/./b")));
        assert!(!is_plain_absolute(Path::new("a/b")));
        let ex = vec![PathBuf::from("/h/.cache/app/keep")];
        assert!(holds_excluded(Path::new("/h/.cache/app"), &ex));
        assert!(!holds_excluded(Path::new("/h/.cache/app/keep"), &ex));
        assert!(!holds_excluded(Path::new("/h/.cache/other"), &ex));
    }

    #[test]
    fn link_check_fails_closed_outside_its_base() {
        assert_eq!(
            refuse_links(Path::new("/elsewhere/x"), Path::new("/home/u")),
            Err(Refusal::NotRecognized)
        );
    }

    #[test]
    fn app_items_get_no_pass_on_protected_folders() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        let local = env.h(".local");
        std::fs::create_dir_all(local.join("bin")).unwrap();
        let item = Item::new(
            local.clone(),
            "x",
            crate::model::Category::Apps,
            Rule::App {
                app_id: "x.desktop".into(),
            },
        );
        let g = GateContext::test(&env);
        assert_eq!(recheck(&item, &local, &g), Err(Refusal::Protected));
    }

    #[test]
    fn unreadable_settings_refuse_everything() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        let p = env.cache.join("thumbnails");
        std::fs::create_dir_all(&p).unwrap();
        let sp = crate::store::Settings::path(&env);
        std::fs::create_dir_all(sp.parent().unwrap()).unwrap();
        std::fs::write(&sp, b"not json").unwrap();
        let item = Item::new(
            p.clone(),
            "Thumbnails",
            crate::model::Category::AppCaches,
            Rule::CacheCatalog {
                key: "thumbnails".into(),
            },
        );
        let g = GateContext::load(&env);
        assert!(matches!(recheck(&item, &p, &g), Err(Refusal::Failed(_))));
    }
}
