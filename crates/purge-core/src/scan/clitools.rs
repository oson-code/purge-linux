//! Command-Line Tools. Tools a script installed go to the Trash: the tool's
//! folder in your home folder, the commands in ~/.local/bin that start it, and
//! its systemd user units. Tools a package manager installed (pipx, uv, cargo,
//! npm, Homebrew) are removed by that manager's own uninstall, for good.

use super::{ScanContext, Sink};
use crate::env::Env;
use crate::fsutil::{children, disk_size, file_name, is_link, is_real_dir, is_real_file, which};
use crate::i18n::tr;
use crate::model::{Category, Item, Removal, Rule};
use crate::process::run_ok;
use crate::safety::{refuse_links, GateContext, Refusal, SafetyLevel};
use std::path::{Path, PathBuf};

/// Tools whose folder the shim rule can't see. Each names one exact folder.
const CATALOG: &[(&str, &str, &[&str], &[&str])] = &[
    (
        "Claude Code",
        "~/.local/share/claude",
        &["~/.local/bin/claude"],
        &["~/.claude", "~/.claude.json"],
    ),
    (
        "Cursor Agent",
        "~/.local/share/cursor-agent",
        &["~/.local/bin/cursor-agent", "~/.local/bin/agent"],
        &["~/.cursor"],
    ),
    (
        "opencode",
        "~/.opencode",
        &[],
        &["~/.local/share/opencode", "~/.config/opencode"],
    ),
    ("Bun", "~/.bun", &[], &[]),
    ("Deno", "~/.deno", &[], &[]),
];

/// Folders never offered whole: shared with other tools, or a version manager's.
const NEVER: &[&str] = &[
    "~/.config",
    "~/.local",
    "~/.local/share",
    "~/.local/bin",
    "~/.cache",
    "~/.gemini",
    "~/.nvm",
    "~/.pyenv",
    "~/.rustup",
    "~/.cargo",
    "~/.npm",
    "~/.volta",
    "~/.sdkman",
    "~/.asdf",
    "~/.local/share/mise",
    "~/.ollama",
    "~/.lmstudio",
    "~/.git",
    "~/.ssh",
    "~/.gnupg",
    "~/.var",
    "~/snap",
    "~/go",
];

pub struct Tool {
    pub name: String,
    pub folder: PathBuf,
    pub shims: Vec<PathBuf>,
    pub units: Vec<PathBuf>,
    pub kept: Vec<PathBuf>,
}

fn never(env: &Env, p: &Path) -> bool {
    NEVER
        .iter()
        .any(|n| crate::catalog::expand_xdg(env, n).as_path() == p)
        || p == env.home
        || is_real_dir(&p.join(".git"))
        || is_real_dir(&p.join("models"))
}

/// The tool folder a shim in ~/.local/bin points into: `~/.<tool>` or
/// `~/.local/share/<tool>`, when the program it runs is inside it.
fn shim_folder(env: &Env, shim: &Path) -> Option<PathBuf> {
    let target = std::fs::read_link(shim).ok()?;
    let target = if target.is_absolute() {
        target
    } else {
        shim.parent()?.join(target)
    };
    let rel = target.strip_prefix(&env.home).ok()?;
    let comps: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let folder = if comps
        .first()
        .is_some_and(|c| c.starts_with('.') && c != ".local")
    {
        env.home.join(&comps[0])
    } else if comps.len() >= 3 && comps[0] == ".local" && comps[1] == "share" {
        env.data.join(&comps[2])
    } else {
        return None;
    };
    let ok = is_real_dir(&folder)
        && !is_link(&folder)
        && (is_real_file(&target) || is_link(&target))
        && target.starts_with(&folder)
        && !never(env, &folder);
    ok.then_some(folder)
}

fn units_for(env: &Env, folder: &Path) -> Vec<PathBuf> {
    children(&env.config.join("systemd/user"))
        .into_iter()
        .filter(|u| {
            is_real_file(u)
                && std::fs::read_to_string(u)
                    .unwrap_or_default()
                    .lines()
                    .any(|l| {
                        l.trim_start().starts_with("ExecStart=")
                            && l.split_once('=')
                                .map(|(_, v)| v.trim_start_matches(['-', '@', '+', '!']))
                                .and_then(|v| v.split_whitespace().next())
                                .is_some_and(|prog| Path::new(prog).starts_with(folder))
                    })
        })
        .collect()
}

pub fn standalone_tools(env: &Env) -> Vec<Tool> {
    let mut tools: Vec<Tool> = vec![];
    for (name, folder, shims, kept) in CATALOG {
        let folder = crate::catalog::expand_xdg(env, folder);
        if !is_real_dir(&folder) || never(env, &folder) {
            continue;
        }
        let shims: Vec<PathBuf> = shims
            .iter()
            .map(|s| crate::catalog::expand_xdg(env, s))
            .filter(|s| shim_folder(env, s).as_ref() == Some(&folder))
            .collect();
        tools.push(Tool {
            name: name.to_string(),
            units: units_for(env, &folder),
            folder,
            shims,
            kept: kept.iter().map(|k| env.expand(k)).collect(),
        });
    }
    for shim in children(&env.h(".local/bin")) {
        let Some(folder) = shim_folder(env, &shim) else {
            continue;
        };
        if let Some(t) = tools.iter_mut().find(|t| t.folder == folder) {
            if !t.shims.contains(&shim) {
                t.shims.push(shim);
            }
            continue;
        }
        let name = file_name(&folder).trim_start_matches('.').to_string();
        tools.push(Tool {
            name,
            units: units_for(env, &folder),
            folder,
            shims: vec![shim],
            kept: vec![],
        });
    }
    tools
}

pub fn is_valid_package(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.len() < 214
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.@/".contains(c))
        && !s.contains("..")
}

/// (manager, package) pairs from each manager's own list.
pub fn managed_tools(env: &Env) -> Vec<(&'static str, String)> {
    if env.sandboxed {
        return vec![];
    }
    let mut v = vec![];
    if which("pipx").is_some() {
        for l in run_ok(&["pipx", "list", "--short"], 20)
            .unwrap_or_default()
            .lines()
        {
            if let Some(n) = l.split_whitespace().next() {
                v.push(("pipx", n.to_string()));
            }
        }
    }
    if which("uv").is_some() {
        for l in run_ok(&["uv", "tool", "list"], 20)
            .unwrap_or_default()
            .lines()
        {
            if !l.starts_with('-') && !l.starts_with(' ') {
                if let Some(n) = l.split_whitespace().next() {
                    v.push(("uv", n.to_string()));
                }
            }
        }
    }
    if which("cargo").is_some() {
        for l in run_ok(&["cargo", "install", "--list"], 20)
            .unwrap_or_default()
            .lines()
        {
            if !l.starts_with(' ') {
                if let Some(n) = l.split_whitespace().next() {
                    v.push(("cargo", n.to_string()));
                }
            }
        }
    }
    if which("npm").is_some() {
        for l in run_ok(&["npm", "ls", "-g", "--depth=0", "--parseable"], 30)
            .unwrap_or_default()
            .lines()
            .skip(1)
        {
            let p = Path::new(l.trim());
            let n = match p.parent().map(file_name) {
                Some(scope) if scope.starts_with('@') => format!("{scope}/{}", file_name(p)),
                _ => file_name(p),
            };
            if n != "npm" && n != "corepack" && !n.is_empty() {
                v.push(("npm", n));
            }
        }
    }
    if which("brew").is_some() {
        for l in run_ok(&["brew", "list", "--formula", "-1"], 30)
            .unwrap_or_default()
            .lines()
        {
            v.push(("brew", l.trim().to_string()));
        }
    }
    v.retain(|(_, n)| is_valid_package(n));
    v
}

pub fn uninstall_argv(manager: &str, pkg: &str) -> Vec<String> {
    let mut v: Vec<String> = match manager {
        "pipx" => vec!["pipx", "uninstall"],
        "uv" => vec!["uv", "tool", "uninstall"],
        "cargo" => vec!["cargo", "uninstall"],
        "npm" => vec!["npm", "uninstall", "-g"],
        "brew" => vec!["brew", "uninstall", "--formula"],
        _ => vec![],
    }
    .into_iter()
    .map(String::from)
    .collect();
    v.push(pkg.to_string());
    v
}

pub fn scan(ctx: &ScanContext, sink: Sink) {
    let env = &ctx.env;
    for t in standalone_tools(env) {
        if ctx.excluded(&t.folder) {
            continue;
        }
        let mut it = Item::new(
            t.folder.clone(),
            t.name.clone(),
            Category::CliTools,
            Rule::CliTool {
                name: t.name.clone(),
            },
        )
        .with_safety(SafetyLevel::CheckFirst)
        .section(tr("Installed by a script"))
        .icon("utilities-terminal-symbolic")
        .detail(env.display(&t.folder));
        it.paths.extend(t.shims.iter().cloned());
        it.paths.extend(t.units.iter().cloned());
        it.size = disk_size(&t.folder);
        if !t.kept.is_empty() {
            it.note = Some(format!(
                "{} {}",
                tr("Settings that stay:"),
                t.kept
                    .iter()
                    .map(|k| env.display(k))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        sink(it);
    }
    for (mgr, pkg) in managed_tools(env) {
        let mut it = Item::new(
            PathBuf::new(),
            pkg.clone(),
            Category::CliTools,
            Rule::CliTool {
                name: format!("{mgr}:{pkg}"),
            },
        )
        .removal(Removal::Command {
            argv: uninstall_argv(mgr, &pkg),
        })
        .section(match mgr {
            "pipx" => "pipx".to_string(),
            "uv" => "uv".to_string(),
            "cargo" => "Cargo".to_string(),
            "npm" => "npm".to_string(),
            _ => "Homebrew".to_string(),
        })
        .icon("package-x-generic-symbolic")
        .detail(uninstall_argv(mgr, &pkg).join(" "));
        it.paths = vec![];
        it.id = format!("cli:{mgr}:{pkg}");
        it.preselected = false;
        sink(it);
    }
}

pub fn recheck(name: &str, path: &Path, ctx: &GateContext) -> Result<(), Refusal> {
    let env = &ctx.env;
    let tool = standalone_tools(env)
        .into_iter()
        .find(|t| t.name == name)
        .ok_or(Refusal::NotRecognized)?;
    let is_part = tool.folder == path
        || tool.shims.iter().any(|s| s == path)
        || tool.units.iter().any(|u| u == path);
    if !is_part {
        return Err(Refusal::NotRecognized);
    }
    if !ctx.in_use.readable || ctx.in_use.touches(&tool.folder) {
        return Err(Refusal::InUse);
    }
    // A shim is itself a link; only the folders above it must not be.
    let check = if tool.shims.iter().any(|s| s == path) {
        path.parent().unwrap_or(path)
    } else {
        path
    };
    refuse_links(check, &env.home)
}

/// Stop the tool's user units before its folder moves.
pub fn stop_units(units: &[PathBuf]) {
    for u in units {
        let _ = run_ok(
            &["systemctl", "--user", "disable", "--now", &file_name(u)],
            20,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shim_pairs_with_its_folder() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        let folder = env.h(".mytool");
        std::fs::create_dir_all(folder.join("bin")).unwrap();
        std::fs::write(folder.join("bin/mytool"), b"#!/bin/sh").unwrap();
        std::fs::create_dir_all(env.h(".local/bin")).unwrap();
        std::os::unix::fs::symlink(folder.join("bin/mytool"), env.h(".local/bin/mytool")).unwrap();
        // a shim into a shared folder is never paired
        std::fs::create_dir_all(env.h(".nvm/bin")).unwrap();
        std::fs::write(env.h(".nvm/bin/node"), b"").unwrap();
        std::os::unix::fs::symlink(env.h(".nvm/bin/node"), env.h(".local/bin/node")).unwrap();
        let tools = standalone_tools(&env);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].folder, folder);
        assert_eq!(tools[0].shims, vec![env.h(".local/bin/mytool")]);
        assert!(!is_valid_package("--force"));
    }
}
