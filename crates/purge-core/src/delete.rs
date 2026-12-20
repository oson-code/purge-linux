//! FileDeleter: the one place anything is removed.
//!
//! Every path is checked again by `safety::recheck` right before it moves. An
//! item with several paths moves all or nothing. Clean Safe Items and scheduled
//! cleans pass `Trigger::SafeItems` / `Trigger::Scheduled`, and then only items
//! that `counts_as_safe_cleanup` are taken, whatever the caller sent.

use crate::env::Env;
use crate::i18n::tr;
use crate::model::{Item, Removal};
use crate::safety::{recheck, GateContext, Refusal};
use crate::store::{HistoryEntry, HistoryLine, Outcome, Trigger};
use crate::trash::{self, Trashed};
use std::path::PathBuf;
use std::time::Duration;

pub struct Report {
    pub entry: HistoryEntry,
    pub trashed: Vec<Trashed>,
}

impl Report {
    pub fn freed(&self) -> u64 {
        self.entry.freed
    }
    pub fn skipped(&self) -> Vec<&HistoryLine> {
        self.entry
            .lines
            .iter()
            .filter(|l| matches!(l.outcome, Outcome::Skipped(_)))
            .collect()
    }
}

/// Where the root helper lives: next to this program, or the installed copy.
pub fn helper_path() -> Option<PathBuf> {
    let mut candidates = vec![];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("purge-helper"));
        }
    }
    candidates.push(PathBuf::from("/usr/libexec/purge/purge-helper"));
    candidates.push(PathBuf::from("/usr/lib/purge/purge-helper"));
    candidates.push(PathBuf::from("/app/libexec/purge-helper"));
    candidates.into_iter().find(|p| p.is_file())
}

/// Run a helper action through pkexec. Returns the helper's output.
pub fn run_helper(action: &str, arg: &str) -> Result<String, String> {
    let helper = helper_path().ok_or_else(|| tr("The Purge admin helper is not installed."))?;
    let argv = vec![
        "pkexec".to_string(),
        helper.to_string_lossy().into_owned(),
        action.to_string(),
        arg.to_string(),
    ];
    match crate::process::run(&argv, Duration::from_secs(600)) {
        Ok(o) if o.status == 0 => Ok(o.stdout),
        Ok(o) if o.status == 126 || o.status == 127 => Err(tr("Authentication was cancelled.")),
        Ok(o) => Err(if o.stderr.trim().is_empty() {
            tr("The admin helper refused.")
        } else {
            o.stderr.trim().to_string()
        }),
        Err(e) => Err(e.to_string()),
    }
}

fn line(item: &Item, outcome: Outcome) -> HistoryLine {
    HistoryLine {
        name: item.name.clone(),
        path: item.detail.clone(),
        size: item.size,
        outcome,
    }
}

/// `delete_items` for a window that must always learn the clean ended: a
/// panic inside it becomes a report in which every item is skipped. What
/// already moved is in the Trash and shows up in the next scan.
pub fn delete_items_caught(
    items: &[Item],
    trigger: Trigger,
    env: &Env,
    progress: &dyn Fn(usize, usize, &str),
) -> Report {
    let run = std::panic::AssertUnwindSafe(|| delete_items(items, trigger, env, progress));
    std::panic::catch_unwind(run).unwrap_or_else(|_| {
        let why =
            tr("Purge hit an unexpected problem and stopped. Anything it moved is in the Trash.");
        Report {
            entry: HistoryEntry {
                date: crate::fsutil::now(),
                trigger,
                freed: 0,
                lines: items
                    .iter()
                    .map(|i| line(i, Outcome::Skipped(why.clone())))
                    .collect(),
            },
            trashed: vec![],
        }
    })
}

/// Remove the items. `progress(done, total, name)` is called before each one.
pub fn delete_items(
    items: &[Item],
    trigger: Trigger,
    env: &Env,
    progress: &dyn Fn(usize, usize, &str),
) -> Report {
    let ctx = GateContext::load(env);
    let mut lines = vec![];
    let mut all_trashed = vec![];
    let mut freed = 0u64;
    let total = items.len();
    let only_safe = matches!(
        trigger,
        Trigger::SafeItems | Trigger::Scheduled | Trigger::Onboarding
    );

    // Apps that stayed installed (would not quit, or their manager refused):
    // their leftovers stay too.
    let mut kept_apps: std::collections::HashSet<String> = Default::default();
    let mut app_line: std::collections::HashMap<String, usize> = Default::default();
    for (i, item) in items.iter().enumerate() {
        progress(i, total, &item.name);
        if let crate::model::Rule::AppLeftover { app_id } = &item.rule {
            let app_failed = app_line.get(app_id).is_some_and(|i| {
                matches!(
                    lines.get(*i),
                    Some(HistoryLine {
                        outcome: Outcome::Skipped(_),
                        ..
                    })
                )
            });
            if kept_apps.contains(app_id) || app_failed {
                lines.push(line(
                    item,
                    Outcome::Skipped(tr("Kept, because the app stayed installed.")),
                ));
                continue;
            }
        }
        if let crate::model::Rule::App { app_id } = &item.rule {
            app_line.insert(app_id.clone(), lines.len());
        }
        if !item.selectable {
            lines.push(line(
                item,
                Outcome::Skipped(tr("It can't be removed right now.")),
            ));
            continue;
        }
        if only_safe && !item.counts_as_safe_cleanup() {
            lines.push(line(
                item,
                Outcome::Skipped(tr("Only Safe to Clean items are cleaned automatically.")),
            ));
            continue;
        }
        // Only an app that is really about to go is asked to quit.
        if let crate::model::Rule::App { app_id } = &item.rule {
            if let Some(app) = crate::scan::apps::registry()
                .into_iter()
                .find(|a| &a.id == app_id)
            {
                if !crate::scan::apps::quit_app(&app) {
                    kept_apps.insert(app_id.clone());
                    lines.push(line(
                        item,
                        Outcome::Skipped(Refusal::Running(app.name.clone()).message()),
                    ));
                    continue;
                }
            }
        }
        match &item.removal {
            Removal::Trash => {
                let refused = item.paths.iter().find_map(|p| recheck(item, p, &ctx).err());
                if let Some(r) = refused {
                    lines.push(line(item, Outcome::Skipped(r.message())));
                    continue;
                }
                if item.rule == crate::model::Rule::GoModCache {
                    crate::scan::dev::make_writable(item.path());
                }
                if let crate::model::Rule::CliTool { .. } = item.rule {
                    let units: Vec<PathBuf> = item
                        .paths
                        .iter()
                        .filter(|p| {
                            p.extension()
                                .is_some_and(|e| e == "service" || e == "timer")
                        })
                        .cloned()
                        .collect();
                    crate::scan::clitools::stop_units(&units);
                }
                let mut done: Vec<Trashed> = vec![];
                let mut failure = None;
                for p in &item.paths {
                    match trash::trash(p, env) {
                        Ok(t) => done.push(t),
                        Err(e) => {
                            failure = Some(e.to_string());
                            break;
                        }
                    }
                }
                match failure {
                    Some(msg) => {
                        for t in done.iter().rev() {
                            let _ = trash::restore(t);
                        }
                        lines.push(line(item, Outcome::Skipped(msg)));
                    }
                    None => {
                        freed += item.size;
                        all_trashed.extend(done);
                        lines.push(line(item, Outcome::Trashed));
                    }
                }
            }
            Removal::TrashContents => {
                let p = item.path();
                if let Err(r) = recheck(item, p, &ctx) {
                    lines.push(line(item, Outcome::Skipped(r.message())));
                    continue;
                }
                let mut moved = 0;
                let mut moved_size = 0u64;
                for c in crate::fsutil::children(p) {
                    if crate::safety::is_excluded(&c, &ctx.excluded)
                        || crate::safety::holds_excluded(&c, &ctx.excluded)
                    {
                        continue;
                    }
                    let size = crate::fsutil::disk_size(&c);
                    if let Ok(t) = trash::trash(&c, env) {
                        all_trashed.push(t);
                        moved += 1;
                        moved_size += size;
                    }
                }
                if moved > 0 {
                    freed += moved_size;
                    let mut l = line(item, Outcome::Trashed);
                    l.size = moved_size;
                    lines.push(l);
                } else {
                    lines.push(line(item, Outcome::Skipped(tr("Nothing could be moved."))));
                }
            }
            Removal::Command { argv } => {
                // A command removal with a path still passes the gate first.
                if let Some(p) = item
                    .paths
                    .first()
                    .filter(|p| !p.as_os_str().is_empty() && p.is_absolute())
                {
                    if crate::fsutil::exists_no_follow(p) {
                        if let Err(r) = recheck(item, p, &ctx) {
                            if r != Refusal::NotRecognized
                                || !matches!(item.rule, crate::model::Rule::Privileged { .. })
                            {
                                lines.push(line(item, Outcome::Skipped(r.message())));
                                continue;
                            }
                        }
                    }
                }
                match crate::process::run(argv, Duration::from_secs(900)) {
                    Ok(o) if o.status == 0 => {
                        freed += item.size;
                        lines.push(line(item, Outcome::Deleted));
                    }
                    Ok(o) => {
                        let msg = if o.stderr.trim().is_empty() {
                            o.stdout.trim().to_string()
                        } else {
                            o.stderr.trim().to_string()
                        };
                        lines.push(line(
                            item,
                            Outcome::Skipped(msg.lines().last().unwrap_or("").to_string()),
                        ));
                    }
                    Err(e) => lines.push(line(item, Outcome::Skipped(e.to_string()))),
                }
            }
            Removal::Helper { action, arg } => match run_helper(action, arg) {
                Ok(_) => {
                    freed += item.size;
                    lines.push(line(item, Outcome::Deleted));
                }
                Err(e) => lines.push(line(item, Outcome::Skipped(e))),
            },
        }
    }
    progress(total, total, "");
    Report {
        entry: HistoryEntry {
            date: crate::fsutil::now(),
            trigger,
            freed,
            lines,
        },
        trashed: all_trashed,
    }
}

/// Record a finished clean in history and the lifetime total.
pub fn record(env: &Env, report: &Report) {
    if report.entry.lines.is_empty() {
        return;
    }
    crate::store::History::append(env, report.entry.clone());
    if report.entry.freed > 0 {
        let _ = crate::store::Settings::update(env, |s| s.lifetime_freed += report.entry.freed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Category, Rule};
    use crate::safety::SafetyLevel;

    fn env() -> (tempfile::TempDir, Env) {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        (t, env)
    }

    #[test]
    fn catalog_cache_moves_to_trash() {
        let (_t, env) = env();
        let p = env.cache.join("thumbnails");
        std::fs::create_dir_all(p.join("normal")).unwrap();
        std::fs::write(p.join("normal/a.png"), b"png").unwrap();
        let item = Item::new(
            p.clone(),
            "Thumbnails",
            Category::AppCaches,
            Rule::CacheCatalog {
                key: "thumbnails".into(),
            },
        )
        .with_safety(SafetyLevel::Safe);
        let r = delete_items(&[item], Trigger::Manual, &env, &|_, _, _| {});
        assert_eq!(r.entry.lines[0].outcome, Outcome::Trashed);
        assert!(!p.exists());
        assert!(env
            .trash_dir()
            .join("files/thumbnails/normal/a.png")
            .exists());
    }

    #[test]
    fn refuses_catalog_path_behind_link() {
        let (_t, env) = env();
        let real = env.h("Documents/precious");
        std::fs::create_dir_all(&real).unwrap();
        std::fs::write(real.join("thesis.txt"), b"keep").unwrap();
        std::fs::create_dir_all(&env.cache).unwrap();
        std::os::unix::fs::symlink(&real, env.cache.join("thumbnails")).unwrap();
        let p = env.cache.join("thumbnails");
        let item = Item::new(
            p,
            "Thumbnails",
            Category::AppCaches,
            Rule::CacheCatalog {
                key: "thumbnails".into(),
            },
        );
        let r = delete_items(&[item], Trigger::Manual, &env, &|_, _, _| {});
        assert!(matches!(r.entry.lines[0].outcome, Outcome::Skipped(_)));
        assert!(real.join("thesis.txt").exists());
    }

    #[test]
    fn refuses_path_not_in_catalog() {
        let (_t, env) = env();
        let p = env.h("Documents/report");
        std::fs::create_dir_all(&p).unwrap();
        let item = Item::new(
            p.clone(),
            "x",
            Category::AppCaches,
            Rule::CacheCatalog {
                key: "thumbnails".into(),
            },
        );
        let r = delete_items(&[item], Trigger::Manual, &env, &|_, _, _| {});
        assert!(matches!(r.entry.lines[0].outcome, Outcome::Skipped(_)));
        assert!(p.exists());
    }

    #[test]
    fn safe_clean_skips_check_first() {
        let (_t, env) = env();
        let p = env.cache.join("spotify");
        std::fs::create_dir_all(&p).unwrap();
        let item = Item::new(
            p.clone(),
            "Spotify",
            Category::AppCaches,
            Rule::CacheCatalog {
                key: "spotify-cache".into(),
            },
        );
        let r = delete_items(&[item], Trigger::SafeItems, &env, &|_, _, _| {});
        assert!(matches!(r.entry.lines[0].outcome, Outcome::Skipped(_)));
        assert!(p.exists());
    }

    #[test]
    fn permanent_items_are_never_safe() {
        let item = Item::new(
            PathBuf::from("/x"),
            "x",
            Category::AppCaches,
            Rule::Privileged {
                action: "apt-clean".into(),
            },
        )
        .with_safety(SafetyLevel::Safe)
        .removal(Removal::Helper {
            action: "apt-clean".into(),
            arg: String::new(),
        });
        assert_eq!(item.safety, SafetyLevel::CheckFirst);
        assert!(!item.counts_as_safe_cleanup());
    }

    #[test]
    fn excluded_paths_are_refused() {
        let (_t, env) = env();
        let p = env.cache.join("thumbnails");
        std::fs::create_dir_all(&p).unwrap();
        let mut s = crate::store::Settings::default();
        s.exclude(p.clone(), 0);
        s.save(&env).unwrap();
        let item = Item::new(
            p.clone(),
            "Thumbnails",
            Category::AppCaches,
            Rule::CacheCatalog {
                key: "thumbnails".into(),
            },
        );
        let r = delete_items(&[item], Trigger::Manual, &env, &|_, _, _| {});
        assert!(matches!(r.entry.lines[0].outcome, Outcome::Skipped(_)));
        assert!(p.exists());
    }

    #[test]
    fn an_item_holding_an_excluded_folder_is_refused() {
        let (_t, env) = env();
        let p = env.cache.join("thumbnails");
        let keep = p.join("large");
        std::fs::create_dir_all(&keep).unwrap();
        std::fs::write(keep.join("a.png"), b"png").unwrap();
        let mut s = crate::store::Settings::default();
        s.exclude(keep.clone(), 0);
        s.save(&env).unwrap();
        let item = Item::new(
            p.clone(),
            "Thumbnails",
            Category::AppCaches,
            Rule::CacheCatalog {
                key: "thumbnails".into(),
            },
        )
        .with_safety(SafetyLevel::Safe);
        let r = delete_items(&[item], Trigger::Manual, &env, &|_, _, _| {});
        assert_eq!(
            r.entry.lines[0].outcome,
            Outcome::Skipped(Refusal::HoldsExcluded.message())
        );
        assert!(keep.join("a.png").exists());
    }

    #[test]
    fn contents_removal_counts_what_moved() {
        let (_t, env) = env();
        let p = env.data.join("xorg");
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("Xorg.0.log"), vec![1u8; 50_000]).unwrap();
        let item = Item::new(
            p.clone(),
            "Xorg logs",
            Category::AppCaches,
            Rule::CacheCatalog {
                key: "xorg-logs".into(),
            },
        )
        .removal(Removal::TrashContents);
        let mut item = item;
        item.size = 999_999_999;
        let r = delete_items(&[item], Trigger::Manual, &env, &|_, _, _| {});
        assert_eq!(r.entry.lines[0].outcome, Outcome::Trashed);
        assert!(r.freed() < 999_999_999 && r.freed() > 0);
        assert!(p.is_dir() && !p.join("Xorg.0.log").exists());
    }
}
