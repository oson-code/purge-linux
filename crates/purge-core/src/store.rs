//! Settings, cleaning history and the last scan, kept as JSON in
//! `$XDG_DATA_HOME/purge`. Writes go to a temporary file and are renamed in.

use crate::env::Env;
use crate::model::{Category, Item};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub fn read_json<T: DeserializeOwned + Default>(path: &Path) -> T {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn write_json<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    std::fs::rename(tmp, path)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Appearance {
    #[default]
    Auto,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CleanInterval {
    Weekly,
    Monthly,
    Quarterly,
    Custom { amount: u32, unit: IntervalUnit },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum IntervalUnit {
    Days,
    Weeks,
    Months,
}

impl CleanInterval {
    pub fn days(self) -> i64 {
        match self {
            CleanInterval::Weekly => 7,
            CleanInterval::Monthly => 30,
            CleanInterval::Quarterly => 91,
            CleanInterval::Custom { amount, unit } => {
                let a = amount.clamp(1, 365) as i64;
                match unit {
                    IntervalUnit::Days => a,
                    IntervalUnit::Weeks => a * 7,
                    IntervalUnit::Months => a * 30,
                }
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub keep_in_tray: bool,
    pub launch_at_login: bool,
    pub start_hidden: bool,
    pub appearance: Appearance,
    pub auto_clean: bool,
    pub clean_interval: CleanInterval,
    pub last_auto_clean: Option<i64>,
    pub auto_clean_enabled_at: Option<i64>,
    /// Projects count as stale after this many days; 0 shows all.
    pub stale_days: u32,
    pub other_folders: Vec<PathBuf>,
    pub excluded: Vec<PathBuf>,
    /// Excluded items with the size they had, to show in Settings.
    pub excluded_sizes: Vec<(PathBuf, u64)>,
    pub app_folders: Vec<PathBuf>,
    pub watch_deleted_apps: bool,
    pub admin_without_password: bool,
    pub file_manager_menu: bool,
    pub check_updates: bool,
    pub auto_install_updates: bool,
    pub last_update_check: Option<i64>,
    pub onboarding_done: bool,
    pub support_nudge_shown: bool,
    pub lifetime_freed: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            keep_in_tray: false,
            launch_at_login: false,
            start_hidden: false,
            appearance: Appearance::Auto,
            auto_clean: false,
            clean_interval: CleanInterval::Monthly,
            last_auto_clean: None,
            auto_clean_enabled_at: None,
            stale_days: 90,
            other_folders: vec![],
            excluded: vec![],
            excluded_sizes: vec![],
            app_folders: vec![],
            watch_deleted_apps: false,
            admin_without_password: false,
            file_manager_menu: false,
            check_updates: true,
            auto_install_updates: false,
            last_update_check: None,
            onboarding_done: false,
            support_nudge_shown: false,
            lifetime_freed: 0,
        }
    }
}

impl Settings {
    pub fn path(env: &Env) -> PathBuf {
        env.purge_data().join("settings.json")
    }
    pub fn load(env: &Env) -> Settings {
        read_json(&Self::path(env))
    }
    pub fn save(&self, env: &Env) -> std::io::Result<()> {
        write_json(&Self::path(env), self)
    }
    pub fn exclude(&mut self, path: PathBuf, size: u64) {
        if !self.excluded.contains(&path) {
            self.excluded.push(path.clone());
            self.excluded_sizes.push((path, size));
        }
    }
    pub fn unexclude(&mut self, path: &Path) {
        self.excluded.retain(|p| p != path);
        self.excluded_sizes.retain(|(p, _)| p != path);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Trigger {
    Manual,
    SafeItems,
    Scheduled,
    Uninstall,
    Onboarding,
}

impl Trigger {
    pub fn title(self) -> String {
        use crate::i18n::tr;
        match self {
            Trigger::Manual => tr("Clean Selected"),
            Trigger::SafeItems => tr("Clean Safe Items"),
            Trigger::Scheduled => tr("Scheduled clean"),
            Trigger::Uninstall => tr("Uninstall"),
            Trigger::Onboarding => tr("First clean"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Trashed,
    Deleted,
    Skipped(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryLine {
    pub name: String,
    pub path: String,
    pub size: u64,
    pub outcome: Outcome,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub date: i64,
    pub trigger: Trigger,
    pub freed: u64,
    pub lines: Vec<HistoryLine>,
}

impl HistoryEntry {
    pub fn count(&self, f: impl Fn(&Outcome) -> bool) -> usize {
        self.lines.iter().filter(|l| f(&l.outcome)).count()
    }
}

#[derive(Default, Serialize, Deserialize)]
pub struct History {
    pub entries: Vec<HistoryEntry>,
}

impl History {
    pub fn path(env: &Env) -> PathBuf {
        env.purge_data().join("history.json")
    }
    pub fn load(env: &Env) -> History {
        read_json(&Self::path(env))
    }
    pub fn append(env: &Env, e: HistoryEntry) {
        let mut h = Self::load(env);
        h.entries.insert(0, e);
        h.entries.truncate(300);
        let _ = write_json(&Self::path(env), &h);
    }
}

/// The last results of each scan, shown at launch until the new scan finishes.
#[derive(Default, Serialize, Deserialize)]
pub struct LastScan {
    pub scans: Vec<(Category, i64, Vec<Item>)>,
}

impl LastScan {
    pub fn path(env: &Env) -> PathBuf {
        env.purge_data().join("last-scan.json")
    }
    pub fn load(env: &Env) -> LastScan {
        read_json(&Self::path(env))
    }
    pub fn put(env: &Env, cat: Category, items: &[Item]) {
        let mut s = Self::load(env);
        s.scans.retain(|(c, _, _)| *c != cat);
        s.scans.push((cat, crate::fsutil::now(), items.to_vec()));
        let _ = write_json(&Self::path(env), &s);
    }
    pub fn get(&self, cat: Category) -> Option<&(Category, i64, Vec<Item>)> {
        self.scans.iter().find(|(c, _, _)| *c == cat)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_roundtrip_and_defaults() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        let mut s = Settings::load(&env);
        assert_eq!(s.stale_days, 90);
        s.exclude(env.h("x"), 5);
        s.save(&env).unwrap();
        let s2 = Settings::load(&env);
        assert_eq!(s2.excluded, vec![env.h("x")]);
        assert_eq!(
            CleanInterval::Custom {
                amount: 2,
                unit: IntervalUnit::Weeks
            }
            .days(),
            14
        );
    }
}
