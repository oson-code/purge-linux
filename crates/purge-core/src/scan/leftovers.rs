//! Leftovers of apps that are already gone, grouped by how Purge matched them.
//! Nothing here is selected for you. Also the hand-off from the deleted-app
//! watcher, which records an app's names before it disappears.

use super::apps::{discover, App, Source, GENERIC_NAMES};
use super::{ScanContext, Sink};
use crate::env::Env;
use crate::fsutil::{child_dirs, children, disk_size, file_name, is_real_dir, which};
use crate::i18n::tr;
use crate::model::{Category, Item, Rule};
use crate::safety::{refuse_links, GateContext, Refusal, SafetyLevel};
use std::path::{Path, PathBuf};

/// Well-known apps: folders they leave, and the names that show they are still installed.
const KNOWN: &[(&str, &[&str], &[&str])] = &[
    ("Slack", &["~/.config/Slack"], &["slack", "com.slack.slack"]),
    (
        "Discord",
        &["~/.config/discord"],
        &["discord", "com.discordapp.discord"],
    ),
    (
        "Visual Studio Code",
        &["~/.config/Code", "~/.vscode"],
        &["code", "com.visualstudio.code", "code-insiders"],
    ),
    (
        "Cursor",
        &["~/.config/Cursor", "~/.cursor"],
        &["cursor", "cursor-agent", "agent"],
    ),
    (
        "VSCodium",
        &["~/.config/VSCodium", "~/.vscode-oss"],
        &["codium", "com.vscodium.codium"],
    ),
    (
        "Signal",
        &["~/.config/Signal"],
        &["signal-desktop", "org.signal.signal"],
    ),
    (
        "Google Chrome",
        &["~/.config/google-chrome", "~/.cache/google-chrome"],
        &["google-chrome", "google-chrome-stable", "com.google.chrome"],
    ),
    (
        "Chromium",
        &["~/.config/chromium", "~/.cache/chromium"],
        &["chromium", "chromium-browser", "org.chromium.chromium"],
    ),
    (
        "Brave",
        &["~/.config/BraveSoftware", "~/.cache/BraveSoftware"],
        &["brave-browser", "brave", "com.brave.browser"],
    ),
    (
        "Microsoft Edge",
        &["~/.config/microsoft-edge", "~/.cache/microsoft-edge"],
        &[
            "microsoft-edge",
            "microsoft-edge-stable",
            "com.microsoft.edge",
        ],
    ),
    (
        "Vivaldi",
        &["~/.config/vivaldi", "~/.cache/vivaldi"],
        &["vivaldi", "vivaldi-stable"],
    ),
    ("Opera", &["~/.config/opera", "~/.cache/opera"], &["opera"]),
    (
        "Spotify",
        &["~/.config/spotify", "~/.cache/spotify"],
        &["spotify", "com.spotify.client"],
    ),
    (
        "Obsidian",
        &["~/.config/obsidian"],
        &["obsidian", "md.obsidian.obsidian"],
    ),
    (
        "Postman",
        &["~/.config/Postman"],
        &["postman", "com.getpostman.postman"],
    ),
    (
        "Zoom",
        &["~/.zoom", "~/.config/zoomus.conf"],
        &["zoom", "us.zoom.zoom"],
    ),
    (
        "Teams for Linux",
        &["~/.config/teams-for-linux"],
        &[
            "teams-for-linux",
            "com.github.ismaelmartinez.teams_for_linux",
        ],
    ),
    (
        "Element",
        &["~/.config/Element"],
        &["element-desktop", "im.riot.riot"],
    ),
    (
        "1Password",
        &["~/.config/1Password"],
        &["1password", "com.onepassword.onepassword"],
    ),
    (
        "Mattermost",
        &["~/.config/Mattermost"],
        &["mattermost-desktop", "com.mattermost.desktop"],
    ),
    (
        "Insomnia",
        &["~/.config/Insomnia"],
        &["insomnia", "rest.insomnia.insomnia"],
    ),
    (
        "GitKraken",
        &["~/.gitkraken"],
        &["gitkraken", "com.axosoft.gitkraken"],
    ),
    (
        "Telegram",
        &["~/.local/share/TelegramDesktop"],
        &["telegram-desktop", "org.telegram.desktop", "telegram"],
    ),
    (
        "Skype",
        &["~/.config/skypeforlinux"],
        &["skypeforlinux", "com.skype.client"],
    ),
    (
        "Antigravity",
        &[
            "~/.gemini/antigravity",
            "~/.gemini/antigravity-browser-profile",
            "~/.antigravity",
        ],
        &["antigravity"],
    ),
    ("Trae", &["~/.trae"], &["trae"]),
    (
        "Zed",
        &["~/.config/zed", "~/.local/share/zed", "~/.cache/zed"],
        &["zed", "zeditor", "dev.zed.zed"],
    ),
    (
        "Warp",
        &["~/.local/share/warp-terminal", "~/.config/warp-terminal"],
        &["warp-terminal", "warp"],
    ),
    (
        "WhatsApp",
        &["~/.config/whatsapp-for-linux"],
        &[
            "whatsapp-for-linux",
            "com.github.eneshecan.whatsappforlinux",
        ],
    ),
];

const ID_PREFIX_NEVER: &[&str] = &[
    "org.freedesktop.",
    "org.gtk.",
    "com.ubuntu.",
    "org.gnome.shell",
    "org.gnome.settingsdaemon",
    "org.kde.plasma",
    "io.snapcraft.",
];

/// Names of everything installed, and whether Flatpak's own list could be
/// read. Desktop entries the app list hides (NoDisplay, Hidden, OnlyShowIn)
/// still count: their apps are installed.
fn installed_names(env: &Env, apps: &[App]) -> (Vec<String>, bool) {
    let mut v: Vec<String> = apps.iter().flat_map(|a| a.names()).collect();
    for dir in super::apps::desktop_dirs(env) {
        for f in children(&dir) {
            if f.extension().is_some_and(|e| e == "desktop") {
                let n = file_name(&f);
                v.push(n.trim_end_matches(".desktop").to_lowercase());
            }
        }
    }
    let mut flatpak_listed = env.sandboxed;
    if !env.sandboxed {
        if which("flatpak").is_none() {
            flatpak_listed = false;
        } else if let Some(out) =
            crate::process::run_ok(&["flatpak", "list", "--columns=application"], 20)
        {
            flatpak_listed = true;
            v.extend(out.lines().map(|l| l.trim().to_lowercase()));
        }
        for d in child_dirs(Path::new("/snap")) {
            v.push(file_name(&d).to_lowercase());
        }
    }
    v.sort();
    v.dedup();
    (v, flatpak_listed)
}

fn looks_like_app_id(n: &str) -> bool {
    let parts: Vec<&str> = n.split('.').collect();
    parts.len() >= 3
        && parts[0].len() >= 2
        && parts[0].chars().all(|c| c.is_ascii_lowercase())
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
        && !ID_PREFIX_NEVER
            .iter()
            .any(|p| n.to_lowercase().starts_with(p))
}

/// (path, reason, app name) for every orphan.
pub fn orphans(env: &Env, apps: &[App]) -> Vec<(PathBuf, &'static str, String)> {
    let (names, flatpak_listed) = installed_names(env, apps);
    let installed = |n: &str| {
        names.iter().any(|x| x == &n.to_lowercase()) || (!env.sandboxed && which(n).is_some())
    };
    let mut out = vec![];
    // Only when Flatpak's list was read: if it failed, every installed
    // Flatpak's data would look left behind.
    if flatpak_listed {
        for d in child_dirs(&env.h(".var/app")) {
            let id = file_name(&d);
            if !installed(&id) {
                out.push((d, "flatpak", id));
            }
        }
    }
    if env.sandboxed || Path::new("/snap").is_dir() {
        for d in child_dirs(&env.h("snap")) {
            let n = file_name(&d);
            if !installed(&n) {
                out.push((d, "snap", n));
            }
        }
    }
    for (app, folders, markers) in KNOWN {
        if markers.iter().any(|m| installed(m)) {
            continue;
        }
        for f in *folders {
            let p = crate::catalog::expand_xdg(env, f);
            if crate::fsutil::exists_no_follow(&p) && !crate::fsutil::is_link(&p) {
                out.push((p, "known", app.to_string()));
            }
        }
    }
    for root in [&env.config, &env.data] {
        for c in children(root) {
            let n = file_name(&c);
            if looks_like_app_id(&n)
                && !installed(&n)
                && !GENERIC_NAMES.contains(&n.to_lowercase().as_str())
                && !crate::fsutil::is_link(&c)
            {
                let short = n.rsplit('.').next().unwrap_or(&n).to_string();
                out.push((c, "app-id", short));
            }
        }
    }
    out.retain(|(p, _, _)| !crate::safety::is_protected(p, env));
    out.sort();
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

pub fn reason_title(r: &str) -> String {
    match r {
        "flatpak" => tr("Flatpak app data"),
        "snap" => tr("Snap app data"),
        "known" => tr("Known apps"),
        _ => tr("Matched by app id"),
    }
}

pub fn scan(ctx: &ScanContext, sink: Sink) {
    let env = &ctx.env;
    let apps = if super::apps::registry().is_empty() {
        discover(env, &ctx.settings.app_folders)
    } else {
        super::apps::registry()
    };
    let items: Vec<Item> = orphans(env, &apps)
        .into_iter()
        .filter(|(p, _, _)| !ctx.excluded(p))
        .map(|(p, reason, app)| {
            let mut it = Item::new(
                p.clone(),
                app,
                Category::Leftovers,
                Rule::OrphanLeftover {
                    reason: reason.to_string(),
                },
            )
            .with_safety(SafetyLevel::CheckFirst)
            .section(reason_title(reason))
            .icon(if is_real_dir(&p) {
                "folder-symbolic"
            } else {
                "text-x-generic-symbolic"
            })
            .detail(env.display(&p));
            it.preselected = false;
            it
        })
        .collect();
    super::sized(items, sink);
}

pub fn recheck(path: &Path, ctx: &GateContext) -> Result<(), Refusal> {
    let env = &ctx.env;
    let apps = discover(env, &ctx.app_folders);
    if !orphans(env, &apps).iter().any(|(p, _, _)| p == path) {
        return Err(Refusal::NotRecognized);
    }
    if !ctx.in_use.readable || ctx.in_use.touches(path) {
        return Err(Refusal::InUse);
    }
    refuse_links(path, &env.home)
}

// ---- hand-off from the deleted-app watcher ----

pub fn handoff_dir(env: &Env) -> PathBuf {
    env.purge_data().join("handoff")
}

pub fn write_handoff(env: &Env, app: &App) -> std::io::Result<PathBuf> {
    let safe: String = app
        .id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let p = handoff_dir(env).join(format!("{safe}.json"));
    crate::store::write_json(&p, app)?;
    Ok(p)
}

pub fn handoff_app(env: &Env, app_id: &str) -> Option<App> {
    pending_handoffs(env)
        .into_iter()
        .map(|(_, a)| a)
        .find(|a| a.id == app_id)
}

pub fn pending_handoffs(env: &Env) -> Vec<(PathBuf, App)> {
    children(&handoff_dir(env))
        .into_iter()
        .filter_map(|p| {
            std::fs::read(&p)
                .ok()
                .and_then(|b| serde_json::from_slice::<App>(&b).ok())
                .map(|a| (p, a))
        })
        .collect()
}

pub fn clear_handoff(path: &Path) {
    let _ = std::fs::remove_file(path);
}

/// The leftovers review for a removed app. Only exact id and Flatpak/Snap
/// matches inside the home folder arrive ticked; name-only matches do not.
pub fn removed_app_review(env: &Env, app: &App) -> Vec<Item> {
    // The gate looks the app up when the leftovers move; it is gone from the
    // app list by then.
    super::apps::remember_removed(app);
    // "Kept, still used by …" needs the apps still installed.
    let mut others = super::apps::registry();
    if others.is_empty() {
        let extra = crate::store::Settings::load(env).app_folders;
        others = discover(env, &extra);
    }
    others.retain(|o| o.id != app.id);
    let mut items = super::apps::uninstall_plan(env, app, &others);
    items.remove(0); // the app is already gone
    let strong: Vec<String> = {
        let mut v = vec![app.id.trim_end_matches(".desktop").to_lowercase()];
        match &app.source {
            Source::Flatpak { id, .. } => v.push(id.to_lowercase()),
            Source::Snap { name } => v.push(name.to_lowercase()),
            Source::Deb { .. } | Source::AppImage { .. } | Source::Local { .. } => {}
        }
        v
    };
    for it in items.iter_mut() {
        let n = file_name(it.path()).to_lowercase();
        let n = n.trim_end_matches(".desktop");
        if !strong.iter().any(|s| s == n) {
            it.preselected = false;
        }
        it.size = disk_size(it.path());
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orphans_by_reason() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        std::fs::create_dir_all(env.h(".var/app/com.gone.App/data")).unwrap();
        std::fs::create_dir_all(env.config.join("Slack")).unwrap();
        std::fs::create_dir_all(env.config.join("org.example.GoneApp")).unwrap();
        std::fs::create_dir_all(env.config.join("org.freedesktop.thing")).unwrap();
        std::fs::create_dir_all(env.config.join("random")).unwrap();
        let o = orphans(&env, &[]);
        let reasons: Vec<(&str, String)> = o.iter().map(|(p, r, _)| (*r, file_name(p))).collect();
        assert!(reasons.contains(&("flatpak", "com.gone.App".into())));
        assert!(reasons.contains(&("known", "Slack".into())));
        assert!(reasons.contains(&("app-id", "org.example.GoneApp".into())));
        assert!(!reasons
            .iter()
            .any(|(_, n)| n == "org.freedesktop.thing" || n == "random"));
    }

    #[test]
    fn hidden_desktop_entries_still_count_as_installed() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        std::fs::create_dir_all(env.config.join("org.example.Hidden")).unwrap();
        std::fs::create_dir_all(env.data.join("applications")).unwrap();
        std::fs::write(
            env.data.join("applications/org.example.Hidden.desktop"),
            "[Desktop Entry]\nType=Application\nName=Hidden\nExec=hidden\nNoDisplay=true\n",
        )
        .unwrap();
        let o = orphans(&env, &discover(&env, &[]));
        assert!(!o.iter().any(|(p, _, _)| p.ends_with("org.example.Hidden")));
    }

    #[test]
    fn handed_off_app_leftovers_pass_the_gate() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        let cfg = env.config.join("gone-app");
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::write(cfg.join("settings.ini"), b"x").unwrap();
        let app = App {
            id: "gone-app.desktop".into(),
            name: "Gone App".into(),
            icon: None,
            desktop_file: PathBuf::from("/usr/share/applications/gone-app.desktop"),
            exec: "gone-app".into(),
            wm_class: None,
            source: Source::Deb {
                package: "gone-app".into(),
                source_package: "gone-app".into(),
            },
            size: 0,
        };
        let items = removed_app_review(&env, &app);
        assert!(items.iter().any(|i| i.path() == cfg));
        let picked: Vec<Item> = items.into_iter().filter(|i| i.path() == cfg).collect();
        let r = crate::delete::delete_items(
            &picked,
            crate::store::Trigger::Uninstall,
            &env,
            &|_, _, _| {},
        );
        assert_eq!(r.entry.lines[0].outcome, crate::store::Outcome::Trashed);
        assert!(!cfg.exists());
    }
}
