//! Developer projects: rebuildable artifact folders inside projects nobody has
//! touched for a while, and git worktrees AI coding tools left behind.
//!
//! Age is measured from the last change anywhere in the project's own files and
//! git activity, not from the artifact folder. A project a process works inside,
//! or where git holds a lock, never appears.

use super::{sized, ScanContext, Sink};
use crate::env::Env;
use crate::fsutil::{child_dirs, children, file_name, is_real_dir, is_real_file, mtime, now};
use crate::i18n::tr;
use crate::model::{Category, Item, Rule};
use crate::process::InUse;
use crate::safety::{link_base, refuse_links, GateContext, Refusal, SafetyLevel};
use std::path::{Path, PathBuf};

pub struct Artifact {
    pub kind: &'static str,
    pub folder: &'static str,
    pub markers: &'static [&'static str],
    pub marker_exts: &'static [&'static str],
    pub safe: bool,
    pub how_back: &'static str,
}

const fn a(
    kind: &'static str,
    folder: &'static str,
    markers: &'static [&'static str],
    safe: bool,
    how_back: &'static str,
) -> Artifact {
    Artifact {
        kind,
        folder,
        markers,
        marker_exts: &[],
        safe,
        how_back,
    }
}

const NODE: &[&str] = &["package.json"];
const PY: &[&str] = &["requirements.txt", "pyproject.toml", "setup.py", "Pipfile"];
const GRADLE: &[&str] = &[
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "settings.gradle.kts",
];
const NUXT: &[&str] = &["nuxt.config.ts", "nuxt.config.js", "nuxt.config.mjs"];

pub const ARTIFACTS: &[Artifact] = &[
    a("node_modules", "node_modules", NODE, true, "npm install"),
    a("next", ".next", NODE, true, "npm run build"),
    a("nuxt", ".nuxt", NUXT, true, "npm run build"),
    a("nuxt-output", ".output", NUXT, true, "npm run build"),
    a("svelte-kit", ".svelte-kit", NODE, true, "npm run build"),
    a("astro", ".astro", NODE, true, "npm run build"),
    a("angular", ".angular", NODE, true, "npm run build"),
    a("turbo", ".turbo", NODE, true, "npm run build"),
    a("parcel", ".parcel-cache", NODE, true, "npm run build"),
    a(
        "rust-target",
        "target",
        &["Cargo.toml"],
        true,
        "cargo build",
    ),
    a(
        "venv",
        "venv",
        PY,
        false,
        "python -m venv venv && pip install -r requirements.txt",
    ),
    a("venv", ".venv", PY, false, "uv sync"),
    a("pytest", ".pytest_cache", PY, true, "pytest"),
    a("mypy", ".mypy_cache", PY, true, "mypy"),
    a("ruff", ".ruff_cache", PY, true, "ruff check"),
    a("tox", ".tox", &["tox.ini"], true, "tox"),
    a("nox", ".nox", &["noxfile.py"], true, "nox"),
    a(
        "dart-tool",
        ".dart_tool",
        &["pubspec.yaml"],
        true,
        "flutter pub get",
    ),
    a(
        "flutter-build",
        "build",
        &["pubspec.yaml"],
        true,
        "flutter build",
    ),
    a("gradle", ".gradle", GRADLE, true, "./gradlew build"),
    a(
        "gradle-build",
        "build",
        &["build.gradle", "build.gradle.kts"],
        true,
        "./gradlew build",
    ),
    a(
        "android-gradle",
        "android/.gradle",
        &["android/build.gradle", "android/build.gradle.kts"],
        true,
        "./gradlew build",
    ),
    a("pods", "Pods", &["Podfile"], true, "pod install"),
    a("pods", "ios/Pods", &["ios/Podfile"], true, "pod install"),
    a("swiftpm", ".build", &["Package.swift"], true, "swift build"),
    a("elixir-build", "_build", &["mix.exs"], true, "mix compile"),
    a("elixir-deps", "deps", &["mix.exs"], true, "mix deps.get"),
    a("maven-target", "target", &["pom.xml"], true, "mvn package"),
    a("sbt-target", "target", &["build.sbt"], true, "sbt compile"),
    a("zig", ".zig-cache", &["build.zig"], true, "zig build"),
    a("zig", "zig-out", &["build.zig"], true, "zig build"),
    a("stack", ".stack-work", &["stack.yaml"], true, "stack build"),
    a(
        "cabal",
        "dist-newstyle",
        &["cabal.project"],
        true,
        "cabal build",
    ),
    a(
        "terraform",
        ".terraform",
        &["main.tf", "versions.tf", "providers.tf"],
        true,
        "terraform init",
    ),
    a(
        "composer-vendor",
        "vendor",
        &["composer.json"],
        false,
        "composer install",
    ),
    a(
        "cmake-build",
        "cmake-build-debug",
        &["CMakeLists.txt"],
        true,
        "cmake --build",
    ),
    a(
        "cmake-build",
        "cmake-build-release",
        &["CMakeLists.txt"],
        true,
        "cmake --build",
    ),
    Artifact {
        kind: "dotnet-bin",
        folder: "bin",
        markers: &[],
        marker_exts: &["csproj", "fsproj", "vbproj"],
        safe: false,
        how_back: "dotnet build",
    },
    Artifact {
        kind: "dotnet-obj",
        folder: "obj",
        markers: &[],
        marker_exts: &["csproj", "fsproj", "vbproj"],
        safe: true,
        how_back: "dotnet build",
    },
];

/// Folder names never descended into while looking for projects.
const SKIP_DESCEND: &[&str] = &[
    "node_modules",
    "target",
    "venv",
    ".venv",
    "build",
    "dist",
    "Pods",
    ".gradle",
    ".git",
    "vendor",
    "deps",
    "_build",
    ".dart_tool",
    "bin",
    "obj",
    "snap",
    "Library",
    ".cache",
    ".local",
    ".var",
    ".npm",
    ".cargo",
    ".rustup",
    "go",
    ".m2",
];

pub fn artifact_by(kind: &str, folder: &str) -> Option<&'static Artifact> {
    ARTIFACTS
        .iter()
        .find(|a| a.kind == kind && a.folder == folder)
}

fn has_markers(root: &Path, a: &Artifact) -> bool {
    if !a.markers.is_empty() {
        return a.markers.iter().any(|m| is_real_file(&root.join(m)));
    }
    children(root).iter().any(|c| {
        c.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| a.marker_exts.contains(&e))
    })
}

/// Last time anything in the project changed: its own files two levels deep
/// (artifact folders left out) and git activity.
pub fn last_activity(root: &Path) -> i64 {
    let mut newest = 0i64;
    let artifact_names: Vec<&str> = ARTIFACTS
        .iter()
        .map(|a| a.folder.split('/').next().unwrap_or(a.folder))
        .collect();
    for e in walkdir::WalkDir::new(root)
        .max_depth(2)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            let n = e.file_name().to_string_lossy();
            e.depth() == 0 || (!artifact_names.contains(&n.as_ref()) && n != ".git")
        })
        .flatten()
    {
        if let Ok(m) = e.metadata() {
            use std::os::unix::fs::MetadataExt;
            newest = newest.max(m.mtime());
        }
    }
    for g in [
        ".git/HEAD",
        ".git/index",
        ".git/logs/HEAD",
        ".git/FETCH_HEAD",
        ".git/ORIG_HEAD",
    ] {
        newest = newest.max(mtime(&root.join(g)).unwrap_or(0));
    }
    newest
}

/// Days without a change after which a project's rebuildable folders count as
/// Safe to Clean. "Show all" (0) lists every project but keeps the default
/// threshold for what is Safe, so a project in use is never Safe.
pub const DEFAULT_STALE_DAYS: u32 = 90;

pub fn safe_after_days(stale_days: u32) -> i64 {
    if stale_days == 0 {
        DEFAULT_STALE_DAYS as i64
    } else {
        stale_days as i64
    }
}

/// Whether the project has had no change for `days`.
pub fn is_stale(last_activity: i64, days: i64) -> bool {
    now() - last_activity > days * 86400
}

pub fn git_busy(root: &Path) -> bool {
    let git = root.join(".git");
    [
        "index.lock",
        "HEAD.lock",
        "MERGE_HEAD",
        "rebase-merge",
        "rebase-apply",
    ]
    .iter()
    .any(|n| crate::fsutil::exists_no_follow(&git.join(n)))
}

/// Built-in project roots, each with how deep to look.
pub fn roots(env: &Env, added: &[PathBuf]) -> Vec<(PathBuf, usize)> {
    let mut v: Vec<(PathBuf, usize)> = vec![(env.home.clone(), 1)];
    for n in [
        "Projects",
        "projects",
        "dev",
        "Dev",
        "Developer",
        "code",
        "Code",
        "src",
        "source",
        "workspace",
        "work",
        "git",
        "repos",
        "github",
    ] {
        v.push((env.h(n), 4));
    }
    v.push((env.user_dir("DOCUMENTS", "Documents"), 4));
    v.push((env.user_dir("DESKTOP", "Desktop"), 4));
    for a in added {
        if is_real_dir(a) {
            v.push((a.clone(), 12));
        }
    }
    v.retain(|(p, _)| is_real_dir(p));
    v
}

/// Walk the roots and return (project root, artifact) pairs.
pub fn find_artifacts(env: &Env, added: &[PathBuf]) -> Vec<(PathBuf, PathBuf, &'static Artifact)> {
    let mut out = vec![];
    let mut seen = std::collections::HashSet::new();
    for (root, depth) in roots(env, added) {
        let walker = walkdir::WalkDir::new(&root)
            .max_depth(depth)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| {
                let n = e.file_name().to_string_lossy();
                e.depth() == 0
                    || (e.file_type().is_dir()
                        && !n.starts_with('.')
                        && !SKIP_DESCEND.contains(&n.as_ref()))
            });
        for e in walker.flatten() {
            if !e.file_type().is_dir() {
                continue;
            }
            let dir = e.path();
            if dir == env.home {
                continue;
            }
            if super::large::is_off_limits(dir) {
                continue;
            }
            for a in ARTIFACTS {
                let art = dir.join(a.folder);
                if is_real_dir(&art) && has_markers(dir, a) && seen.insert(art.clone()) {
                    out.push((dir.to_path_buf(), art, a));
                }
            }
        }
    }
    out
}

pub fn scan(ctx: &ScanContext, sink: Sink) {
    let env = &ctx.env;
    let in_use = InUse::snapshot();
    let stale_days = ctx.settings.stale_days as i64;
    let mut items = vec![];
    let mut activity: std::collections::HashMap<PathBuf, i64> = Default::default();
    for (root, art, a) in find_artifacts(env, &ctx.settings.other_folders) {
        if ctx.excluded(&art) || in_use.touches(&root) || git_busy(&root) {
            continue;
        }
        let last = *activity
            .entry(root.clone())
            .or_insert_with(|| last_activity(&root));
        if stale_days > 0 && !is_stale(last, stale_days) {
            continue;
        }
        let stale = is_stale(last, safe_after_days(ctx.settings.stale_days));
        let in_home = env.is_in_home(&root)
            && !ctx
                .settings
                .other_folders
                .iter()
                .any(|f| root.starts_with(f) && !env.is_in_home(f));
        let safety = if a.safe && stale && in_home {
            SafetyLevel::Safe
        } else {
            SafetyLevel::CheckFirst
        };
        let mut it = Item::new(
            art.clone(),
            file_name(&root),
            Category::DevTools,
            Rule::Project {
                kind: a.kind.to_string(),
                root: root.clone(),
            },
        )
        .with_safety(safety)
        .section(tr("Developer Projects"))
        .icon("folder-symbolic")
        .explain("project-artifact")
        .detail(format!("{} · {}", a.folder, env.display(&root)));
        it.modified = Some(last);
        if !in_home {
            it.note = Some(tr("Outside your home folder, so it is always Check First."));
        }
        it.labels.push(a.how_back.to_string());
        items.push(it);
    }
    for wt in orphan_worktrees(env, &ctx.settings.other_folders) {
        if ctx.excluded(&wt) || in_use.touches(&wt) {
            continue;
        }
        items.push(
            Item::new(
                wt.clone(),
                file_name(&wt),
                Category::DevTools,
                Rule::OrphanWorktree,
            )
            .with_safety(SafetyLevel::CheckFirst)
            .section(tr("Orphaned Git Worktrees"))
            .icon("brand:git")
            .explain("orphan-worktree")
            .detail(env.display(&wt)),
        );
    }
    sized(items, sink);
}

pub fn recheck(
    kind: &str,
    root: &Path,
    path: &Path,
    safety: SafetyLevel,
    ctx: &GateContext,
) -> Result<(), Refusal> {
    let env = &ctx.env;
    let folder = path
        .strip_prefix(root)
        .map_err(|_| Refusal::NotRecognized)?;
    let a = artifact_by(kind, &folder.to_string_lossy()).ok_or(Refusal::NotRecognized)?;
    if !is_real_dir(path) || !has_markers(root, a) {
        return Err(Refusal::NotRecognized);
    }
    // The project must still be under a root Purge walks (home, or a saved folder).
    let base = link_base(path, env, &ctx.added_folders).ok_or(Refusal::NotRecognized)?;
    refuse_links(path, base)?;
    if super::large::is_off_limits(root) {
        return Err(Refusal::NotRecognized);
    }
    if !ctx.in_use.readable || ctx.in_use.touches(root) || git_busy(root) {
        return Err(Refusal::InUse);
    }
    // Safe to Clean was earned by being untouched; the list may be old, so
    // check that it still is.
    if safety == SafetyLevel::Safe
        && !is_stale(last_activity(root), safe_after_days(ctx.stale_days))
    {
        return Err(Refusal::Changed);
    }
    Ok(())
}

// ---- worktrees ----

/// Where AI coding tools keep worktrees.
fn worktree_candidates(env: &Env, added: &[PathBuf]) -> Vec<PathBuf> {
    let mut v = vec![];
    for (base, depth) in [
        (".cursor/worktrees", 2),
        (".codex/worktrees", 2),
        ("conductor/workspaces", 2),
        (".t3/worktrees", 2),
        (".claude/worktrees", 1),
    ] {
        let root = env.h(base);
        let mut level = vec![root];
        for _ in 0..depth {
            level = level.iter().flat_map(|d| child_dirs(d)).collect();
        }
        v.extend(level);
    }
    // Claude Code keeps worktrees inside the repository: <repo>/.claude/worktrees/<name>
    for (root, _, _) in find_artifacts_shallow(env, added) {
        v.extend(child_dirs(&root.join(".claude/worktrees")));
    }
    v.retain(|p| is_real_file(&p.join(".git")));
    v
}

fn find_artifacts_shallow(env: &Env, added: &[PathBuf]) -> Vec<(PathBuf, (), ())> {
    let mut out = vec![];
    for (root, depth) in roots(env, added) {
        for e in walkdir::WalkDir::new(&root)
            .max_depth(depth.min(4))
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| {
                let n = e.file_name().to_string_lossy();
                e.depth() == 0
                    || (e.file_type().is_dir()
                        && !n.starts_with('.')
                        && !SKIP_DESCEND.contains(&n.as_ref()))
            })
            .flatten()
        {
            if is_real_dir(&e.path().join(".claude/worktrees")) {
                out.push((e.path().to_path_buf(), (), ()));
            }
        }
    }
    out
}

/// A worktree is orphaned when the repository no longer lists it: its
/// `gitdir` is gone, or no longer points back at this worktree.
pub fn is_orphan_worktree(wt: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(wt.join(".git")) else {
        return false;
    };
    let Some(gitdir) = text
        .trim()
        .strip_prefix("gitdir:")
        .map(|s| PathBuf::from(s.trim()))
    else {
        return false;
    };
    let gitdir = if gitdir.is_absolute() {
        gitdir
    } else {
        wt.join(gitdir)
    };
    if !gitdir.exists() {
        return true;
    }
    match std::fs::read_to_string(gitdir.join("gitdir")) {
        Ok(back) => {
            let back = PathBuf::from(back.trim());
            let expected = wt.join(".git");
            back != expected
                && std::fs::canonicalize(&back).ok() != std::fs::canonicalize(&expected).ok()
        }
        Err(_) => true,
    }
}

pub fn orphan_worktrees(env: &Env, added: &[PathBuf]) -> Vec<PathBuf> {
    worktree_candidates(env, added)
        .into_iter()
        .filter(|w| is_orphan_worktree(w))
        .collect()
}

pub fn recheck_worktree(path: &Path, ctx: &GateContext) -> Result<(), Refusal> {
    if !worktree_candidates(&ctx.env, &ctx.added_folders)
        .iter()
        .any(|p| p == path)
        || !is_orphan_worktree(path)
    {
        return Err(Refusal::NotRecognized);
    }
    if !ctx.in_use.readable || ctx.in_use.touches(path) {
        return Err(Refusal::InUse);
    }
    let base = link_base(path, &ctx.env, &ctx.added_folders).ok_or(Refusal::NotRecognized)?;
    refuse_links(path, base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Settings;

    fn age(p: &Path, days: i64) {
        let t = now() - days * 86400;
        let ts = [
            libc::timespec {
                tv_sec: t,
                tv_nsec: 0,
            },
            libc::timespec {
                tv_sec: t,
                tv_nsec: 0,
            },
        ];
        for e in walkdir::WalkDir::new(p)
            .contents_first(true)
            .into_iter()
            .flatten()
        {
            let c = std::ffi::CString::new(e.path().as_os_str().as_encoded_bytes()).unwrap();
            unsafe {
                libc::utimensat(
                    libc::AT_FDCWD,
                    c.as_ptr(),
                    ts.as_ptr(),
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            };
        }
    }

    #[test]
    fn stale_projects_appear_fresh_ones_do_not() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        let old = env.h("Projects/old-app");
        std::fs::create_dir_all(old.join("node_modules/x")).unwrap();
        std::fs::write(old.join("package.json"), "{}").unwrap();
        std::fs::write(old.join("node_modules/x/i.js"), vec![0u8; 4096]).unwrap();
        age(&old, 400);
        let fresh = env.h("Projects/new-app");
        std::fs::create_dir_all(fresh.join("target/debug")).unwrap();
        std::fs::write(fresh.join("Cargo.toml"), "").unwrap();
        std::fs::write(fresh.join("target/debug/b"), vec![0u8; 4096]).unwrap();
        // no marker: a random "target" folder is not offered
        let notproj = env.h("Projects/photos/target");
        std::fs::create_dir_all(&notproj).unwrap();
        std::fs::write(notproj.join("a.jpg"), vec![0u8; 4096]).unwrap();
        age(&env.h("Projects/photos"), 400);

        let ctx = ScanContext {
            env: env.clone(),
            settings: Settings {
                stale_days: 90,
                ..Default::default()
            },
        };
        let items = std::sync::Mutex::new(vec![]);
        scan(&ctx, &|i| items.lock().unwrap().push(i));
        let items = items.into_inner().unwrap();
        assert_eq!(
            items.len(),
            1,
            "{:?}",
            items.iter().map(|i| &i.id).collect::<Vec<_>>()
        );
        assert_eq!(items[0].path(), old.join("node_modules"));
        assert_eq!(items[0].safety, SafetyLevel::Safe);

        let g = GateContext::test(&env);
        assert!(crate::safety::recheck(&items[0], items[0].path(), &g).is_ok());
        let busy = GateContext {
            in_use: InUse {
                paths: vec![old.clone()],
                readable: true,
            },
            ..g
        };
        assert_eq!(
            crate::safety::recheck(&items[0], items[0].path(), &busy),
            Err(Refusal::InUse)
        );

        // Worked on since the scan: a Safe item is no longer taken.
        std::fs::write(old.join("index.js"), "x").unwrap();
        let g = GateContext::test(&env);
        assert_eq!(
            crate::safety::recheck(&items[0], items[0].path(), &g),
            Err(Refusal::Changed)
        );
    }

    #[test]
    fn show_all_never_makes_a_fresh_project_safe() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        let fresh = env.h("Projects/new-app");
        std::fs::create_dir_all(fresh.join("node_modules/x")).unwrap();
        std::fs::write(fresh.join("package.json"), "{}").unwrap();
        std::fs::write(fresh.join("node_modules/x/i.js"), vec![0u8; 4096]).unwrap();
        let ctx = ScanContext {
            env: env.clone(),
            settings: Settings {
                stale_days: 0,
                ..Default::default()
            },
        };
        let items = std::sync::Mutex::new(vec![]);
        scan(&ctx, &|i| items.lock().unwrap().push(i));
        let items = items.into_inner().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].safety, SafetyLevel::CheckFirst);
        assert!(!items[0].counts_as_safe_cleanup());
    }

    #[test]
    fn worktree_orphan_detection() {
        let t = tempfile::tempdir().unwrap();
        let wt = t.path().join("wt");
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(
            wt.join(".git"),
            format!(
                "gitdir: {}\n",
                t.path().join("repo/.git/worktrees/wt").display()
            ),
        )
        .unwrap();
        assert!(is_orphan_worktree(&wt));
        let gd = t.path().join("repo/.git/worktrees/wt");
        std::fs::create_dir_all(&gd).unwrap();
        std::fs::write(
            gd.join("gitdir"),
            format!("{}\n", wt.join(".git").display()),
        )
        .unwrap();
        assert!(!is_orphan_worktree(&wt));
    }
}
