//! purge-helper: the small part of Purge that runs as root, through pkexec.
//!
//! It never trusts the caller. Each action re-checks its own rules from the
//! system's current state, takes names (never paths) from argv, runs programs
//! by absolute path with argv and no shell, and refuses anything else.
//!
//! Actions:
//!   apt-clean                     apt-get clean
//!   apt-remove <package>          apt-get remove, refused for essential,
//!                                 required/important or protected packages,
//!                                 or when apt would take more than it should
//!   snap-remove <name>            snap remove (never a base or core snap)
//!   snap-remove-revision <n=rev>  only a disabled revision
//!   journal-vacuum                journalctl --vacuum-time=2weeks
//!   coredumps-clean               files named core.* in /var/lib/systemd/coredump
//!   list-snapshots                Timeshift / Snapper snapshots
//!   snapshot-delete <tool:id>     never the newest, never Snapper's current (0)
//!   install-rule <user>           polkit rule: this user runs the helper without a password
//!   remove-rule
//!   install-update <deb>         a downloaded update, signature checked again

use purge_core::scan::system::{is_valid_name, parse_disabled_snaps};
use std::path::Path;
use std::process::{exit, Command, Stdio};

const PROTECTED_PACKAGES: &[&str] = &[
    "sudo",
    "systemd",
    "apt",
    "dpkg",
    "libc6",
    "bash",
    "coreutils",
    "linux-image-generic",
    "linux-generic",
    "gnome-shell",
    "gdm3",
    "ubuntu-desktop",
    "ubuntu-desktop-minimal",
    "ubuntu-minimal",
    "ubuntu-standard",
    "network-manager",
    "policykit-1",
    "pkexec",
    "polkitd",
    "snapd",
    "flatpak",
    "xorg",
    "xwayland",
    "mutter",
    "gnome-session",
    "nautilus",
    "gnome-control-center",
    "openssh-server",
    "grub-efi-amd64",
    "grub-pc",
    "shim-signed",
];
const PROTECTED_SNAPS: &[&str] = &[
    "snapd",
    "core",
    "core18",
    "core20",
    "core22",
    "core24",
    "core26",
    "bare",
    "gtk-common-themes",
    "snapd-desktop-integration",
    "firmware-updater",
];
const RULE_PATH: &str = "/etc/polkit-1/rules.d/49-purge-linux.rules";
const ACTION_ID: &str = "io.github.PurgeLinux.helper";

fn die(msg: &str) -> ! {
    eprintln!("{msg}");
    exit(2)
}

fn tool(name: &str) -> String {
    for d in ["/usr/bin", "/usr/sbin", "/bin", "/sbin", "/snap/bin"] {
        let p = format!("{d}/{name}");
        if Path::new(&p).is_file() {
            return p;
        }
    }
    die(&format!("{name} is not installed"))
}

fn run(prog: &str, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(tool(prog))
        .args(args)
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("LC_ALL", "C")
        .env("DEBIAN_FRONTEND", "noninteractive")
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|e| die(&e.to_string()));
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn must(prog: &str, args: &[&str]) -> String {
    let (code, out, err) = run(prog, args);
    if code != 0 {
        die(err.trim().lines().last().unwrap_or("failed"));
    }
    out
}

fn apt_remove(pkg: &str) {
    if !is_valid_name(pkg)
        || PROTECTED_PACKAGES.contains(&pkg)
        || pkg.starts_with("linux-")
        || pkg.starts_with("libc")
    {
        die("Purge won't remove this package.");
    }
    let info = must(
        "dpkg-query",
        &["-W", "-f=${Essential}\t${Priority}\t${Status}", pkg],
    );
    let cols: Vec<&str> = info.split('\t').collect();
    if cols.first() == Some(&"yes") || matches!(cols.get(1), Some(&"required") | Some(&"important"))
    {
        die("This package is part of the system.");
    }
    if !cols.get(2).is_some_and(|s| s.contains("installed")) {
        die("This package is not installed.");
    }
    // Simulate first: refuse when apt would also remove a protected or many packages.
    let sim = must("apt-get", &["-s", "remove", pkg]);
    let removed: Vec<&str> = sim
        .lines()
        .filter_map(|l| l.strip_prefix("Remv "))
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    if removed.len() > 15 || removed.iter().any(|r| PROTECTED_PACKAGES.contains(r)) {
        die(&format!("Removing {pkg} would also remove {} other packages, including system ones. Purge left it alone.", removed.len().saturating_sub(1)));
    }
    must("apt-get", &["remove", "-y", "--no-install-recommends", pkg]);
}

fn snap_remove(name: &str) {
    if !is_valid_name(name)
        || PROTECTED_SNAPS.contains(&name)
        || name.starts_with("core")
        || name.starts_with("gnome-")
        || name.starts_with("kde-")
        || name.starts_with("mesa-")
    {
        die("Purge won't remove this snap.");
    }
    let list = must("snap", &["list", name]);
    let typ = list.lines().nth(1).unwrap_or("");
    if typ.contains(" base") || typ.contains(" core") || typ.contains(" snapd") {
        die("This snap is part of the system.");
    }
    must("snap", &["remove", name]);
}

fn snap_remove_revision(arg: &str) {
    let (name, rev) = arg.split_once('=').unwrap_or_else(|| die("bad argument"));
    if !is_valid_name(name) || rev.is_empty() || !rev.chars().all(|c| c.is_ascii_digit()) {
        die("bad argument");
    }
    let all = must("snap", &["list", "--all"]);
    if !parse_disabled_snaps(&all)
        .iter()
        .any(|(n, r)| n == name && r == rev)
    {
        die("That revision is no longer a disabled one.");
    }
    must("snap", &["remove", name, &format!("--revision={rev}")]);
}

fn coredumps_clean() {
    let dir = Path::new("/var/lib/systemd/coredump");
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        let ok = e.file_name().to_string_lossy().starts_with("core.")
            && std::fs::symlink_metadata(&p)
                .map(|m| m.is_file())
                .unwrap_or(false);
        if ok {
            let _ = std::fs::remove_file(&p);
        }
    }
}

struct Snap {
    tool: &'static str,
    id: String,
    date: String,
    desc: String,
    keep: bool,
}

fn list_snapshots() -> Vec<Snap> {
    let mut v = vec![];
    if Path::new("/usr/bin/timeshift").exists() {
        let (_, out, _) = run("timeshift", &["--list", "--scripted"]);
        let mut ts: Vec<Snap> = out
            .lines()
            .filter_map(|l| {
                let c: Vec<&str> = l.split_whitespace().collect();
                // "0    >  2024-01-01_10-00-01  O     Daily"
                let i = c
                    .iter()
                    .position(|w| w.len() == 19 && w.as_bytes().get(10) == Some(&b'_'))?;
                Some(Snap {
                    tool: "timeshift",
                    id: c[i].to_string(),
                    date: c[i].replace('_', " "),
                    desc: c[i + 1..].join(" "),
                    keep: false,
                })
            })
            .collect();
        ts.sort_by(|a, b| a.id.cmp(&b.id));
        if let Some(last) = ts.last_mut() {
            last.keep = true;
        }
        v.extend(ts);
    }
    if Path::new("/usr/bin/snapper").exists() {
        let (_, configs, _) = run("snapper", &["--csvout", "list-configs"]);
        for cfg in configs
            .lines()
            .skip(1)
            .filter_map(|l| l.split(',').next())
            .filter(|c| is_valid_name(c))
        {
            let (_, out, _) = run(
                "snapper",
                &[
                    "-c",
                    cfg,
                    "--csvout",
                    "list",
                    "--columns",
                    "number,date,description",
                ],
            );
            let mut snaps: Vec<Snap> = out
                .lines()
                .skip(1)
                .filter_map(|l| {
                    let c: Vec<&str> = l.splitn(3, ',').collect();
                    if c.len() < 3 || c[0] == "0" {
                        return None;
                    }
                    Some(Snap {
                        tool: "snapper",
                        id: format!("{cfg}:{}", c[0]),
                        date: c[1].to_string(),
                        desc: c[2].to_string(),
                        keep: false,
                    })
                })
                .collect();
            if let Some(last) = snaps.last_mut() {
                last.keep = true;
            }
            v.extend(snaps);
        }
    }
    v
}

fn snapshot_delete(arg: &str) {
    let (tool_name, id) = arg.split_once(':').unwrap_or_else(|| die("bad argument"));
    let snaps = list_snapshots();
    let s = snaps
        .iter()
        .find(|s| s.tool == tool_name && s.id == id)
        .unwrap_or_else(|| die("That snapshot is no longer there."));
    if s.keep {
        die("The newest snapshot is never removed.");
    }
    match s.tool {
        "timeshift" => {
            must(
                "timeshift",
                &["--delete", "--snapshot", &s.id, "--scripted"],
            );
        }
        _ => {
            let (cfg, num) = s.id.split_once(':').unwrap_or_else(|| die("bad id"));
            if !num.chars().all(|c| c.is_ascii_digit()) {
                die("bad id");
            }
            must("snapper", &["-c", cfg, "delete", num]);
        }
    }
}

fn install_rule(user: &str) {
    if !user
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
        || user.is_empty()
        || user.len() > 32
    {
        die("bad user name");
    }
    let caller = std::env::var("PKEXEC_UID")
        .ok()
        .and_then(|u| u.parse::<u32>().ok())
        .unwrap_or(u32::MAX);
    let pw = unsafe { libc::getpwuid(caller) };
    if pw.is_null() {
        die("unknown caller");
    }
    let name = unsafe { std::ffi::CStr::from_ptr((*pw).pw_name) }
        .to_string_lossy()
        .into_owned();
    if name != user {
        die("A rule can only be added for yourself.");
    }
    let rule = format!(
        "// Added by Purge: {user} may run the Purge admin helper without a password.\npolkit.addRule(function(action, subject) {{\n    if (action.id == \"{ACTION_ID}\" && subject.user == \"{user}\" && subject.local && subject.active) {{\n        return polkit.Result.YES;\n    }}\n}});\n"
    );
    std::fs::write(RULE_PATH, rule).unwrap_or_else(|e| die(&e.to_string()));
}

fn main() {
    if unsafe { libc::geteuid() } != 0 {
        die("purge-helper must run through pkexec");
    }
    let args: Vec<String> = std::env::args().collect();
    let action = args.get(1).map(String::as_str).unwrap_or("");
    let arg = args.get(2).map(String::as_str).unwrap_or("");
    match action {
        "apt-clean" => {
            must("apt-get", &["clean"]);
        }
        "apt-remove" => apt_remove(arg),
        "snap-remove" => snap_remove(arg),
        "snap-remove-revision" => snap_remove_revision(arg),
        "journal-vacuum" => {
            must("journalctl", &["--vacuum-time=2weeks"]);
        }
        "coredumps-clean" => coredumps_clean(),
        "list-snapshots" => {
            for s in list_snapshots() {
                println!(
                    "{}\t{}\t{}\t{}\t{}",
                    s.tool,
                    s.id,
                    s.date,
                    s.desc.replace('\t', " "),
                    if s.keep { 1 } else { 0 }
                );
            }
        }
        "snapshot-delete" => snapshot_delete(arg),
        "install-rule" => install_rule(arg),
        "install-update" => install_update(arg),
        "remove-rule" => {
            let _ = std::fs::remove_file(RULE_PATH);
        }
        _ => die("unknown action"),
    }
}

/// Install a signed update. The package must sit in the caller's cache folder,
/// be a regular file owned by the caller, and carry a valid signature from
/// the key built into Purge; its package name must be Purge's own.
fn install_update(path: &str) {
    let Some(key) = purge_core::updater::PUBLIC_KEY else {
        die("Updates are off in this build.")
    };
    let p = Path::new(path);
    let caller = std::env::var("PKEXEC_UID")
        .ok()
        .and_then(|u| u.parse::<u32>().ok())
        .unwrap_or(u32::MAX);
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::symlink_metadata(p).unwrap_or_else(|_| die("missing"));
    let in_cache = p.components().any(|c| c.as_os_str() == ".cache")
        && p.to_string_lossy().contains("/purge/updates/");
    if !m.is_file() || m.uid() != caller || !in_cache || p.extension().is_none_or(|e| e != "deb") {
        die("Refused: not a downloaded Purge update.");
    }
    let sig = std::fs::read_to_string(p.with_extension("deb.sig"))
        .unwrap_or_else(|_| die("missing signature"));
    if let Err(e) = purge_core::updater::verify(p, &sig, key) {
        die(&e);
    }
    let name = must("dpkg-deb", &["-f", path, "Package"]);
    if name.trim() != "purge" {
        die("Refused: not Purge's package.");
    }
    must("apt-get", &["install", "-y", path]);
}
