//! The freedesktop.org Trash specification, so every item Purge moves shows
//! up in Files' Trash with its original location and can be restored there.
//!
//! A file on the home volume goes to `$XDG_DATA_HOME/Trash`. A file on another
//! volume goes to that volume's `$topdir/.Trash/$uid` (when the admin made a
//! sticky `.Trash`) or `$topdir/.Trash-$uid`. Nothing is ever copied across
//! volumes: when no trash can be used there, the move fails and nothing changes.

use crate::env::Env;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Trashed {
    pub original: PathBuf,
    pub trashed_as: PathBuf,
    pub info: PathBuf,
}

fn ensure_dir(p: &Path) -> io::Result<()> {
    if !p.exists() {
        fs::create_dir_all(p)?;
        fs::set_permissions(p, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn encode(path: &str) -> String {
    let mut out = String::new();
    for b in path.bytes() {
        let c = b as char;
        if c.is_ascii_alphanumeric() || "-_.~/!$&'()*+,;=:@".contains(c) {
            out.push(c);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn decode(s: &str) -> String {
    fn hex(b: u8) -> Option<u8> {
        (b as char).to_digit(16).map(|d| d as u8)
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Rename that never replaces something already at `to`. Falls back to a
/// check-then-rename on file systems without RENAME_NOREPLACE.
fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    use std::ffi::CString;
    let f = CString::new(from.as_os_str().as_encoded_bytes()).map_err(io::Error::other)?;
    let t = CString::new(to.as_os_str().as_encoded_bytes()).map_err(io::Error::other)?;
    let r = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            f.as_ptr(),
            libc::AT_FDCWD,
            t.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if r == 0 {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    match e.raw_os_error() {
        Some(libc::EINVAL) | Some(libc::ENOSYS) => {
            if crate::fsutil::exists_no_follow(to) {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "something is in the way",
                ));
            }
            fs::rename(from, to)
        }
        _ => Err(e),
    }
}

/// The mount point (top directory) of the volume that holds `path`.
pub fn topdir(path: &Path) -> PathBuf {
    let dev = fs::symlink_metadata(path).map(|m| m.dev()).ok();
    let mut cur = path.to_path_buf();
    while let Some(parent) = cur.parent() {
        let pd = fs::symlink_metadata(parent).map(|m| m.dev()).ok();
        if pd != dev {
            break;
        }
        cur = parent.to_path_buf();
    }
    cur
}

/// Pick the trash folder for `path` and whether info paths are relative to `topdir`.
fn trash_for(path: &Path, env: &Env) -> io::Result<(PathBuf, Option<PathBuf>)> {
    let home_trash = env.trash_dir();
    let dev = fs::symlink_metadata(path)?.dev();
    // The home trash may not exist yet: compare with its nearest existing ancestor.
    let mut probe = home_trash.clone();
    while !probe.exists() {
        if !probe.pop() {
            break;
        }
    }
    let home_dev = fs::metadata(&probe).map(|m| m.dev()).ok();
    if home_dev == Some(dev) {
        return Ok((home_trash, None));
    }
    let top = topdir(path);
    let uid = Env::uid();
    let admin = top.join(".Trash");
    if let Ok(m) = fs::symlink_metadata(&admin) {
        if m.is_dir() && (m.mode() & 0o1000) != 0 {
            let mine = admin.join(uid.to_string());
            if ensure_dir(&mine).is_ok() && !crate::fsutil::is_link(&mine) {
                return Ok((mine, Some(top)));
            }
        }
    }
    let own = top.join(format!(".Trash-{uid}"));
    if crate::fsutil::is_link(&own) {
        return Err(io::Error::other("the drive's trash folder is a link"));
    }
    ensure_dir(&own)?;
    Ok((own, Some(top)))
}

/// Move `path` to the Trash.
pub fn trash(path: &Path, env: &Env) -> io::Result<Trashed> {
    if !path.is_absolute() {
        return Err(io::Error::other("path must be absolute"));
    }
    fs::symlink_metadata(path)?;
    let (trash, rel_to) = trash_for(path, env)?;
    let files = trash.join("files");
    let info = trash.join("info");
    ensure_dir(&files)?;
    ensure_dir(&info)?;

    let base = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "item".into());
    let stored_path = match &rel_to {
        Some(top) => path
            .strip_prefix(top)
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|_| path.to_path_buf()),
        None => path.to_path_buf(),
    };
    let date = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S");
    let body = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        encode(&stored_path.to_string_lossy()),
        date
    );

    for n in 1..10_000u32 {
        let name = if n == 1 {
            base.clone()
        } else {
            match base.rsplit_once('.') {
                Some((stem, ext)) if !stem.is_empty() => format!("{stem}.{n}.{ext}"),
                _ => format!("{base}.{n}"),
            }
        };
        let info_path = info.join(format!("{name}.trashinfo"));
        let target = files.join(&name);
        if crate::fsutil::exists_no_follow(&target) {
            continue;
        }
        let mut f = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&info_path)
        {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        f.write_all(body.as_bytes())?;
        f.sync_all()?;
        drop(f);
        match rename_noreplace(path, &target) {
            Ok(()) => {
                return Ok(Trashed {
                    original: path.to_path_buf(),
                    trashed_as: target,
                    info: info_path,
                });
            }
            Err(e) => {
                let _ = fs::remove_file(&info_path);
                // Something took the name since we looked: try the next one.
                if e.kind() == io::ErrorKind::AlreadyExists {
                    continue;
                }
                return Err(e);
            }
        }
    }
    Err(io::Error::other("no free name in the Trash"))
}

/// Put a trashed item back where it came from (used to undo a partial batch).
pub fn restore(t: &Trashed) -> io::Result<()> {
    rename_noreplace(&t.trashed_as, &t.original)?;
    let _ = fs::remove_file(&t.info);
    Ok(())
}

/// What is in the home Trash now (for the sidebar).
pub fn home_trash_size(env: &Env) -> u64 {
    crate::fsutil::disk_size(&env.trash_dir().join("files"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trashes_with_info_and_restores() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        let f = t.path().join("some dir/a file.txt");
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(&f, b"x").unwrap();
        let r = trash(&f, &env).unwrap();
        assert!(!f.exists());
        assert!(r.trashed_as.exists());
        let info = fs::read_to_string(&r.info).unwrap();
        assert!(
            info.contains("Path=") && info.contains("some%20dir/a%20file.txt"),
            "{info}"
        );
        assert_eq!(decode("a%20b"), "a b");
        assert_eq!(decode("%€x"), "%€x");
        assert_eq!(decode("100%"), "100%");
        // a second file with the same name gets a fresh name
        fs::write(&f, b"y").unwrap();
        let r2 = trash(&f, &env).unwrap();
        assert_ne!(r.trashed_as, r2.trashed_as);
        restore(&r2).unwrap();
        assert!(f.exists());
        // Restoring over something that is back in the way never replaces it.
        assert!(restore(&r).is_err());
        assert_eq!(fs::read(&f).unwrap(), b"y");
        assert!(r.trashed_as.exists());
    }

    #[test]
    fn trashes_a_link_not_its_target() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        let target = t.path().join("target");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("keep"), b"k").unwrap();
        let link = t.path().join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        trash(&link, &env).unwrap();
        assert!(target.join("keep").exists());
        assert!(!crate::fsutil::exists_no_follow(&link));
    }
}
