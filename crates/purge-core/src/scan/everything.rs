//! Everything else: what the rest of the used space holds, grouped by what
//! you can do about it. Read only: nothing here moves a file.

use crate::env::Env;
use crate::fsutil::{child_dirs, children, disk_size, file_name, is_real_dir};
use crate::i18n::tr;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Bucket {
    /// Space you free in another app (Trash, Steam, Flatpak, mail, …).
    ManagedInApps,
    /// Your own files and projects.
    YourFiles,
    /// What Purge leaves alone because it isn't safe to delete.
    LeftAlone,
    /// What the system manages.
    ManagedBySystem,
}

impl Bucket {
    pub const ALL: [Bucket; 4] = [
        Bucket::ManagedInApps,
        Bucket::YourFiles,
        Bucket::LeftAlone,
        Bucket::ManagedBySystem,
    ];
    pub fn title(self) -> String {
        match self {
            Bucket::ManagedInApps => tr("Freed in another app"),
            Bucket::YourFiles => tr("Your files"),
            Bucket::LeftAlone => tr("Left alone"),
            Bucket::ManagedBySystem => tr("Managed by the system"),
        }
    }
    pub fn css(self) -> &'static str {
        match self {
            Bucket::ManagedInApps => "bucket-apps",
            Bucket::YourFiles => "bucket-files",
            Bucket::LeftAlone => "bucket-alone",
            Bucket::ManagedBySystem => "bucket-system",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tile {
    pub name: String,
    pub path: Option<PathBuf>,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    pub bucket: Bucket,
    pub size: u64,
    pub path: Option<PathBuf>,
    pub explanation: String,
    /// The owning app's own way to free it: (label, URI or command).
    pub action: Option<(String, String)>,
    pub tiles: Vec<Tile>,
}

fn biggest(dir: &Path, n: usize) -> Vec<Tile> {
    let mut v: Vec<Tile> = children(dir)
        .into_iter()
        .filter(|p| !crate::fsutil::is_link(p))
        .map(|p| Tile {
            name: file_name(&p),
            size: disk_size(&p),
            path: Some(p),
        })
        .filter(|t| t.size > 0)
        .collect();
    v.sort_by(|a, b| b.size.cmp(&a.size));
    if v.len() > n {
        let rest: u64 = v[n..].iter().map(|t| t.size).sum();
        v.truncate(n);
        v.push(Tile {
            name: tr("Other"),
            path: None,
            size: rest,
        });
    }
    v
}

fn group(
    name: String,
    bucket: Bucket,
    paths: &[PathBuf],
    explanation: String,
    action: Option<(String, String)>,
) -> Option<Group> {
    let existing: Vec<&PathBuf> = paths
        .iter()
        .filter(|p| crate::fsutil::exists_no_follow(p) && !crate::fsutil::is_link(p))
        .collect();
    if existing.is_empty() {
        return None;
    }
    let mut tiles = vec![];
    let mut size = 0;
    for p in &existing {
        let t = biggest(p, 8);
        let s: u64 = if t.is_empty() {
            disk_size(p)
        } else {
            t.iter().map(|t| t.size).sum()
        };
        size += s;
        if existing.len() == 1 {
            tiles = t;
        } else {
            tiles.push(Tile {
                name: file_name(p),
                path: Some((*p).clone()),
                size: s,
            });
        }
    }
    (size > 0).then(|| Group {
        name,
        bucket,
        size,
        path: existing.first().map(|p| (*p).clone()),
        explanation,
        action,
        tiles,
    })
}

/// Measure everything else. Slow: run it on a worker thread.
pub fn measure(env: &Env) -> Vec<Group> {
    let mut v: Vec<Option<Group>> = vec![];
    v.push(group(
        tr("Trash"),
        Bucket::ManagedInApps,
        &[env.trash_dir()],
        tr("Files you deleted. Empty the Trash in Files to free the space."),
        Some((tr("Open Trash"), "trash:///".into())),
    ));
    v.push(group(
        "Steam".into(),
        Bucket::ManagedInApps,
        &[
            env.data.join("Steam/steamapps/common"),
            env.h(".var/app/com.valvesoftware.Steam/.local/share/Steam/steamapps/common"),
        ],
        tr("Games Steam installed. Uninstall them in Steam, under Settings → Storage."),
        Some((tr("Open Steam"), "steam://open/games".into())),
    ));
    let mut flatpak_paths = vec![env.data.join("flatpak")];
    if !env.sandboxed {
        flatpak_paths.push(PathBuf::from("/var/lib/flatpak"));
    }
    v.push(group("Flatpak".into(), Bucket::ManagedInApps, &flatpak_paths, tr("Flatpak apps and the runtimes they share. Remove apps in Software or the App Uninstaller."), None));
    if !env.sandboxed {
        v.push(group(
            "Snap".into(),
            Bucket::ManagedInApps,
            &[PathBuf::from("/var/lib/snapd/snaps")],
            tr("Snap packages, including older revisions kept for roll back."),
            None,
        ));
    }
    v.push(group(
        tr("Containers"),
        Bucket::ManagedInApps,
        &[env.data.join("containers"), env.data.join("docker")],
        tr("Container images and volumes. Free them with podman or docker system prune."),
        None,
    ));
    v.push(group(
        tr("Mail"),
        Bucket::ManagedInApps,
        &[
            env.h(".thunderbird"),
            env.h("snap/thunderbird/common/.thunderbird"),
            env.data.join("evolution"),
        ],
        tr("Your mail stores. Delete old messages or attachments in your mail app."),
        None,
    ));
    v.push(group(
        tr("Virtual Machines"),
        Bucket::ManagedInApps,
        &[
            env.data.join("gnome-boxes"),
            env.data.join("libvirt"),
            env.h("VirtualBox VMs"),
        ],
        tr("Virtual machines. Remove them in Boxes, virt-manager or VirtualBox."),
        None,
    ));

    // Your files: the visible folders in home.
    let user_dirs: Vec<PathBuf> = children(&env.home)
        .into_iter()
        .filter(|p| !file_name(p).starts_with('.') && is_real_dir(p) && file_name(p) != "snap")
        .collect();
    if !user_dirs.is_empty() {
        let tiles: Vec<Tile> = {
            let mut t: Vec<Tile> = user_dirs
                .iter()
                .map(|p| Tile {
                    name: file_name(p),
                    size: disk_size(p),
                    path: Some(p.clone()),
                })
                .filter(|t| t.size > 0)
                .collect();
            t.sort_by(|a, b| b.size.cmp(&a.size));
            t
        };
        let size = tiles.iter().map(|t| t.size).sum();
        v.push(Some(Group {
            name: tr("Your folders"),
            bucket: Bucket::YourFiles,
            size,
            path: Some(env.home.clone()),
            explanation: tr(
                "Documents, projects and everything else you keep in your home folder.",
            ),
            action: None,
            tiles,
        }));
    }

    // Left alone: app data no rule offers.
    v.push(group(
        tr("App settings and data"),
        Bucket::LeftAlone,
        std::slice::from_ref(&env.config),
        tr("Settings and data apps keep in ~/.config. Purge removes these only with the app."),
        None,
    ));
    v.push(group(
        tr("App data"),
        Bucket::LeftAlone,
        std::slice::from_ref(&env.data),
        tr("Data apps keep in ~/.local/share, such as databases, libraries and offline content."),
        None,
    ));
    let hidden: Vec<PathBuf> = children(&env.home)
        .into_iter()
        .filter(|p| {
            file_name(p).starts_with('.')
                && is_real_dir(p)
                && !crate::fsutil::is_link(p)
                && *p != env.config
                && *p != env.cache
                && file_name(p) != ".local"
                && file_name(p) != ".var"
        })
        .collect();
    v.push(group(
        tr("Hidden folders"),
        Bucket::LeftAlone,
        &hidden,
        tr("Hidden folders in your home folder: tools' settings, keys and data."),
        None,
    ));
    v.push(group(
        tr("Flatpak app data"),
        Bucket::LeftAlone,
        &[env.h(".var/app")],
        tr("Each Flatpak app's own settings and data."),
        None,
    ));

    if !env.sandboxed {
        let sys: Vec<PathBuf> = [
            "/usr",
            "/opt",
            "/boot",
            "/var/lib",
            "/var/log",
            "/var/cache",
            "/swap.img",
            "/swapfile",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        v.push(group(tr("System"), Bucket::ManagedBySystem, &sys, tr("The operating system, installed packages, logs and swap. Managed by the system and your package manager."), None));
    }
    let mut out: Vec<Group> = v.into_iter().flatten().collect();
    out.sort_by(|a, b| b.size.cmp(&a.size));
    out
}

/// Folders a group's tile may be opened in, for the read-only page.
pub fn open_target(t: &Tile) -> Option<PathBuf> {
    t.path.clone().filter(|p| is_real_dir(p) || p.is_file())
}

pub fn dirs_in(p: &Path) -> Vec<PathBuf> {
    child_dirs(p)
}
