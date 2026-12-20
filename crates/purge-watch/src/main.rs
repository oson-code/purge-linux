//! purge-watch: a small background watcher. When an app leaves one of the
//! application folders, it records the app's names and opens Purge with just
//! that app's leftovers. Nothing moves without the review in Purge.

use purge_core::scan::apps::{desktop_dirs, discover, files_gone, App};
use purge_core::scan::leftovers::write_handoff;
use purge_core::store::Settings;
use purge_core::Env;
use std::ffi::CString;
use std::time::Duration;

fn watch_fds(dirs: &[std::path::PathBuf]) -> i32 {
    let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
    if fd < 0 {
        return -1;
    }
    for d in dirs {
        if let Ok(c) = CString::new(d.as_os_str().as_encoded_bytes()) {
            unsafe {
                libc::inotify_add_watch(
                    fd,
                    c.as_ptr(),
                    libc::IN_DELETE
                        | libc::IN_MOVED_FROM
                        | libc::IN_CREATE
                        | libc::IN_MOVED_TO
                        | libc::IN_CLOSE_WRITE,
                );
            }
        }
    }
    fd
}

fn wait_event(fd: i32, timeout: Duration) -> bool {
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    let r = unsafe { libc::poll(&mut pfd, 1, timeout.as_millis() as i32) };
    if r > 0 {
        let mut buf = [0u8; 8192];
        unsafe { libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
        true
    } else {
        false
    }
}

fn main() {
    let env = Env::current();
    let mut known: Vec<App> = discover(&env, &Settings::load(&env).app_folders);
    let mut dirs = desktop_dirs(&env);
    let mut fd = watch_fds(&dirs);
    loop {
        let settings = Settings::load(&env);
        if !settings.watch_deleted_apps {
            return;
        }
        let event = if fd >= 0 {
            wait_event(fd, Duration::from_secs(300))
        } else {
            std::thread::sleep(Duration::from_secs(30));
            true
        };
        if !event {
            continue;
        }
        // Let the package manager finish before looking.
        std::thread::sleep(Duration::from_secs(4));
        while fd >= 0 && wait_event(fd, Duration::from_millis(500)) {}
        let mut now = discover(&env, &settings.app_folders);
        // Missing from the list and its files gone: removed. Missing from the
        // list only (a package query that failed): still known, not reported.
        let (gone, kept): (Vec<App>, Vec<App>) = known
            .into_iter()
            .filter(|a| !now.iter().any(|n| n.id == a.id))
            .partition(files_gone);
        let handed = gone
            .iter()
            .filter(|app| write_handoff(&env, app).is_ok())
            .count();
        // One Purge window reviews them all.
        if handed > 0 {
            let purge = purge_core::integration::sibling_binary("purge");
            if let Ok(mut child) = std::process::Command::new(purge)
                .arg("--review-handoff")
                .spawn()
            {
                // Reap it in the background so it never lingers as a zombie.
                std::thread::spawn(move || child.wait());
            }
        }
        now.extend(kept);
        known = now;
        let fresh = desktop_dirs(&env);
        if fresh != dirs {
            if fd >= 0 {
                unsafe { libc::close(fd) };
            }
            dirs = fresh;
            fd = watch_fds(&dirs);
        }
    }
}
