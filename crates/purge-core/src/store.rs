//! Settings, cleaning history and the last scan, kept as JSON in
//! `$XDG_DATA_HOME/purge`. Writes go to a temporary file and are renamed in.

use crate::env::Env;
use crate::model::{Category, Item};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub fn read_json<T: DeserializeOwned + Default>(path: &Path) -> T {
    read_json_checked(path).unwrap_or_default()
}

/// Like `read_json`, but a file that is there and can't be read or parsed is
/// an error instead of the defaults. A missing file gives the defaults.
pub fn read_json_checked<T: DeserializeOwned + Default>(path: &Path) -> Result<T, String> {
    match std::fs::read(path) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// One lock per file, serialising its read-modify-write within this process
/// (the window's main thread, cleaning and scan threads all write them). Each
/// file has its own, so saving settings never waits for a scan's write.
static SETTINGS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
static HISTORY_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
static LAST_SCAN_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn lock(m: &'static std::sync::Mutex<()>) -> std::sync::MutexGuard<'static, ()> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Write JSON atomically: a temporary file of this writer's own, flushed to
/// disk, then renamed over the old one. A reader never sees half a file.
pub fn write_json<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "data".into());
    let tmp = path.with_file_name(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&serde_json::to_vec_pretty(value)?)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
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
    /// Settings, or an error when the file is there but unreadable. The
    /// deletion gate uses this: it never cleans with exclusions it couldn't read.
    pub fn load_checked(env: &Env) -> Result<Settings, String> {
        read_json_checked(&Self::path(env))
    }
    pub fn save(&self, env: &Env) -> std::io::Result<()> {
        let path = Self::path(env);
        let _g = lock(&SETTINGS_LOCK);
        // Keep a file we couldn't read, rather than overwrite what it held.
        if read_json_checked::<Settings>(&path).is_err() {
            let _ = std::fs::copy(&path, path.with_extension("json.bad"));
        }
        write_json(&path, self)
    }
    /// Change the saved settings in one locked read-modify-write. A file that
    /// can't be read is left alone and reported, never replaced by defaults.
    pub fn update(env: &Env, f: impl FnOnce(&mut Settings)) -> std::io::Result<Settings> {
        let path = Self::path(env);
        let _g = lock(&SETTINGS_LOCK);
        let mut s = read_json_checked::<Settings>(&path).map_err(std::io::Error::other)?;
        f(&mut s);
        write_json(&path, &s)?;
        Ok(s)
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
        let _g = lock(&HISTORY_LOCK);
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
        let _g = lock(&LAST_SCAN_LOCK);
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

    #[test]
    fn unreadable_settings_are_reported_and_kept() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        let p = Settings::path(&env);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"{\"excluded\": [").unwrap();
        assert!(Settings::load_checked(&env).is_err());
        assert!(Settings::update(&env, |s| s.lifetime_freed = 1).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), b"{\"excluded\": [");
        Settings::default().save(&env).unwrap();
        assert_eq!(
            std::fs::read(p.with_extension("json.bad")).unwrap(),
            b"{\"excluded\": ["
        );
        assert!(Settings::load_checked(&env).is_ok());
    }

    #[test]
    fn parallel_writers_never_leave_a_broken_file() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        Settings::default().save(&env).unwrap();
        std::thread::scope(|sc| {
            for _ in 0..8 {
                sc.spawn(|| {
                    for _ in 0..25 {
                        Settings::update(&env, |s| s.lifetime_freed += 1).unwrap();
                        History::append(
                            &env,
                            HistoryEntry {
                                date: 0,
                                trigger: Trigger::Manual,
                                freed: 1,
                                lines: vec![],
                            },
                        );
                    }
                });
            }
        });
        assert_eq!(Settings::load_checked(&env).unwrap().lifetime_freed, 200);
        assert_eq!(History::load(&env).entries.len(), 200);
        let stray = std::fs::read_dir(env.purge_data())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .count();
        assert_eq!(stray, 0);
    }
}
