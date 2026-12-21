# Purge for Linux

**Free up your computer. Safely.**

A free, open-source GNOME app that clears the cache and junk your computer piles up on its own. Files go to the Trash by default, so you can put them back. It is a Linux port of [Purge for Mac](https://github.com/jithin-sabu/purge-app) by Jithin Sabu, rebuilt in Rust with GTK 4 and libadwaita. It keeps the Mac app's features and safety rules, and uses the Linux way of doing things where macOS has its own.

## Features

### Overview
- One bar for the whole disk, with used, free and total read from the volume. App Caches, Dev Tools, Large Files, installed apps and leftovers each get their own segment, and the rest is shown as everything else.
- A row per category with its size and share of the disk. Click one to open its tab.
- **Everything else** opens a read-only page: four figures (freed in another app, your files, left alone, managed by the system) over a treemap of each group's biggest folders. Point at a tile to name it; click it to show it in Files or open the owning app.
- **Scan Everything** (Ctrl+Shift+R) scans each category one at a time. Opening Purge does the same on its own.
- **Hidden in System**: APT's downloaded packages, the system journal, core dumps, old Snap revisions, unused Flatpak runtimes, and **Timeshift / Snapper snapshots**. Purge never removes the newest snapshot.
- **Clean Safe Items** moves every Safe to Clean item to the Trash after one confirmation.

### App Caches
`~/.cache` (by the XDG rules), Flatpak app caches (`~/.var/app/*/cache`), Snap app caches, the Chromium caches of browsers and Electron apps (VS Code, Slack, Discord, …) recognised by their on-disk layout, thumbnails, shader caches, Steam's shader and web caches, Telegram's media cache, unfinished downloads, your crash reports in `/var/crash`, and System Junk. Each row has a friendly name, a brand icon and a plain-language explanation. Several locations of one app's cache are merged into one row, and results stream in as they are found.

### Dev Tools
- **Global caches**: npm, pnpm, Yarn, Bun, Deno, pip, uv, Poetry, Pipenv, pre-commit, Cargo, sccache, ccache, Go (build cache, and the module cache gated like the Mac app's), Gradle, Maven, sbt/Coursier, Dart/Flutter pub, Composer, RubyGems, Bundler, NuGet, Terraform, Bazel, JetBrains, VS Code, Cursor, VSCodium, clangd, Playwright, Puppeteer, Cypress, Electron, and Docker's build cache.
- **Older versions**: nvm, pyenv, rustup, uv Python versions and VS Code Server builds that are not the default, not pinned, not the newest and not running; older JetBrains IDE data.
- **Android emulators** (in place of iOS Simulators): one row per AVD. A running emulator is shown but can't be selected. **Android SDK** system images no AVD uses, and older build-tools and NDK versions.
- **Developer projects**: `node_modules`, Python environments, Rust `target`, Flutter, Gradle, Pods, Elixir, Maven, sbt, .NET, Zig, Haskell, Terraform and more, grouped by project. **Projects count as stale after** (1 month to 2 years, or Show all) is measured from the last change anywhere in the project, git activity included. A project a terminal or dev server works inside, or where git holds a lock, never appears.
- **Orphaned Git worktrees** left by Cursor, Codex, Conductor, T3 Code and Claude Code, once their repository no longer lists them.

### Large Files
Documents, Desktop, Downloads, Videos, Music and Pictures, VM folders (VirtualBox, GNOME Boxes, libvirt, VMware) and the folders you add in Settings, on local disks only. Search, size and last-used filters, category chips, **Duplicates** with **Delete Extra Copies** (one copy of each set always stays), sort, Open and Show in Files. Labels for installer images, disk images, virtual machines and unfinished downloads. **Local AI models** from Ollama (shared blobs counted once and never removed from under another model), Hugging Face, LM Studio, GPT4All, Jan, Whisper and PyTorch Hub, plus large weight files no known store claims.

### App Uninstaller
- Lists **APT, Flatpak, Snap and AppImage** apps, apps in `~/Applications` and the folders you add, and the Applications folder at the top of any drive you plug in. Core desktop packages are never offered. Apps from one source package show as one tile.
- Strict leftover matching in `~/.config`, `~/.local/share`, `~/.cache`, `~/.local/state`, Flatpak and Snap data, autostart entries and icons. A hidden folder in your home and anything another installed app still uses start unticked ("Kept, still used by …").
- A running app is asked to quit first, and only gracefully. If it won't, it stays installed and so do its leftovers.
- AppImages and apps in your folders go to the Trash. APT, Flatpak and Snap apps are removed by their package manager, for good, and the review sheet says so. The root helper simulates an APT removal first and refuses one that would take system packages with it.
- **Leftovers** of apps already gone, grouped by how Purge matched them. **Command-Line Tools**: script-installed tools (folder, `~/.local/bin` commands, systemd user units) to the Trash; pipx, uv, Cargo, npm and Homebrew tools through the manager's own uninstall.
- Optional: **Review leftovers when an app is deleted** (a small watcher), **Uninstall from the Files right-click menu** (a Nautilus extension), and dropping a `.desktop` file or AppImage on the window.

### Safety labels
| Label | Meaning |
|---|---|
| ✅ **Safe to Clean** | Known cache or rebuildable artifact |
| ⚠️ **Check First** | May be safe, but could cause inconvenience |

Anything removed for good is never Safe to Clean, so Clean Safe Items and scheduled cleans only ever move things to the Trash. Every row has its reasoning behind the ⓘ button.

### Cleaning
Clean Selected, Clean Safe Items, Clean Safe Files from the menu bar, and **scheduled cleaning** (weekly, monthly, every 3 months, or custom). A systemd user timer sends a reminder when a clean is due; the clean runs the next time you open Purge. It never cleans in the background. Purge never empties the Trash.

### Settings
General (menu bar companion, launch at login, start in the menu bar, appearance), Cleaning (schedule, stale projects, other folders to scan, excluded folders), Uninstalling (Files menu, where Purge looks for apps, deleted-app watcher, password-free admin helper), Updates and History (update checks, automatic installs, cleaning history with details), and Uninstall Purge.

### More
First-run onboarding, a menu bar companion (StatusNotifierItem; on GNOME it needs the AppIndicator extension), a GNOME Shell search provider (Scan for Junk, Clean Safe Junk, Uninstall *app*), a `purge-cli` for scripts, signed in-app updates, and English, Russian, Simplified Chinese and Turkish.

### Keyboard shortcuts
| Shortcut | Action |
|---|---|
| Ctrl+R | Scan the current tab (Scan Everything on the Overview) |
| Ctrl+Shift+R | Scan Everything |
| Ctrl+1–5 | Overview, App Caches, Dev Tools, Large Files, App Uninstaller |
| Ctrl+Alt+1–3 | Filter by All, Safe to Clean, Check First |
| Ctrl+F | Search |
| Ctrl+, | Settings |

## What is different from the Mac app
| Mac | Linux |
|---|---|
| `~/Library/Caches`, containers | XDG cache, Flatpak and Snap caches |
| iOS Simulators and runtimes | Android emulators and SDK packages |
| Xcode Metal Toolchain | Older JetBrains and VS Code Server versions |
| Time Machine local snapshots | Timeshift and Snapper snapshots |
| Homebrew cask uninstall | APT, Flatpak and Snap uninstall |
| Privileged helper (launchd) | `purge-helper` through pkexec and polkit |
| Finder Services menu | Nautilus extension |
| Shortcuts and Spotlight | GNOME Shell search provider and `purge-cli` |
| Sparkle updates | GitHub releases with an ed25519-signed .deb |
| Full Disk Access | Not needed. The admin helper covers system areas |
| Apple Intelligence models, Keep Only in iCloud | Not available on Linux |

## Install

Purge needs **GTK 4.18+** and **libadwaita 1.8+**: Ubuntu 25.10 or newer, Fedora 43 or newer, Debian testing, or a current rolling release. Get the files from the [latest release](../../releases/latest): `amd64` / `x86_64` for most PCs, `arm64` / `aarch64` for 64-bit ARM machines.

### Ubuntu and Debian, from the OSONCODE APT repository
```sh
sudo wget -qO /etc/apt/sources.list.d/osoncode.sources https://oson-code.github.io/apt/osoncode.sources
sudo apt update
sudo apt install purge
```
The repository has the `amd64` and `arm64` packages, and new versions then arrive with `sudo apt upgrade`. It is the one for every OSONCODE app, see [oson-code/apt](https://github.com/oson-code/apt).

### Ubuntu and Debian, from a downloaded .deb
```sh
sudo apt install ./purge_0.1.0_amd64.deb     # or purge_0.1.0_arm64.deb
```
apt pulls in what Purge needs. Updates install the same way, or from inside Purge (Settings → Updates) when the release is signed.

### Other distributions (.tar.gz)
```sh
tar xzf purge-0.1.0-linux-x86_64.tar.gz      # or ...-linux-aarch64.tar.gz
cd purge-0.1.0-linux-x86_64
sudo ./install.sh
```
Install GTK 4, libadwaita, polkit and curl from your distribution first; `install.sh` stops and lists any library that's missing. It puts the files in `/usr`, because pkexec only runs an admin helper from there. In-app updates install `.deb` packages, so on these systems update by installing the new archive the same way.

### Check the download
Every release has a `SHA256SUMS` file:
```sh
sha256sum -c --ignore-missing SHA256SUMS
```

### Uninstall
- From inside Purge: Settings → Uninstall Purge. It can also move your Purge settings and history to the Trash.
- .deb: `sudo apt remove purge`. To stop using the APT repository as well: `sudo rm /etc/apt/sources.list.d/osoncode.sources`
- .tar.gz: `sudo /usr/share/purge/uninstall.sh`

Your settings and history stay in `~/.local/share/purge` until you delete that folder.

### Build from source
```sh
sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev gettext   # Debian/Ubuntu
sudo dnf install gcc pkgconf-pkg-config gtk4-devel libadwaita-devel gettext          # Fedora
curl https://sh.rustup.rs -sSf | sh                                                  # Rust, if you don't have it

./scripts/build-release.sh     # dist/: the .deb, the .tar.gz and SHA256SUMS
sudo apt install ./dist/purge_0.1.0_amd64.deb
```
`./scripts/build-deb.sh` and `./scripts/build-tarball.sh` build one of them into `target/`. To try Purge without installing it, run `cargo run -p purge-gtk`; the admin helper and the search provider only work once it's installed.

## Command line
```sh
purge-cli scan [caches|dev|large|apps|leftovers|tools|all] [--json]
purge-cli clean-safe [--dry-run] [--yes]
purge-cli uninstall <app> [--yes]
purge-cli list-apps | history
```

## Development
- `crates/purge-core`: scanners, safety gates, the freedesktop Trash, stores. No UI.
- `crates/purge-gtk`: the libadwaita app. `crates/purge-helper`: the root helper. `crates/purge-watch`: the deleted-app watcher. `crates/purge-cli`: the command line.
- Every removal goes through `delete::delete_items`, which re-runs the rule that listed an item (`safety::recheck`) from disk right before it moves. A path behind a link is refused. Tests run on throwaway homes (`PURGE_HOME`) and never touch your files.
- `./scripts/check.sh` runs formatting, clippy, the tests and the translation checks. `./scripts/update-pot.sh` collects strings; `scripts/port-translations.py` brings over the Mac app's translations where the English matches.
- Signed updates: `purge-cli keygen`, then build with `PURGE_UPDATE_REPO=owner/repo PURGE_UPDATE_PUBKEY=<hex>` and sign with `PURGE_SIGNING_KEY=<file> ./scripts/build-release.sh`.

## Releases
CI (`.github/workflows/ci.yml`) runs `./scripts/check.sh` on every push and pull request.

Releases are built and signed on the maintainer's machine, where the signing key lives (`~/.config/purge-release/`, made once with `purge-cli keygen`). To release, set the version in `Cargo.toml`, commit, run `./scripts/check.sh`, then:
```sh
PURGE_UPDATE_REPO=oson-code/purge-linux \
PURGE_UPDATE_PUBKEY=$(cat ~/.config/purge-release/public.key) \
PURGE_SIGNING_KEY=~/.config/purge-release/signing.key \
PURGE_EXTRA_ARCHES=arm64 \
./scripts/build-release.sh

git tag -a v0.1.0 -m "Purge for Linux 0.1.0" && git push origin v0.1.0
gh release create v0.1.0 dist/* --verify-tag --title "Purge for Linux 0.1.0" --notes-file NOTES.md
gh api repos/oson-code/apt/dispatches -f event_type=release
```
The last command puts the new `.deb` files in the [OSONCODE APT repository](https://github.com/oson-code/apt) at once; without it they appear there within the hour. The repository takes the `.deb` files that the release's `SHA256SUMS` lists, and keeps the last 3 releases.
`PURGE_EXTRA_ARCHES=arm64` adds the arm64 `.deb` and `.tar.gz`, built by `scripts/build-in-docker.sh` in an Ubuntu container that QEMU emulates (Docker needed; slow, up to an hour). Leave it out of a release and people on ARM get no update from inside Purge. Every release must be signed with the same key: Purge installs an update only when its `.deb.sig` matches the public key built into the version already installed.

`.github/workflows/release.yml` builds the same files on GitHub instead. A tag push doesn't start it: run it by hand from the Actions tab with an existing tag. For signed in-app updates, it needs the public key as the repository variable `PURGE_UPDATE_PUBKEY` and the secret key as the repository secret `PURGE_SIGNING_KEY`. Without them, it builds with update checks off. With the repository secret `APT_REPO_TOKEN`, it also updates the APT repository at once.

MIT License. Onest font under the SIL Open Font License; brand icons from Simple Icons (CC0).
