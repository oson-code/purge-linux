use crate::safety::SafetyLevel;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Category {
    AppCaches,
    DevTools,
    LargeFiles,
    Apps,
    Leftovers,
    CliTools,
    System,
}

impl Category {
    pub fn title(self) -> String {
        use crate::i18n::tr;
        match self {
            Category::AppCaches => tr("App Caches"),
            Category::DevTools => tr("Dev Tools"),
            Category::LargeFiles => tr("Large Files"),
            Category::Apps => tr("Installed Apps"),
            Category::Leftovers => tr("Leftovers"),
            Category::CliTools => tr("Command-Line Tools"),
            Category::System => tr("Hidden in System"),
        }
    }
}

/// The rule that put an item on a list. The deletion gate re-runs this same
/// rule from disk before the move (`safety::recheck`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rule {
    /// A path from the built-in cache catalog (an allowlist entry).
    CacheCatalog { key: String },
    /// A direct child of the XDG cache folder that the catalog does not name.
    XdgCacheEntry,
    /// `~/.var/app/<id>/cache`, a Flatpak app's cache.
    FlatpakCache { app: String },
    /// `~/snap/<name>/common/.cache` or `~/snap/<name>/<rev>/.cache`.
    SnapCache { snap: String },
    /// A Chromium-shaped cache folder inside a browser or Electron profile.
    ChromiumCache,
    /// `*.crdownload`, `*.part` in Downloads.
    UnfinishedDownload,
    /// A global developer cache from the dev catalog.
    DevCache { key: String },
    /// Go's module cache, found the way Go finds it.
    GoModCache,
    /// An older version kept by nvm, pyenv, rustup, uv, ….
    OldToolVersion { tool: String },
    /// A rebuildable artifact folder inside a project.
    Project { kind: String, root: PathBuf },
    /// A git worktree an AI coding tool made and git no longer lists.
    OrphanWorktree,
    /// An Android Virtual Device (`~/.android/avd/<name>.avd` + `.ini`).
    AndroidAvd { name: String },
    /// An Android SDK system image or build-tools version.
    AndroidSdkPackage,
    /// An older IDE version's cache or plugins when a newer version exists.
    OldIdeVersion,
    /// A personal file the user picked in Large Files.
    LargeFile,
    /// A local AI model from a known store.
    AiModel { store: String },
    /// An installed app (desktop entry) and the way it is removed.
    App { app_id: String },
    /// A leftover matched to an installed app being uninstalled.
    AppLeftover { app_id: String },
    /// A leftover of an app that is no longer installed.
    OrphanLeftover { reason: String },
    /// A command-line tool's folder, shims and user units.
    CliTool { name: String },
    /// Something only the root helper may do (APT cache, journal, snapshots).
    Privileged { action: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Removal {
    /// Move every path to the Trash.
    Trash,
    /// Move each entry inside the folder to the Trash and keep the folder.
    TrashContents,
    /// Run a program (absolute path or a name looked up in PATH) with argv, no shell.
    /// These remove for good.
    Command { argv: Vec<String> },
    /// Ask the root helper to do an allowlisted action. These remove for good.
    Helper { action: String, arg: String },
}

impl Removal {
    pub fn is_permanent(&self) -> bool {
        match self {
            Removal::Trash | Removal::TrashContents => false,
            Removal::Command { .. } | Removal::Helper { .. } => true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FileKind {
    Video,
    Audio,
    Image,
    Pdf,
    Archive,
    Document,
    AiModel,
    VirtualMachine,
    DiskImage,
    Other,
}

impl FileKind {
    pub const ALL: [FileKind; 10] = [
        FileKind::Video,
        FileKind::Audio,
        FileKind::Image,
        FileKind::Pdf,
        FileKind::Archive,
        FileKind::Document,
        FileKind::AiModel,
        FileKind::VirtualMachine,
        FileKind::DiskImage,
        FileKind::Other,
    ];

    pub fn title(self) -> String {
        use crate::i18n::tr;
        match self {
            FileKind::Video => tr("Videos"),
            FileKind::Audio => tr("Audio"),
            FileKind::Image => tr("Images"),
            FileKind::Pdf => tr("PDFs"),
            FileKind::Archive => tr("Archives"),
            FileKind::Document => tr("Documents"),
            FileKind::AiModel => tr("AI Models"),
            FileKind::VirtualMachine => tr("Virtual Machines"),
            FileKind::DiskImage => tr("Disk Images"),
            FileKind::Other => tr("Other"),
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            FileKind::Video => "video-x-generic-symbolic",
            FileKind::Audio => "audio-x-generic-symbolic",
            FileKind::Image => "image-x-generic-symbolic",
            FileKind::Pdf => "x-office-document-symbolic",
            FileKind::Archive => "package-x-generic-symbolic",
            FileKind::Document => "text-x-generic-symbolic",
            FileKind::AiModel => "starred-symbolic",
            FileKind::VirtualMachine => "computer-symbolic",
            FileKind::DiskImage => "media-optical-symbolic",
            FileKind::Other => "text-x-generic-symbolic",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    /// Stable id: the first path, or a handle for things removed by command.
    pub id: String,
    pub paths: Vec<PathBuf>,
    pub name: String,
    /// Second line: a path or what the item is.
    pub detail: String,
    pub size: u64,
    pub modified: Option<i64>,
    pub accessed: Option<i64>,
    pub safety: SafetyLevel,
    pub category: Category,
    /// UI section within the tab (e.g. "Developer Projects").
    pub section: String,
    /// Icon name for the row.
    pub icon: String,
    /// Catalog key for the plain-language explanation.
    pub explanation: Option<String>,
    pub rule: Rule,
    pub removal: Removal,
    /// False for things shown only to count their space (a running emulator).
    pub selectable: bool,
    /// Whether review sheets tick it by default.
    pub preselected: bool,
    /// A short notice such as "Kept, still used by Firefox".
    pub note: Option<String>,
    /// Labels such as "Virtual machine", "Unfinished download".
    pub labels: Vec<String>,
    pub file_kind: Option<FileKind>,
    /// Duplicate set this file belongs to.
    pub dup_group: Option<u64>,
    /// The suggested copy to keep in its duplicate set.
    pub dup_keeper: bool,
    /// Second removal route offered next to the Trash (e.g. `flatpak uninstall`).
    pub alt_removal: Option<Removal>,
}

impl Item {
    pub fn new(path: PathBuf, name: impl Into<String>, category: Category, rule: Rule) -> Item {
        Item {
            id: path.to_string_lossy().into_owned(),
            paths: vec![path],
            name: name.into(),
            detail: String::new(),
            size: 0,
            modified: None,
            accessed: None,
            safety: SafetyLevel::CheckFirst,
            category,
            section: String::new(),
            icon: "folder-symbolic".into(),
            explanation: None,
            rule,
            removal: Removal::Trash,
            selectable: true,
            preselected: true,
            note: None,
            labels: vec![],
            file_kind: None,
            dup_group: None,
            dup_keeper: false,
            alt_removal: None,
        }
    }

    pub fn path(&self) -> &std::path::Path {
        self.paths
            .first()
            .map(|p| p.as_path())
            .unwrap_or(std::path::Path::new(""))
    }

    pub fn with_safety(mut self, s: SafetyLevel) -> Self {
        self.safety = s;
        self.enforce();
        self
    }

    pub fn section(mut self, s: impl Into<String>) -> Self {
        self.section = s.into();
        self
    }

    pub fn icon(mut self, s: impl Into<String>) -> Self {
        self.icon = s.into();
        self
    }

    pub fn detail(mut self, s: impl Into<String>) -> Self {
        self.detail = s.into();
        self
    }

    pub fn explain(mut self, key: impl Into<String>) -> Self {
        self.explanation = Some(key.into());
        self
    }

    pub fn removal(mut self, r: Removal) -> Self {
        self.removal = r;
        self.enforce();
        self
    }

    /// Anything removed for good is never Safe: Clean Safe Items and scheduled
    /// cleans only ever move things to the Trash.
    pub fn enforce(&mut self) {
        if self.removal.is_permanent() && self.safety == SafetyLevel::Safe {
            self.safety = SafetyLevel::CheckFirst;
        }
    }

    pub fn is_permanent(&self) -> bool {
        self.removal.is_permanent()
    }

    /// Items Clean Safe Items and scheduled cleans may take.
    pub fn counts_as_safe_cleanup(&self) -> bool {
        self.safety == SafetyLevel::Safe
            && self.selectable
            && !self.is_permanent()
            && matches!(self.category, Category::AppCaches | Category::DevTools)
            && !matches!(
                self.rule,
                Rule::AndroidAvd { .. }
                    | Rule::AndroidSdkPackage
                    | Rule::LargeFile
                    | Rule::AiModel { .. }
                    | Rule::OrphanWorktree
            )
    }
}
