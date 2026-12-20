//! Large Files: personal files over 5 MB in the user folders, virtual
//! machines, and the folders added in Settings. These are the user's own
//! files, so they are never part of Clean Safe Items or a scheduled clean.

use super::{ScanContext, Sink};
use crate::env::Env;
use crate::fsutil::{children, file_name, is_on_local_disk, is_real_dir, is_real_file};
use crate::i18n::tr;
use crate::model::{Category, FileKind, Item, Rule};
use crate::process::InUse;
use crate::safety::{refuse_links, GateContext, Refusal, SafetyLevel};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub const MIN_SIZE: u64 = 5 * 1000 * 1000;

const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "venv",
    ".venv",
    "Pods",
    "DerivedData",
    ".gradle",
    "build",
    "dist",
    ".next",
    "vendor",
    "__pycache__",
    "steamapps",
    "lost+found",
    ".git",
    ".Trash",
    "site-packages",
    ".dart_tool",
    "_build",
    "deps",
];

/// A folder a sync service keeps, a copy of a home folder, or a backup.
pub fn is_off_limits(dir: &Path) -> bool {
    const MARKERS: &[&str] = &[
        ".dropbox",
        ".dropbox.cache",
        ".stfolder",
        ".sync",
        ".owncloudsync.log",
        ".nextcloudsync.log",
        ".sync_journal.db",
        "timeshift-btrfs",
    ];
    if MARKERS
        .iter()
        .any(|m| crate::fsutil::exists_no_follow(&dir.join(m)))
    {
        return true;
    }
    if children(dir).iter().any(|c| {
        let n = file_name(c);
        n.starts_with("._sync_") || n.starts_with(".sync_") && n.ends_with(".db")
    }) {
        return true;
    }
    // A copy of a home folder: dot-config beside Documents/Desktop/Downloads.
    let homeish = is_real_dir(&dir.join(".config"))
        && ["Documents", "Desktop", "Downloads"]
            .iter()
            .any(|d| is_real_dir(&dir.join(d)));
    let systemish = is_real_dir(&dir.join("etc")) && is_real_dir(&dir.join("usr"));
    homeish || systemish || file_name(dir) == "timeshift"
}

#[derive(Clone, Debug)]
pub struct Root {
    pub label: String,
    /// The folder as the user knows it.
    pub path: PathBuf,
    /// Where it really is (a moved folder replaced by a link).
    pub real: PathBuf,
    pub vm_only: bool,
}

fn allowed_link_target(env: &Env, target: &Path) -> bool {
    (env.is_in_home(target)
        || ["/media", "/mnt", "/run/media"]
            .iter()
            .any(|m| target.starts_with(m)))
        && is_on_local_disk(target)
        && !is_off_limits(target)
        && target.parent().is_some()
}

/// The folders Large Files walks.
pub fn roots(env: &Env, added: &[PathBuf]) -> Vec<Root> {
    let mut v = vec![];
    let mut push = |label: String, path: PathBuf, vm_only: bool| {
        let real = if crate::fsutil::is_link(&path) {
            match std::fs::canonicalize(&path) {
                Ok(t) if allowed_link_target(env, &t) => t,
                Ok(_) | Err(_) => return,
            }
        } else {
            path.clone()
        };
        if is_real_dir(&real) && real != env.home {
            v.push(Root {
                label,
                path,
                real,
                vm_only,
            });
        }
    };
    for (label, p) in env.user_dirs() {
        push(label, p, false);
    }
    for (label, rel) in [
        ("VirtualBox", "VirtualBox VMs"),
        ("GNOME Boxes", ".local/share/gnome-boxes/images"),
        ("libvirt", ".local/share/libvirt/images"),
        ("VMware", "vmware"),
    ] {
        push(label.into(), env.h(rel), true);
    }
    for a in added {
        if is_on_local_disk(a) && !is_off_limits(a) {
            push(file_name(a), a.clone(), false);
        }
    }
    // A root inside another root is walked once.
    let all = v.clone();
    v.retain(|r| {
        !all.iter()
            .any(|o| o.real != r.real && r.real.starts_with(&o.real) && !o.vm_only)
    });
    v.dedup_by(|a, b| a.real == b.real);
    v
}

pub fn kind_for(path: &Path) -> FileKind {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "m4v" | "wmv" | "flv" | "mpg" | "mpeg" | "ts"
        | "3gp" => FileKind::Video,
        "mp3" | "flac" | "wav" | "aac" | "ogg" | "opus" | "m4a" | "aiff" | "wma" => FileKind::Audio,
        "jpg" | "jpeg" | "png" | "gif" | "tif" | "tiff" | "heic" | "webp" | "raw" | "cr2"
        | "cr3" | "nef" | "arw" | "dng" | "psd" | "xcf" | "kra" | "svg" => FileKind::Image,
        "pdf" => FileKind::Pdf,
        "zip" | "tar" | "gz" | "tgz" | "xz" | "bz2" | "zst" | "7z" | "rar" | "deb" | "rpm"
        | "appimage" | "flatpak" | "snap" | "jar" => FileKind::Archive,
        "doc" | "docx" | "odt" | "xls" | "xlsx" | "ods" | "ppt" | "pptx" | "odp" | "txt"
        | "csv" | "epub" | "md" | "rtf" | "key" | "pages" => FileKind::Document,
        "gguf" | "ggml" | "safetensors" | "ckpt" | "pt" | "pth" | "onnx" | "mlmodel" | "tflite" => {
            FileKind::AiModel
        }
        "vdi" | "vmdk" | "qcow2" | "vhd" | "vhdx" | "ova" | "ovf" | "vbox" | "pvm" | "utm" => {
            FileKind::VirtualMachine
        }
        "iso" | "img" | "dmg" | "ipsw" | "wim" => FileKind::DiskImage,
        _ => FileKind::Other,
    }
}

fn labels_for(path: &Path, kind: FileKind) -> Vec<String> {
    let mut v = vec![];
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    match kind {
        FileKind::VirtualMachine => v.push(tr("Virtual machine")),
        FileKind::DiskImage if ext == "iso" => v.push(tr("Installer image")),
        FileKind::DiskImage => v.push(tr("Disk image")),
        FileKind::Video
        | FileKind::Audio
        | FileKind::Image
        | FileKind::Pdf
        | FileKind::Archive
        | FileKind::Document
        | FileKind::AiModel
        | FileKind::Other => {}
    }
    if super::caches::UNFINISHED_EXTENSIONS.contains(&ext.as_str()) {
        v.push(tr("Unfinished download"));
    }
    v
}

/// A VirtualBox VM folder (holds a .vbox file) is one row.
fn is_vm_bundle(dir: &Path) -> bool {
    children(dir)
        .iter()
        .any(|c| c.extension().is_some_and(|e| e == "vbox") && is_real_file(c))
}

pub fn scan(ctx: &ScanContext, sink: Sink) {
    let env = &ctx.env;
    let in_use = InUse::snapshot();
    let roots = roots(env, &ctx.settings.other_folders);
    use rayon::prelude::*;
    roots.par_iter().for_each(|root| {
        let walker = walkdir::WalkDir::new(&root.real)
            .follow_links(false)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|e| {
                if e.depth() == 0 {
                    return true;
                }
                let n = e.file_name().to_string_lossy();
                if e.file_type().is_dir() {
                    !n.starts_with('.')
                        && !SKIP_DIRS.contains(&n.as_ref())
                        && !is_off_limits(e.path())
                } else {
                    true
                }
            });
        let mut it = walker.into_iter();
        while let Some(next) = it.next() {
            // A folder that can't be read is skipped; the walk goes on.
            let Ok(e) = next else { continue };
            let p = e.path();
            if ctx.excluded(p) {
                if e.file_type().is_dir() {
                    it.skip_current_dir();
                }
                continue;
            }
            if e.file_type().is_dir() {
                if e.depth() > 0 && is_vm_bundle(p) {
                    it.skip_current_dir();
                    if in_use.touches(p) {
                        continue;
                    }
                    let size = crate::fsutil::disk_size(p);
                    if size >= MIN_SIZE {
                        sink(file_item(env, root, p, size, FileKind::VirtualMachine));
                    }
                }
                continue;
            }
            if !e.file_type().is_file() {
                continue;
            }
            let Ok(m) = e.metadata() else { continue };
            let size = m.blocks() * 512;
            if size < MIN_SIZE {
                continue;
            }
            let kind = kind_for(p);
            if root.vm_only && kind != FileKind::VirtualMachine && kind != FileKind::DiskImage {
                continue;
            }
            if kind == FileKind::VirtualMachine && in_use.touches(p) {
                continue;
            }
            let mut item = file_item(env, root, p, size, kind);
            item.modified = Some(m.mtime());
            item.accessed = Some(m.atime().max(m.mtime()));
            sink(item);
        }
    });
}

fn file_item(env: &Env, root: &Root, p: &Path, size: u64, kind: FileKind) -> Item {
    let mut it = Item::new(
        p.to_path_buf(),
        file_name(p),
        Category::LargeFiles,
        Rule::LargeFile,
    )
    .with_safety(SafetyLevel::CheckFirst)
    .section(root.label.clone())
    .icon(kind.icon())
    .detail(env.display(p.parent().unwrap_or(p)));
    it.size = size;
    it.file_kind = Some(kind);
    it.labels = labels_for(p, kind);
    it.preselected = false;
    if it.modified.is_none() {
        it.modified = crate::fsutil::mtime(p);
        it.accessed = crate::fsutil::atime(p);
    }
    it
}

pub fn recheck(path: &Path, ctx: &GateContext) -> Result<(), Refusal> {
    let root = roots(&ctx.env, &ctx.added_folders)
        .into_iter()
        .filter(|r| path.starts_with(&r.real))
        .max_by_key(|r| r.real.components().count())
        .ok_or(Refusal::NotRecognized)?;
    refuse_links(path, &root.real)?;
    if !is_on_local_disk(path) {
        return Err(Refusal::NotLocal);
    }
    let ok_type = is_real_file(path) || (is_real_dir(path) && is_vm_bundle(path));
    if !ok_type {
        return Err(Refusal::NotRecognized);
    }
    let mut cur = path.parent();
    while let Some(d) = cur {
        if d == root.real {
            break;
        }
        let n = file_name(d);
        if n.starts_with('.') || SKIP_DIRS.contains(&n.as_str()) || is_off_limits(d) {
            return Err(Refusal::NotRecognized);
        }
        cur = d.parent();
    }
    if !ctx.in_use.readable || ctx.in_use.touches(path) {
        return Err(Refusal::InUse);
    }
    Ok(())
}

// ---- duplicates ----

fn partial_hash(p: &Path, size: u64) -> Option<[u8; 32]> {
    let mut f = std::fs::File::open(p).ok()?;
    let mut h = blake3::Hasher::new();
    let mut buf = vec![0u8; 64 * 1024];
    let n = f.read(&mut buf).ok()?;
    h.update(&buf[..n]);
    if size > 128 * 1024 {
        f.seek(SeekFrom::End(-(64 * 1024))).ok()?;
        let n = f.read(&mut buf).ok()?;
        h.update(&buf[..n]);
    }
    Some(*h.finalize().as_bytes())
}

fn full_hash(p: &Path) -> Option<[u8; 32]> {
    let mut f = std::fs::File::open(p).ok()?;
    let mut h = blake3::Hasher::new();
    std::io::copy(&mut f, &mut h).ok()?;
    Some(*h.finalize().as_bytes())
}

/// Copies a file manager names with a copy suffix: "x (copy)", "x (2)", "Copy of x".
fn is_copy_name(stem: &str) -> bool {
    let s = stem.to_lowercase();
    s.ends_with(" copy")
        || s.contains(" (copy")
        || s.starts_with("copy of ")
        || (s.ends_with(')')
            && s.rfind(" (")
                .is_some_and(|i| s[i + 2..s.len() - 1].chars().all(|c| c.is_ascii_digit())))
        || s.contains("(another copy)")
}

fn keeper_key(p: &Path) -> (u8, u8, usize, String) {
    let s = p.to_string_lossy().to_lowercase();
    let loc = if ["/.cache/", "/tmp/", "/cache/"]
        .iter()
        .any(|d| s.contains(d))
    {
        2
    } else if s.contains("/downloads/") || s.contains("/desktop/") {
        1
    } else {
        0
    };
    let stem = p
        .file_stem()
        .map(|x| x.to_string_lossy().into_owned())
        .unwrap_or_default();
    (loc, is_copy_name(&stem) as u8, p.components().count(), s)
}

/// Group byte-identical files: size, then head+tail hash, then a full hash.
/// The suggested keeper of each set is marked.
pub fn mark_duplicates(items: &mut [Item]) {
    let mut by_size: HashMap<u64, Vec<usize>> = HashMap::new();
    for (i, it) in items.iter().enumerate() {
        if it.rule == Rule::LargeFile && is_real_file(it.path()) {
            if let Ok(m) = std::fs::metadata(it.path()) {
                by_size.entry(m.len()).or_default().push(i);
            }
        }
    }
    let mut group_id = 1u64;
    for (size, idxs) in by_size.into_iter().filter(|(_, v)| v.len() > 1) {
        // Hard links to the same file are one file, not duplicates.
        let mut inodes = std::collections::HashSet::new();
        let idxs: Vec<usize> = idxs
            .into_iter()
            .filter(|i| {
                std::fs::metadata(items[*i].path())
                    .map(|m| inodes.insert((m.dev(), m.ino())))
                    .unwrap_or(false)
            })
            .collect();
        let mut by_partial: HashMap<[u8; 32], Vec<usize>> = HashMap::new();
        for i in idxs {
            if let Some(h) = partial_hash(items[i].path(), size) {
                by_partial.entry(h).or_default().push(i);
            }
        }
        for (_, cands) in by_partial.into_iter().filter(|(_, v)| v.len() > 1) {
            let mut by_full: HashMap<[u8; 32], Vec<usize>> = HashMap::new();
            for i in cands {
                if let Some(h) = full_hash(items[i].path()) {
                    by_full.entry(h).or_default().push(i);
                }
            }
            for (_, set) in by_full.into_iter().filter(|(_, v)| v.len() > 1) {
                let keeper = *set
                    .iter()
                    .min_by_key(|i| keeper_key(items[**i].path()))
                    .unwrap();
                for i in &set {
                    items[*i].dup_group = Some(group_id);
                    items[*i].dup_keeper = *i == keeper;
                }
                group_id += 1;
            }
        }
    }
}

/// Make sure no duplicate set loses its last copy. For every set in `chosen`,
/// a copy that is not chosen must still be on disk as the scan saw it (same
/// size and modification time). When none is, one chosen copy (the suggested
/// keeper, else the last) is taken off the list and stays.
pub fn keep_one_copy(chosen: &mut Vec<Item>, all: &[Item]) {
    let groups: std::collections::BTreeSet<u64> =
        chosen.iter().filter_map(|i| i.dup_group).collect();
    for g in groups {
        let chosen_ids: Vec<&str> = chosen
            .iter()
            .filter(|i| i.dup_group == Some(g))
            .map(|i| i.id.as_str())
            .collect();
        let survives = all.iter().any(|o| {
            o.dup_group == Some(g)
                && !chosen_ids.contains(&o.id.as_str())
                && unchanged_since_scan(o)
        });
        if survives {
            continue;
        }
        let keep = chosen
            .iter()
            .filter(|i| i.dup_group == Some(g))
            .max_by_key(|i| i.dup_keeper)
            .map(|i| i.id.clone());
        // max_by_key returns the last of equal keys: the keeper, else the last copy.
        chosen.retain(|i| Some(&i.id) != keep.as_ref());
    }
}

fn unchanged_since_scan(it: &Item) -> bool {
    let Ok(m) = std::fs::symlink_metadata(it.path()) else {
        return false;
    };
    m.is_file() && it.modified.is_none_or(|t| t == m.mtime()) && it.size == m.blocks() * 512
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_large_files_and_duplicates() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        let docs = env.h("Documents");
        let dl = env.h("Downloads");
        std::fs::create_dir_all(docs.join("node_modules")).unwrap();
        std::fs::create_dir_all(&dl).unwrap();
        let data: Vec<u8> = (0..6_000_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(docs.join("movie.mkv"), &data).unwrap();
        std::fs::write(dl.join("movie (copy).mkv"), &data).unwrap();
        std::fs::write(docs.join("node_modules/huge.bin"), &data).unwrap();
        std::fs::write(docs.join("small.txt"), b"x").unwrap();
        let ctx = ScanContext {
            env: env.clone(),
            settings: Default::default(),
        };
        let mut items = super::super::collect(Category::LargeFiles, &ctx);
        items.retain(|i| i.rule == Rule::LargeFile);
        assert_eq!(
            items.len(),
            2,
            "{:?}",
            items.iter().map(|i| &i.id).collect::<Vec<_>>()
        );
        assert!(items.iter().all(|i| i.dup_group.is_some()));
        let keeper = items.iter().find(|i| i.dup_keeper).unwrap();
        assert!(keeper.path().starts_with(&docs));
        assert_eq!(items[0].file_kind, Some(FileKind::Video));
        let g = GateContext::test(&env);
        assert!(recheck(&docs.join("movie.mkv"), &g).is_ok());
        assert!(recheck(&docs.join("node_modules/huge.bin"), &g).is_err());
        assert!(recheck(&env.h(".bashrc"), &g).is_err());
    }

    #[test]
    fn a_duplicate_set_always_keeps_a_copy() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        let docs = env.h("Documents");
        std::fs::create_dir_all(&docs).unwrap();
        let data: Vec<u8> = (0..6_000_000u32).map(|i| (i % 251) as u8).collect();
        for n in ["a.mkv", "b.mkv", "c.mkv"] {
            std::fs::write(docs.join(n), &data).unwrap();
        }
        let ctx = ScanContext {
            env: env.clone(),
            settings: Default::default(),
        };
        let all = super::super::collect(Category::LargeFiles, &ctx);
        assert_eq!(all.iter().filter(|i| i.dup_group.is_some()).count(), 3);
        let extras =
            |all: &[Item]| -> Vec<Item> { all.iter().filter(|i| !i.dup_keeper).cloned().collect() };
        // The keeper is there: both extras go.
        let mut chosen = extras(&all);
        keep_one_copy(&mut chosen, &all);
        assert_eq!(chosen.len(), 2);
        // The keeper was deleted since the scan: one extra stays.
        let keeper = all.iter().find(|i| i.dup_keeper).unwrap();
        std::fs::remove_file(keeper.path()).unwrap();
        let mut chosen = extras(&all);
        keep_one_copy(&mut chosen, &all);
        assert_eq!(chosen.len(), 1);
    }

    #[test]
    fn walk_goes_on_past_an_unreadable_folder() {
        if unsafe { libc::geteuid() } == 0 {
            return; // root reads everything
        }
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        let docs = env.h("Documents");
        let locked = docs.join("a-locked");
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::create_dir_all(docs.join("z-open")).unwrap();
        std::fs::write(docs.join("z-open/big.iso"), vec![1u8; 6_000_000]).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        let ctx = ScanContext {
            env: env.clone(),
            settings: Default::default(),
        };
        let items = super::super::collect(Category::LargeFiles, &ctx);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(items.iter().any(|i| i.path().ends_with("big.iso")));
    }

    #[test]
    fn copy_names() {
        assert!(is_copy_name("photo (copy)"));
        assert!(is_copy_name("photo (2)"));
        assert!(is_copy_name("Copy of photo"));
        assert!(!is_copy_name("photo"));
    }
}
