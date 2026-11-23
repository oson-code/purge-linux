//! Where things are. `PURGE_HOME` replaces the home folder for tests and
//! sandboxes, and then every XDG folder is derived from it, never from the
//! real environment, so a test can never reach the real user's files.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Env {
    pub home: PathBuf,
    pub cache: PathBuf,
    pub config: PathBuf,
    pub data: PathBuf,
    pub state: PathBuf,
    /// Whether this is a sandboxed home (tests). System areas are skipped then.
    pub sandboxed: bool,
}

impl Env {
    pub fn current() -> Env {
        if let Some(h) = std::env::var_os("PURGE_HOME") {
            return Env::sandbox(PathBuf::from(h));
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));
        let xdg = |var: &str, rel: &str| {
            std::env::var_os(var)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| home.join(rel))
        };
        Env {
            cache: xdg("XDG_CACHE_HOME", ".cache"),
            config: xdg("XDG_CONFIG_HOME", ".config"),
            data: xdg("XDG_DATA_HOME", ".local/share"),
            state: xdg("XDG_STATE_HOME", ".local/state"),
            home,
            sandboxed: false,
        }
    }

    pub fn sandbox(home: PathBuf) -> Env {
        Env {
            cache: home.join(".cache"),
            config: home.join(".config"),
            data: home.join(".local/share"),
            state: home.join(".local/state"),
            home,
            sandboxed: true,
        }
    }

    pub fn h(&self, rel: &str) -> PathBuf {
        self.home.join(rel)
    }

    /// Purge's own data folder: settings, history, exclusions.
    pub fn purge_data(&self) -> PathBuf {
        self.data.join("purge")
    }

    pub fn trash_dir(&self) -> PathBuf {
        self.data.join("Trash")
    }

    /// An XDG user folder (Documents, Downloads, …) read from user-dirs.dirs.
    pub fn user_dir(&self, key: &str, default: &str) -> PathBuf {
        let file = self.config.join("user-dirs.dirs");
        if let Ok(text) = std::fs::read_to_string(file) {
            for line in text.lines() {
                let line = line.trim();
                if let Some(rest) = line.strip_prefix(&format!("XDG_{key}_DIR=")) {
                    let v = rest
                        .trim_matches('"')
                        .replace("$HOME", &self.home.to_string_lossy());
                    let p = PathBuf::from(v);
                    if p.is_absolute() && p != self.home {
                        return p;
                    }
                }
            }
        }
        self.home.join(default)
    }

    pub fn user_dirs(&self) -> Vec<(String, PathBuf)> {
        vec![
            ("Documents".into(), self.user_dir("DOCUMENTS", "Documents")),
            ("Desktop".into(), self.user_dir("DESKTOP", "Desktop")),
            ("Downloads".into(), self.user_dir("DOWNLOAD", "Downloads")),
            ("Videos".into(), self.user_dir("VIDEOS", "Videos")),
            ("Music".into(), self.user_dir("MUSIC", "Music")),
            ("Pictures".into(), self.user_dir("PICTURES", "Pictures")),
        ]
    }

    pub fn is_in_home(&self, p: &Path) -> bool {
        p.starts_with(&self.home) && p != self.home
    }

    pub fn display(&self, p: &Path) -> String {
        match p.strip_prefix(&self.home) {
            Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => p.display().to_string(),
        }
    }

    /// Expand a leading `~/`.
    pub fn expand(&self, s: &str) -> PathBuf {
        if s == "~" {
            self.home.clone()
        } else if let Some(r) = s.strip_prefix("~/") {
            self.home.join(r)
        } else {
            PathBuf::from(s)
        }
    }

    pub fn uid() -> u32 {
        unsafe { libc::getuid() }
    }
}
