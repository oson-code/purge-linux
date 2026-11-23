//! The built-in catalog of known cache and developer paths, and the
//! plain-language explanation shown for every row.

use crate::env::Env;
use crate::safety::SafetyLevel;
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::OnceLock;

#[derive(Clone, Debug, Deserialize)]
pub struct Entry {
    pub key: String,
    pub name: String,
    pub tag: String,
    pub kind: String,
    #[serde(default)]
    pub section: String,
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub brand: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    pub explanation: String,
}

impl Entry {
    pub fn safety(&self) -> SafetyLevel {
        if self.tag == "safe" {
            SafetyLevel::Safe
        } else {
            SafetyLevel::CheckFirst
        }
    }

    pub fn expanded(&self, env: &Env) -> Vec<PathBuf> {
        self.paths.iter().map(|p| expand_xdg(env, p)).collect()
    }

    pub fn empties_contents(&self) -> bool {
        self.mode.as_deref() == Some("contents")
    }

    pub fn icon(&self) -> String {
        kind_icon(&self.kind).to_string()
    }
}

/// `~/.cache`, `~/.config`, `~/.local/share` follow the XDG variables.
pub fn expand_xdg(env: &Env, p: &str) -> PathBuf {
    if let Some(r) = p.strip_prefix("~/.cache/") {
        return env.cache.join(r);
    }
    if let Some(r) = p.strip_prefix("~/.config/") {
        return env.config.join(r);
    }
    if let Some(r) = p.strip_prefix("~/.local/share/") {
        return env.data.join(r);
    }
    env.expand(p)
}

#[derive(Deserialize)]
struct File {
    entries: Vec<Entry>,
}

pub fn entries() -> &'static [Entry] {
    static C: OnceLock<Vec<Entry>> = OnceLock::new();
    C.get_or_init(|| {
        let f: File = serde_json::from_str(include_str!("../data/catalog.json"))
            .expect("catalog.json is valid");
        f.entries
    })
}

pub fn get(key: &str) -> Option<&'static Entry> {
    entries().iter().find(|e| e.key == key)
}

/// The explanation text for a key, translated.
pub fn explanation(key: &str) -> Option<String> {
    get(key).map(|e| crate::i18n::tr(&e.explanation))
}

/// Every path the catalog names, with its entry.
pub fn allowlist(env: &Env) -> Vec<(PathBuf, &'static Entry)> {
    entries()
        .iter()
        .flat_map(|e| e.expanded(env).into_iter().map(move |p| (p, e)))
        .collect()
}

pub fn kind_icon(kind: &str) -> &'static str {
    match kind {
        "updater" => "software-update-available-symbolic",
        "browser" => "web-browser-symbolic",
        "messaging" => "mail-unread-symbolic",
        "calls" => "camera-video-symbolic",
        "ai" => "starred-symbolic",
        "media" => "media-playback-start-symbolic",
        "photos" => "image-x-generic-symbolic",
        "store" => "system-software-install-symbolic",
        "design" => "applications-graphics-symbolic",
        "documents" => "x-office-document-symbolic",
        "cloud" => "weather-overcast-symbolic",
        "code" => "text-x-script-symbolic",
        "terminal" => "utilities-terminal-symbolic",
        "packages" => "package-x-generic-symbolic",
        "build" => "applications-engineering-symbolic",
        "devices" => "phone-symbolic",
        "logs" => "text-x-generic-symbolic",
        "games" => "applications-games-symbolic",
        "system" => "emblem-system-symbolic",
        _ => "folder-symbolic",
    }
}

/// Chromium cache folder names inside a profile (`Default`, `Profile 1`, …)
/// or directly in an Electron app's data folder. Service Worker caches are
/// not listed: they hold sites' offline data.
pub const CHROMIUM_CACHE_NAMES: &[&str] = &[
    "Cache",
    "Code Cache",
    "GPUCache",
    "ShaderCache",
    "GrShaderCache",
    "DawnCache",
    "DawnWebGPUCache",
    "DawnGraphiteCache",
    "GraphiteDawnCache",
    "component_crx_cache",
];

pub const CHROMIUM_DATA_MARKERS: &[&str] = &["Local State", "Network Persistent State"];

/// Names in `~/.cache` never offered as a generic cache entry, because they
/// hold models, keys, offline data, or are offered by a better rule.
pub const XDG_CACHE_NEVER: &[&str] = &[
    "huggingface",
    "torch",
    "whisper",
    "lm-studio",
    "gpt4all",
    "keyring",
    "gnome-keyring",
    "sessions",
    "ibus",
    "keepassxc",
    "flatpak",
    "purge",
    "evolution",
    "akonadi",
    "kwallet",
    "pypoetry",
    "JetBrains",
    "bazel",
    "Cypress",
    "ms-playwright",
    "puppeteer",
    "yarn",
    "pnpm",
    "pip",
    "uv",
    "go-build",
    "deno",
    "ccache",
    "sccache",
    "composer",
    "coursier",
    "node-gyp",
    "typescript",
    "electron",
    "electron-builder",
    "pre-commit",
    "golangci-lint",
    "clangd",
    "vscode-cpptools",
    "pipenv",
    "gem",
    "nvidia",
];
