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
}

impl GateContext {
    pub fn load(env: &Env) -> GateContext {
        let s = crate::store::Settings::load(env);
        GateContext {
            env: env.clone(),
            excluded: s.excluded.clone(),
            added_folders: s.other_folders.clone(),
            app_folders: s.app_folders.clone(),
            in_use: InUse::snapshot(),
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
    ]
    .iter()
    .map(|r| env.h(r))
    .chain([
        env.cache.clone(),
        env.config.clone(),
        env.data.clone(),
        env.state.clone(),
        env.trash_dir(),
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
    // Inside system folders nothing is moved by a Trash rule, except the
    // user's own crash reports in /var/crash.
    let in_system = [
        "/usr", "/etc", "/bin", "/sbin", "/lib", "/boot", "/proc", "/sys", "/dev", "/run", "/snap",
    ]
    .iter()
    .any(|s| p.starts_with(s));
    in_system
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

/// Refuse when the path itself or any folder on the way down from `base` is a link.
pub fn refuse_links(path: &Path, base: &Path) -> Result<(), Refusal> {
    match crate::fsutil::link_between(base, path, true) {
        Some(l) => Err(Refusal::Link(l)),
        None => Ok(()),
    }
}

/// The gate. Called for every path of every item right before it moves.
pub fn recheck(item: &Item, path: &Path, ctx: &GateContext) -> Result<(), Refusal> {
    let env = &ctx.env;
    if !path.is_absolute() || !crate::fsutil::exists_no_follow(path) {
        return Err(Refusal::Missing);
    }
    if is_protected(path, env) && !matches!(item.rule, Rule::App { .. }) {
        return Err(Refusal::Protected);
    }
    if is_excluded(path, &ctx.excluded) {
        return Err(Refusal::Excluded);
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
        Rule::Project { kind, root } => crate::scan::projects::recheck(kind, root, path, ctx),
        Rule::OrphanWorktree => crate::scan::projects::recheck_worktree(path, ctx),
        Rule::AndroidAvd { name } => crate::scan::dev::recheck_avd(name, path, ctx),
        Rule::AndroidSdkPackage => crate::scan::dev::recheck_sdk_package(path, ctx),
        Rule::OldIdeVersion => crate::scan::dev::recheck_old_ide(path, ctx),
        Rule::LargeFile => crate::scan::large::recheck(path, ctx),
        Rule::AiModel { store } => crate::scan::ai::recheck(store, path, ctx),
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
    }
}
