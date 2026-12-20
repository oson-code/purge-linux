//! Desktop integration: launch at login, the deleted-app watcher, the file
//! manager's right-click item, the GNOME Shell search provider, the
//! password-free admin rule, and Uninstall Purge, which turns every one of
//! them off and checks each really stopped.

use crate::env::Env;
use crate::i18n::tr;
use crate::process::run_ok;
use std::path::{Path, PathBuf};

pub const APP_ID: &str = "io.github.PurgeLinux";
pub const APP_ID_LOWER: &str = "io.github.purgelinux";

/// Absolute path of a binary installed next to the running one, else its name.
pub fn sibling_binary(name: &str) -> String {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let p = dir.join(name);
            if p.is_file() {
                return p.to_string_lossy().into_owned();
            }
        }
    }
    crate::fsutil::which(name)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.to_string())
}

// ---- launch at login ----

pub fn autostart_file(env: &Env) -> PathBuf {
    env.config
        .join("autostart")
        .join(format!("{APP_ID}.desktop"))
}

pub fn set_launch_at_login(env: &Env, on: bool, hidden: bool) -> std::io::Result<()> {
    let f = autostart_file(env);
    if on {
        let exe = sibling_binary("purge");
        let arg = if hidden { " --hidden" } else { "" };
        std::fs::create_dir_all(f.parent().unwrap())?;
        std::fs::write(&f, format!("[Desktop Entry]\nType=Application\nName=Purge\nExec={exe}{arg}\nIcon={APP_ID}\nX-GNOME-Autostart-enabled=true\nNoDisplay=true\n"))
    } else {
        match std::fs::remove_file(&f) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            Ok(()) | Err(_) => Ok(()),
        }
    }
}

// ---- deleted-app watcher ----

pub fn watcher_unit(env: &Env) -> PathBuf {
    env.config.join("systemd/user/purge-watch.service")
}

pub fn set_watcher(env: &Env, on: bool) -> std::io::Result<()> {
    let f = watcher_unit(env);
    if on {
        let exe = sibling_binary("purge-watch");
        std::fs::create_dir_all(f.parent().unwrap())?;
        std::fs::write(
            &f,
            format!("[Unit]\nDescription=Purge: review leftovers when an app is removed\nPartOf=graphical-session.target\n\n[Service]\nExecStart={exe}\nRestart=on-failure\nNice=10\n\n[Install]\nWantedBy=default.target\n"),
        )?;
        if !env.sandboxed {
            run_ok(&["systemctl", "--user", "daemon-reload"], 15);
            run_ok(
                &[
                    "systemctl",
                    "--user",
                    "enable",
                    "--now",
                    "purge-watch.service",
                ],
                15,
            );
        }
    } else {
        if !env.sandboxed {
            run_ok(
                &[
                    "systemctl",
                    "--user",
                    "disable",
                    "--now",
                    "purge-watch.service",
                ],
                15,
            );
        }
        let _ = std::fs::remove_file(&f);
        if !env.sandboxed {
            run_ok(&["systemctl", "--user", "daemon-reload"], 15);
        }
    }
    Ok(())
}

pub fn watcher_running(env: &Env) -> bool {
    !env.sandboxed
        && run_ok(
            &["systemctl", "--user", "is-active", "purge-watch.service"],
            5,
        )
        .is_some_and(|s| s.trim() == "active")
}

// ---- file manager menu ----

pub fn nautilus_extension_file(env: &Env) -> PathBuf {
    env.data
        .join("nautilus-python/extensions/purge_uninstall.py")
}

pub fn nautilus_python_available() -> bool {
    [
        "/usr/lib/x86_64-linux-gnu/nautilus/extensions-4/libnautilus-python.so",
        "/usr/lib/nautilus/extensions-4/libnautilus-python.so",
        "/usr/lib64/nautilus/extensions-4/libnautilus-python.so",
        "/usr/lib/aarch64-linux-gnu/nautilus/extensions-4/libnautilus-python.so",
    ]
    .iter()
    .any(|p| Path::new(p).exists())
}

pub fn nautilus_extension_source(purge: &str) -> String {
    format!(
        r#"# Purge: "Uninstall with Purge" in Files' right-click menu.
import subprocess
from gi.repository import GObject, Nautilus

PURGE = {purge:?}

class PurgeUninstall(GObject.GObject, Nautilus.MenuProvider):
    def _is_app(self, f):
        name = f.get_name().lower()
        return name.endswith(".desktop") or name.endswith(".appimage")

    def _run(self, menu, files):
        for f in files:
            loc = f.get_location()
            if loc is not None and loc.get_path():
                subprocess.Popen([PURGE, "--uninstall", loc.get_path()])

    def get_file_items(self, files):
        if not files or not all(self._is_app(f) for f in files):
            return []
        item = Nautilus.MenuItem(name="Purge::Uninstall", label="Uninstall with Purge", tip="Remove the app and its leftovers")
        item.connect("activate", self._run, files)
        return [item]
"#
    )
}

pub fn set_file_manager_menu(env: &Env, on: bool) -> std::io::Result<()> {
    let f = nautilus_extension_file(env);
    if on {
        std::fs::create_dir_all(f.parent().unwrap())?;
        std::fs::write(&f, nautilus_extension_source(&sibling_binary("purge")))
    } else {
        let _ = std::fs::remove_file(&f);
        Ok(())
    }
}

// ---- GNOME Shell search provider ----

pub fn search_provider_ini() -> String {
    format!("[Shell Search Provider]\nDesktopId={APP_ID}.desktop\nBusName={APP_ID}\nObjectPath=/io/github/PurgeLinux/SearchProvider\nVersion=2\n")
}

// ---- password-free admin helper ----

pub const POLKIT_RULE_PATH: &str = "/etc/polkit-1/rules.d/49-purge-linux.rules";

pub fn admin_rule_installed() -> bool {
    Path::new(POLKIT_RULE_PATH).exists()
}

pub fn set_admin_without_password(on: bool) -> Result<(), String> {
    let user = std::env::var("USER").unwrap_or_default();
    if on {
        crate::delete::run_helper("install-rule", &user).map(|_| ())
    } else if admin_rule_installed() {
        crate::delete::run_helper("remove-rule", "").map(|_| ())
    } else {
        Ok(())
    }
}

pub fn is_admin_user() -> bool {
    run_ok(&["id", "-Gn"], 5).is_some_and(|g| {
        g.split_whitespace()
            .any(|x| x == "sudo" || x == "wheel" || x == "admin")
    })
}

// ---- Uninstall Purge ----

#[derive(Clone, Debug)]
pub struct Part {
    pub name: String,
    pub on: bool,
}

/// What Purge runs or installs in the background, and whether each is on.
pub fn background_parts(env: &Env) -> Vec<Part> {
    vec![
        Part {
            name: tr("Deleted-app watcher"),
            on: watcher_unit(env).exists() || watcher_running(env),
        },
        Part {
            name: tr("Admin helper rule"),
            on: admin_rule_installed(),
        },
        Part {
            name: tr("File manager right-click item"),
            on: nautilus_extension_file(env).exists(),
        },
        Part {
            name: tr("Cleaning reminder"),
            on: env
                .config
                .join("systemd/user/purge-reminder.timer")
                .exists(),
        },
        Part {
            name: tr("Launch at login"),
            on: autostart_file(env).exists(),
        },
    ]
}

/// Turn every background part off; returns the parts that are still on.
pub fn turn_off_background(env: &Env) -> Vec<Part> {
    let _ = set_watcher(env, false);
    let _ = set_file_manager_menu(env, false);
    let mut s = crate::store::Settings::load(env);
    s.auto_clean = false;
    let _ = crate::schedule::sync_timer(env, &s);
    let _ = set_launch_at_login(env, false, false);
    if admin_rule_installed() {
        let _ = set_admin_without_password(false);
    }
    background_parts(env).into_iter().filter(|p| p.on).collect()
}

/// Purge's own data: settings, history and cache. Matched by exact path.
pub fn own_data(env: &Env) -> Vec<PathBuf> {
    [env.purge_data(), env.cache.join("purge")]
        .into_iter()
        .filter(|p| crate::fsutil::exists_no_follow(p) && !crate::fsutil::is_link(p))
        .collect()
}

/// How Purge itself is installed.
pub enum Installed {
    /// From a .deb: removed with apt through the helper.
    Deb(String),
    /// Binaries in the home folder: moved to the Trash.
    Files(Vec<PathBuf>),
    /// Flatpak: removed with flatpak uninstall.
    Flatpak,
    Unknown,
}

pub fn installed_as(env: &Env) -> Installed {
    if Path::new("/.flatpak-info").exists() {
        return Installed::Flatpak;
    }
    let Ok(exe) = std::env::current_exe().and_then(std::fs::canonicalize) else {
        return Installed::Unknown;
    };
    if let Some(out) = run_ok(&["dpkg-query", "-S", &exe.to_string_lossy()], 10) {
        if let Some(pkg) = out
            .split(':')
            .next()
            .map(|s| s.trim().to_string())
            .filter(|p| crate::scan::system::is_valid_name(p))
        {
            return Installed::Deb(pkg);
        }
    }
    let dir = exe.parent().unwrap_or(Path::new("/")).to_path_buf();
    if !env.is_in_home(&exe) || !crate::fsutil::is_real_file(&exe) || file_name_is_not_purge(&exe) {
        return Installed::Unknown;
    }
    let mut files: Vec<PathBuf> = ["purge", "purge-cli", "purge-helper", "purge-watch"]
        .iter()
        .map(|n| dir.join(n))
        .filter(|p| crate::fsutil::is_real_file(p))
        .collect();
    for extra in [
        env.data.join(format!("applications/{APP_ID}.desktop")),
        env.data
            .join(format!("icons/hicolor/scalable/apps/{APP_ID}.svg")),
    ] {
        if crate::fsutil::is_real_file(&extra) {
            files.push(extra);
        }
    }
    Installed::Files(files)
}

fn file_name_is_not_purge(p: &Path) -> bool {
    p.file_name().is_none_or(|n| n != "purge")
}

/// Move a set of paths to the Trash, all or nothing.
pub fn trash_all_or_nothing(env: &Env, paths: &[PathBuf]) -> Result<(), String> {
    let mut done = vec![];
    for p in paths {
        match crate::trash::trash(p, env) {
            Ok(t) => done.push(t),
            Err(e) => {
                for t in done.iter().rev() {
                    let _ = crate::trash::restore(t);
                }
                return Err(format!("{}: {e}", p.display()));
            }
        }
    }
    Ok(())
}

/// Uninstall Purge. Background parts must already be off.
pub fn uninstall_self(env: &Env, with_data: bool) -> Result<(), String> {
    if with_data {
        trash_all_or_nothing(env, &own_data(env))?;
    }
    match installed_as(env) {
        Installed::Deb(pkg) => crate::delete::run_helper("apt-remove", &pkg).map(|_| ()),
        Installed::Files(files) => trash_all_or_nothing(env, &files),
        Installed::Flatpak => {
            let argv: Vec<String> = [
                "flatpak-spawn",
                "--host",
                "flatpak",
                "uninstall",
                "-y",
                APP_ID,
            ]
            .iter()
            .map(|s| s.to_string())
            .collect();
            let out = crate::process::run(&argv, std::time::Duration::from_secs(120))
                .map_err(|e| e.to_string())?;
            if out.status != 0 {
                let why = out.stderr.trim().lines().last().unwrap_or("").to_string();
                return Err(if why.is_empty() {
                    tr("Flatpak couldn't remove Purge.")
                } else {
                    why
                });
            }
            Ok(())
        }
        Installed::Unknown => Err(tr(
            "Purge can't tell how it was installed, so it left itself in place.",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggles_write_and_remove_files() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        set_launch_at_login(&env, true, true).unwrap();
        assert!(std::fs::read_to_string(autostart_file(&env))
            .unwrap()
            .contains("--hidden"));
        set_file_manager_menu(&env, true).unwrap();
        assert!(nautilus_extension_file(&env).exists());
        set_watcher(&env, true).unwrap();
        assert!(background_parts(&env).iter().filter(|p| p.on).count() >= 3);
        let left = turn_off_background(&env);
        assert!(
            left.iter().all(|p| p.name == tr("Admin helper rule")),
            "{left:?}"
        );
        assert!(!autostart_file(&env).exists());
    }
}
