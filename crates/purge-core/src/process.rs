//! Processes: what is open or in use, and running programs without a shell.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct ProcInfo {
    pub pid: i32,
    pub exe: Option<PathBuf>,
    pub comm: String,
    pub cmdline: Vec<String>,
    pub cwd: Option<PathBuf>,
}

/// Every process this user can see.
pub fn processes() -> Vec<ProcInfo> {
    let mut out = vec![];
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else {
            continue;
        };
        let base = e.path();
        let comm = std::fs::read_to_string(base.join("comm"))
            .unwrap_or_default()
            .trim()
            .to_string();
        let cmdline = std::fs::read(base.join("cmdline"))
            .map(|b| {
                b.split(|c| *c == 0)
                    .filter(|s| !s.is_empty())
                    .map(|s| String::from_utf8_lossy(s).into_owned())
                    .collect()
            })
            .unwrap_or_default();
        out.push(ProcInfo {
            pid,
            exe: std::fs::read_link(base.join("exe")).ok(),
            comm,
            cmdline,
            cwd: std::fs::read_link(base.join("cwd")).ok(),
        });
    }
    out
}

/// A snapshot of every working folder and open file of this user's processes.
#[derive(Default, Clone)]
pub struct InUse {
    pub paths: Vec<PathBuf>,
    /// False when /proc could not be read at all; callers then refuse.
    pub readable: bool,
}

impl InUse {
    pub fn snapshot() -> InUse {
        let me = std::process::id() as i32;
        let mut paths = vec![];
        let mut readable = false;
        for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else {
                continue;
            };
            readable = true;
            if pid == me {
                continue;
            }
            let base = e.path();
            if let Ok(c) = std::fs::read_link(base.join("cwd")) {
                paths.push(c);
            }
            for fd in std::fs::read_dir(base.join("fd"))
                .into_iter()
                .flatten()
                .flatten()
            {
                if let Ok(t) = std::fs::read_link(fd.path()) {
                    if t.is_absolute() {
                        paths.push(t);
                    }
                }
            }
        }
        paths.sort();
        paths.dedup();
        InUse { paths, readable }
    }

    /// Whether any process works inside `path` or has a file under it open.
    pub fn touches(&self, path: &Path) -> bool {
        let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        self.paths
            .iter()
            .any(|p| p.starts_with(path) || p.starts_with(&real))
    }
}

pub struct Output {
    pub status: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Read a pipe to the end on its own thread, so a child that writes more than
/// the pipe holds never blocks waiting for us.
fn drain<R: std::io::Read + Send + 'static>(pipe: Option<R>) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buf = vec![];
        if let Some(mut p) = pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    })
}

/// Run a program with argv (no shell) and a timeout. The program is looked up
/// by `fsutil::which` and always started by its absolute path.
pub fn run(argv: &[String], timeout: Duration) -> std::io::Result<Output> {
    let Some((prog, args)) = argv.split_first() else {
        return Err(std::io::Error::other("empty command"));
    };
    let abs = crate::fsutil::which(prog).ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, format!("{prog} not found"))
    })?;
    let mut child = Command::new(abs)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("LC_ALL", "C")
        .spawn()?;
    let out_reader = drain(child.stdout.take());
    let err_reader = drain(child.stderr.take());
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            // A grandchild may still hold the pipes open; don't wait for the readers.
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "timed out",
            ));
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let stdout = out_reader.join().unwrap_or_default();
    let stderr = err_reader.join().unwrap_or_default();
    Ok(Output {
        status: status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
    })
}

pub fn run_ok(args: &[&str], secs: u64) -> Option<String> {
    let argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    match run(&argv, Duration::from_secs(secs)) {
        Ok(o) if o.status == 0 => Some(o.stdout),
        Ok(_) | Err(_) => None,
    }
}

/// Ask a process to quit (SIGTERM), wait up to `wait` for it to go.
pub fn quit_gracefully(pid: i32, wait: Duration) -> bool {
    unsafe {
        libc::kill(pid, libc::SIGTERM);
    }
    let start = Instant::now();
    while start.elapsed() < wait {
        if !Path::new(&format!("/proc/{pid}")).exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    !Path::new(&format!("/proc/{pid}")).exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_output_does_not_block() {
        // More than a pipe holds, on both streams.
        let argv: Vec<String> = [
            "sh",
            "-c",
            "head -c 300000 /dev/zero; head -c 200000 /dev/zero >&2",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let start = Instant::now();
        let o = run(&argv, Duration::from_secs(20)).unwrap();
        assert!(start.elapsed() < Duration::from_secs(10));
        assert_eq!(o.status, 0);
        assert_eq!(o.stdout.len(), 300_000);
        assert_eq!(o.stderr.len(), 200_000);
    }

    #[test]
    fn times_out() {
        let argv: Vec<String> = ["sleep", "5"].iter().map(|s| s.to_string()).collect();
        let e = run(&argv, Duration::from_millis(200)).err().unwrap();
        assert_eq!(e.kind(), std::io::ErrorKind::TimedOut);
    }
}
