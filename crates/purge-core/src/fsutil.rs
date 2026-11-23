//! File-system helpers that never follow links.

use std::collections::HashSet;
use std::ffi::CString;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Space a path takes on disk, like `du -s`: allocated blocks, links not
/// followed, hard links counted once, other file systems not entered.
pub fn disk_size(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if !meta.is_dir() {
        return meta.blocks() * 512;
    }
    let dev = meta.dev();
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    let mut total = 0u64;
    for entry in walkdir::WalkDir::new(path)
        .follow_links(false)
        .same_file_system(true)
        .into_iter()
        .flatten()
    {
        let Ok(m) = entry.metadata() else { continue };
        if m.dev() != dev {
            continue;
        }
        if m.nlink() > 1 && !m.is_dir() && !seen.insert((m.dev(), m.ino())) {
            continue;
        }
        total += m.blocks() * 512;
    }
    total
}

/// Size and newest modification time in one walk.
pub fn size_and_newest(path: &Path) -> (u64, Option<i64>) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return (0, None);
    };
    if !meta.is_dir() {
        return (meta.blocks() * 512, Some(meta.mtime()));
    }
    let mut total = 0;
    let mut newest = meta.mtime();
    let mut seen = HashSet::new();
    for entry in walkdir::WalkDir::new(path)
        .follow_links(false)
        .same_file_system(true)
        .into_iter()
        .flatten()
    {
        let Ok(m) = entry.metadata() else { continue };
        if m.nlink() > 1 && !m.is_dir() && !seen.insert((m.dev(), m.ino())) {
            continue;
        }
        total += m.blocks() * 512;
        newest = newest.max(m.mtime());
    }
    (total, Some(newest))
}

pub fn mtime(path: &Path) -> Option<i64> {
    std::fs::symlink_metadata(path).ok().map(|m| m.mtime())
}

pub fn atime(path: &Path) -> Option<i64> {
    std::fs::symlink_metadata(path)
        .ok()
        .map(|m| m.atime().max(m.mtime()))
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

/// A directory that is not a link.
pub fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|m| m.is_dir())
        .unwrap_or(false)
}

pub fn is_real_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|m| m.is_file())
        .unwrap_or(false)
}

pub fn exists_no_follow(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// The first link on the way from `base` (not included) down to `path`
/// (included when `include_self`). `None` when there is none or `path` is
/// not below `base`.
pub fn link_between(base: &Path, path: &Path, include_self: bool) -> Option<PathBuf> {
    let rel = path.strip_prefix(base).ok()?;
    let mut cur = base.to_path_buf();
    let comps: Vec<_> = rel.components().collect();
    for (i, c) in comps.iter().enumerate() {
        cur.push(c);
        let last = i + 1 == comps.len();
        if last && !include_self {
            break;
        }
        if is_link(&cur) {
            return Some(cur);
        }
    }
    None
}

/// Children of a directory, links included, sorted by name.
pub fn children(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    v.sort();
    v
}

pub fn child_dirs(dir: &Path) -> Vec<PathBuf> {
    children(dir)
        .into_iter()
        .filter(|p| is_real_dir(p))
        .collect()
}

pub fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Whether the path's file system is a local disk (not NFS, SMB, sshfs, a
/// cloud FUSE mount, …).
pub fn is_on_local_disk(path: &Path) -> bool {
    let Ok(c) = CString::new(path.as_os_str().as_encoded_bytes()) else {
        return false;
    };
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
        return false;
    }
    const NFS: i64 = 0x6969;
    const SMB: i64 = 0x517B;
    const SMB2: i64 = 0xFE534D42;
    const CIFS: i64 = 0xFF534D42;
    const FUSE: i64 = 0x65735546;
    const CODA: i64 = 0x73757245;
    const AFS: i64 = 0x5346414F;
    const NCP: i64 = 0x564c;
    const CEPH: i64 = 0x00C36400;
    let t = st.f_type as i64;
    ![NFS, SMB, SMB2, CIFS, FUSE, CODA, AFS, NCP, CEPH].contains(&t)
}

/// (total, free-for-user, used) bytes of the volume holding `path`.
pub fn volume_capacity(path: &Path) -> Option<(u64, u64, u64)> {
    let c = CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let frs = st.f_frsize as u64;
    let total = st.f_blocks as u64 * frs;
    let avail = st.f_bavail as u64 * frs;
    let free = st.f_bfree as u64 * frs;
    Some((total, avail, total.saturating_sub(free)))
}

pub fn device_of(path: &Path) -> Option<u64> {
    std::fs::symlink_metadata(path).ok().map(|m| m.dev())
}

/// Human-readable size, decimal units like GNOME Files.
pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "kB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} bytes");
    }
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1000.0 && i < UNITS.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    if v >= 100.0 {
        format!("{v:.0} {}", UNITS[i])
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

/// "3 days ago", "5 months ago".
pub fn relative_time(ts: i64) -> String {
    use crate::i18n::trn;
    let d = (now() - ts).max(0);
    let days = d / 86400;
    if d < 3600 {
        crate::i18n::tr("Just now")
    } else if days < 1 {
        trn("{n} hour ago", "{n} hours ago", (d / 3600) as u64)
    } else if days < 31 {
        trn("{n} day ago", "{n} days ago", days as u64)
    } else if days < 365 {
        trn("{n} month ago", "{n} months ago", (days / 30) as u64)
    } else {
        trn("{n} year ago", "{n} years ago", (days / 365) as u64)
    }
}

/// Find a program in PATH (or the usual system folders), returning its absolute path.
pub fn which(program: &str) -> Option<PathBuf> {
    if program.contains('/') {
        let p = PathBuf::from(program);
        return p.is_file().then_some(p);
    }
    let path = std::env::var("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = path
        .split(':')
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect();
    for extra in [
        "/usr/local/sbin",
        "/usr/local/bin",
        "/usr/sbin",
        "/usr/bin",
        "/sbin",
        "/bin",
        "/snap/bin",
    ] {
        dirs.push(PathBuf::from(extra));
    }
    if let Some(h) = std::env::var_os("HOME") {
        let h = PathBuf::from(h);
        dirs.push(h.join(".local/bin"));
        dirs.push(h.join(".cargo/bin"));
    }
    dirs.into_iter()
        .map(|d| d.join(program))
        .find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_counts_blocks_and_hardlinks_once() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("d");
        std::fs::create_dir(&d).unwrap();
        std::fs::write(d.join("a"), vec![1u8; 100_000]).unwrap();
        std::fs::hard_link(d.join("a"), d.join("b")).unwrap();
        let s = disk_size(&d);
        assert!((100_000..200_000).contains(&s), "{s}");
    }

    #[test]
    fn link_between_finds_links() {
        let t = tempfile::tempdir().unwrap();
        let real = t.path().join("real");
        std::fs::create_dir_all(real.join("x")).unwrap();
        std::os::unix::fs::symlink(&real, t.path().join("ln")).unwrap();
        assert_eq!(
            link_between(t.path(), &t.path().join("ln/x"), true),
            Some(t.path().join("ln"))
        );
        assert_eq!(link_between(t.path(), &real.join("x"), true), None);
        assert_eq!(link_between(t.path(), &t.path().join("ln"), false), None);
    }

    #[test]
    fn sizes_format() {
        assert_eq!(format_size(999), "999 bytes");
        assert_eq!(format_size(1_500_000), "1.5 MB");
        assert_eq!(format_size(250_000_000_000), "250 GB");
    }
}
