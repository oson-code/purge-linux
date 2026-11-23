//! System areas that only a package manager, systemd or the root helper may
//! touch: APT's package cache, the journal, unused Flatpak runtimes, old Snap
//! revisions, core dumps, and Timeshift/Snapper snapshots. Everything here is
//! removed for good, so it is never Safe to Clean.

use super::{ScanContext, Sink};
use crate::fsutil::{children, disk_size, file_name, which};
use crate::i18n::{fill, tr};
use crate::model::{Category, Item, Removal, Rule};
use crate::process::run_ok;
use crate::safety::SafetyLevel;
use std::path::{Path, PathBuf};

fn privileged(key: &str, name: String, action: &str, arg: &str, size: u64, detail: String) -> Item {
    let mut it = Item::new(
        PathBuf::from(format!("/{key}")),
        name,
        Category::AppCaches,
        Rule::Privileged {
            action: action.into(),
        },
    )
    .removal(Removal::Helper {
        action: action.into(),
        arg: arg.into(),
    })
    .with_safety(SafetyLevel::CheckFirst)
    .section(tr("System Junk"))
    .explain(key)
    .detail(detail);
    it.id = format!("system:{key}:{arg}");
    it.icon = crate::catalog::get(key)
        .map(|e| {
            e.brand
                .clone()
                .map(|b| format!("brand:{b}"))
                .unwrap_or_else(|| e.icon())
        })
        .unwrap_or_default();
    it.size = size;
    it.paths = vec![];
    it
}

pub fn apt_cache_size() -> u64 {
    let dir = Path::new("/var/cache/apt/archives");
    children(dir)
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "deb"))
        .map(|p| disk_size(p))
        .sum::<u64>()
        + disk_size(&dir.join("partial"))
}

/// Parse `journalctl --disk-usage` ("... take up 1.2G in the file system.").
pub fn parse_journal_usage(s: &str) -> Option<u64> {
    let idx = s.find("take up ")? + 8;
    let rest = &s[idx..];
    let tok = rest.split_whitespace().next()?;
    parse_human_size(tok)
}

/// "1.2G", "512.0M", "1.5GB", "300 kB" → bytes (binary for single-letter units, as systemd and docker print).
pub fn parse_human_size(tok: &str) -> Option<u64> {
    let tok = tok.trim().trim_end_matches('B').trim_end_matches('i');
    let (num, unit): (String, String) = tok.chars().partition(|c| c.is_ascii_digit() || *c == '.');
    let v: f64 = num.parse().ok()?;
    let m = match unit.trim().to_ascii_uppercase().as_str() {
        "" => 1.0,
        "K" => 1024.0,
        "M" => 1024.0 * 1024.0,
        "G" => 1024.0 * 1024.0 * 1024.0,
        "T" => 1024.0f64.powi(4),
        _ => return None,
    };
    Some((v * m) as u64)
}

/// `snap list --all` rows that are disabled: (name, revision).
pub fn parse_disabled_snaps(s: &str) -> Vec<(String, String)> {
    s.lines()
        .skip(1)
        .filter_map(|l| {
            let cols: Vec<&str> = l.split_whitespace().collect();
            if cols.len() >= 4 && cols.last().is_some_and(|n| n.contains("disabled")) {
                Some((cols[0].to_string(), cols[2].to_string()))
            } else {
                None
            }
        })
        .collect()
}

pub fn is_valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() < 200
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.+:@".contains(c))
        && !s.starts_with('-')
}

pub fn junk(ctx: &ScanContext, sink: Sink) {
    if ctx.env.sandboxed {
        return;
    }
    let apt = apt_cache_size();
    if apt > 0 && which("apt-get").is_some() {
        sink(privileged(
            "apt-cache",
            tr("Downloaded Package Files"),
            "apt-clean",
            "",
            apt,
            "/var/cache/apt/archives".into(),
        ));
    }
    if which("journalctl").is_some() {
        if let Some(size) = run_ok(&["journalctl", "--disk-usage"], 10)
            .as_deref()
            .and_then(parse_journal_usage)
        {
            if size > 64 * 1024 * 1024 {
                sink(privileged(
                    "journal",
                    tr("System Journal"),
                    "journal-vacuum",
                    "",
                    size / 2,
                    tr("Entries older than two weeks"),
                ));
            }
        }
    }
    if which("snap").is_some() {
        if let Some(out) = run_ok(&["snap", "list", "--all"], 20) {
            for (name, rev) in parse_disabled_snaps(&out) {
                if !is_valid_name(&name) || !rev.chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                let file = PathBuf::from(format!("/var/lib/snapd/snaps/{name}_{rev}.snap"));
                let size = disk_size(&file);
                let mut it = privileged(
                    "snap-disabled",
                    fill(
                        &tr("{name} (revision {rev})"),
                        &[("name", &name), ("rev", &rev)],
                    ),
                    "snap-remove-revision",
                    &format!("{name}={rev}"),
                    size,
                    tr("Old Snap revision"),
                );
                it.icon = format!("app:{name}");
                sink(it);
            }
        }
    }
    if which("flatpak").is_some() {
        let unused = unused_flatpak_refs();
        if !unused.is_empty() {
            let size = flatpak_ref_sizes(&unused);
            let mut it = Item::new(
                PathBuf::new(),
                tr("Unused Flatpak Runtimes"),
                Category::AppCaches,
                Rule::Privileged {
                    action: "flatpak-unused".into(),
                },
            )
            .removal(Removal::Command {
                argv: vec![
                    "flatpak".into(),
                    "uninstall".into(),
                    "--unused".into(),
                    "--noninteractive".into(),
                    "-y".into(),
                ],
            })
            .section(tr("System Junk"))
            .icon("brand:flatpak")
            .explain("flatpak-unused")
            .detail(unused.join(", "));
            it.paths = vec![];
            it.id = "system:flatpak-unused".into();
            it.size = size;
            sink(it);
        }
    }
    let cores = Path::new("/var/lib/systemd/coredump");
    let core_size: u64 = children(cores).iter().map(|p| disk_size(p)).sum();
    if core_size > 0 {
        sink(privileged(
            "coredumps",
            tr("Core Dumps"),
            "coredumps-clean",
            "",
            core_size,
            cores.display().to_string(),
        ));
    }
}

/// Refs `flatpak uninstall --unused` would remove. Flatpak asks before it
/// removes anything; with no input it removes nothing and lists the refs.
pub fn unused_flatpak_refs() -> Vec<String> {
    let Some(out) = crate::process::run(
        &[
            "flatpak".into(),
            "uninstall".into(),
            "--unused".into(),
            "--assumeno".into(),
        ],
        std::time::Duration::from_secs(30),
    )
    .ok() else {
        return vec![];
    };
    let text = format!("{}\n{}", out.stdout, out.stderr);
    text.lines()
        .filter_map(|l| {
            let cols: Vec<&str> = l.split_whitespace().collect();
            // "  1. [-] org.freedesktop.Platform.GL.default  23.08  system ..."
            let i = cols.iter().position(|c| {
                c.contains('.')
                    && c.chars().next().is_some_and(|ch| ch.is_ascii_alphabetic())
                    && c.matches('.').count() >= 2
            })?;
            Some(cols[i].to_string())
        })
        .collect()
}

fn flatpak_ref_sizes(refs: &[String]) -> u64 {
    let Some(out) = run_ok(
        &["flatpak", "list", "--runtime", "--columns=application,size"],
        20,
    ) else {
        return 0;
    };
    out.lines()
        .filter_map(|l| {
            let (id, size) = l.split_once('\t')?;
            refs.iter()
                .any(|r| r == id.trim())
                .then(|| parse_human_size(&size.replace(['\u{a0}', ' '], "")).unwrap_or(0))
        })
        .sum()
}

/// A snapshot row from the helper's `list-snapshots` output:
/// `tool<TAB>id<TAB>date<TAB>description<TAB>keep(0/1)`.
pub fn parse_snapshot_list(s: &str) -> Vec<Item> {
    s.lines()
        .filter_map(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            if c.len() < 5 {
                return None;
            }
            let (tool, id, date, desc, keep) = (c[0], c[1], c[2], c[3], c[4] == "1");
            let mut it = Item::new(
                PathBuf::new(),
                format!("{date}  {desc}").trim().to_string(),
                Category::System,
                Rule::Privileged {
                    action: "snapshot-delete".into(),
                },
            )
            .removal(Removal::Helper {
                action: "snapshot-delete".into(),
                arg: format!("{tool}:{id}"),
            })
            .section(if tool == "timeshift" {
                "Timeshift".to_string()
            } else {
                "Snapper".to_string()
            })
            .icon("document-open-recent-symbolic")
            .detail(format!("{tool} {id}"));
            it.paths = vec![];
            it.id = format!("snapshot:{tool}:{id}");
            it.selectable = !keep;
            it.preselected = false;
            if keep {
                it.note = Some(tr("Kept: the newest snapshot is never removed."));
            }
            Some(it)
        })
        .collect()
}

/// What can be said about snapshots without root.
pub fn snapshot_tools() -> Vec<&'static str> {
    let mut v = vec![];
    if which("timeshift").is_some() {
        v.push("timeshift");
    }
    if which("snapper").is_some() {
        v.push("snapper");
    }
    v
}

pub fn scan(ctx: &ScanContext, sink: Sink) {
    if ctx.env.sandboxed {
        return;
    }
    for tool in snapshot_tools() {
        let mut it = Item::new(
            PathBuf::new(),
            match tool {
                "timeshift" => tr("Timeshift snapshots"),
                _ => tr("Snapper snapshots"),
            },
            Category::System,
            Rule::Privileged {
                action: "list-snapshots".into(),
            },
        )
        .section(tr("Snapshots"))
        .icon("document-open-recent-symbolic")
        .detail(tr("Listing them needs an administrator."));
        it.paths = vec![];
        it.id = format!("snapshots:{tool}");
        it.selectable = false;
        sink(it);
    }
    let _ = file_name(Path::new("/"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tool_output() {
        assert_eq!(
            parse_journal_usage("Archived and active journals take up 1.5G in the file system."),
            Some((1.5 * 1024.0 * 1024.0 * 1024.0) as u64)
        );
        let snaps = "Name  Version  Rev  Tracking  Publisher  Notes\ncore  16  100  latest/stable  canonical✓  core,disabled\ncore  16  101  latest/stable  canonical✓  core\n";
        assert_eq!(
            parse_disabled_snaps(snaps),
            vec![("core".to_string(), "100".to_string())]
        );
        let items = parse_snapshot_list("timeshift\t2024-01-01_10-00-01\t2024-01-01 10:00\tDaily\t0\ntimeshift\t2024-02-01_10-00-01\t2024-02-01 10:00\tDaily\t1\n");
        assert_eq!(items.len(), 2);
        assert!(items[0].selectable && !items[1].selectable);
        assert!(!is_valid_name("-rf"));
        assert!(is_valid_name("firefox"));
    }
}
