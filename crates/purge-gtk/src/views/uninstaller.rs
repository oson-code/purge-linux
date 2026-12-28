//! App Uninstaller: Installed Apps as tiles, plus the Leftovers and
//! Command-Line Tools lists. Select apps, review every item, uninstall.

use super::scanlist::{Kind, ScanPage};
use crate::state::{spawn_bg, state, Event};
use crate::ui::{self, button, hbox, label, vbox};
use adw::prelude::*;
use purge_core::fsutil::format_size;
use purge_core::i18n::{fill, tr, trn};
use purge_core::model::{Category, Item};
use purge_core::scan::apps::{self, App, Source};
use purge_core::store::Trigger;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::rc::Rc;

/// An app tile, kept while the app looks the same.
struct Tile {
    child: gtk::FlowBoxChild,
    check: gtk::CheckButton,
    ids: Vec<String>,
}

/// What one tile shows.
struct TileSpec {
    key: u64,
    ids: Vec<String>,
    name: String,
    size: u64,
    icon: String,
    detail: String,
    note: Option<String>,
}

pub struct Uninstaller {
    pub widget: gtk::Box,
    flow: gtk::FlowBox,
    summary: gtk::Label,
    selected: RefCell<HashSet<String>>,
    search: RefCell<String>,
    sel_label: gtk::Label,
    go: gtk::Button,
    pub search_entry: gtk::SearchEntry,
    pub leftovers: Rc<ScanPage>,
    pub tools: Rc<ScanPage>,
    stack: adw::ViewStack,
    refresh: Rc<ui::Refresh>,
    tiles: RefCell<HashMap<u64, Tile>>,
    /// A hash of the tiles on screen, to skip rebuilding the same grid.
    shown: Cell<Option<u64>>,
}

fn suite_of(it: &Item) -> Option<String> {
    it.labels
        .iter()
        .find_map(|l| l.strip_prefix("suite:").map(String::from))
}

impl Uninstaller {
    pub fn new() -> Rc<Uninstaller> {
        let widget = vbox(0);
        let stack = adw::ViewStack::new();
        let switcher = adw::ViewSwitcher::new();
        switcher.set_stack(Some(&stack));
        switcher.set_policy(adw::ViewSwitcherPolicy::Wide);
        let top = hbox(12);
        top.set_margin_start(24);
        top.set_margin_end(24);
        top.set_margin_top(12);
        let titles = vbox(2);
        titles.append(&label(&tr("App Uninstaller"), &["page-title"]));
        let summary = label("", &["callout", "numbers"]);
        titles.append(&summary);
        top.append(&titles);
        top.append(&ui::spacer());
        top.append(&switcher);
        widget.append(&top);

        // Installed apps
        let installed = vbox(12);
        let controls = hbox(8);
        controls.set_margin_start(24);
        controls.set_margin_end(24);
        controls.set_margin_top(12);
        let search_entry = gtk::SearchEntry::new();
        search_entry.set_placeholder_text(Some(&tr("Search apps")));
        controls.append(&search_entry);
        controls.append(&ui::spacer());
        let scan = button(&tr("Scan"), &[]);
        controls.append(&scan);
        installed.append(&controls);
        let flow = gtk::FlowBox::new();
        flow.set_selection_mode(gtk::SelectionMode::None);
        flow.set_homogeneous(true);
        flow.set_min_children_per_line(2);
        flow.set_max_children_per_line(8);
        flow.set_column_spacing(12);
        flow.set_row_spacing(12);
        flow.set_valign(gtk::Align::Start);
        flow.set_margin_start(24);
        flow.set_margin_end(24);
        flow.set_margin_bottom(24);
        let sc = gtk::ScrolledWindow::new();
        sc.set_vexpand(true);
        sc.set_hscrollbar_policy(gtk::PolicyType::Never);
        sc.set_child(Some(&flow));
        installed.append(&sc);
        let hint = ui::wrap_label(&tr("Apps in other folders? Add them under Settings → Where Purge looks for apps. You can also drop an app's .desktop file or AppImage on this window."), &["callout"]);
        hint.set_margin_start(24);
        hint.set_margin_end(24);
        installed.append(&hint);
        let bar = hbox(8);
        bar.add_css_class("bottom-bar");
        let sel_label = label("", &["headline", "numbers"]);
        bar.append(&sel_label);
        bar.append(&ui::spacer());
        let go = button(&tr("Uninstall…"), &["primary-action"]);
        bar.append(&go);
        installed.append(&bar);
        stack.add_titled_with_icon(
            &installed,
            Some("installed"),
            &tr("Installed Apps"),
            "view-app-grid-symbolic",
        );

        let leftovers = ScanPage::new(Kind::Leftovers);
        stack.add_titled_with_icon(
            &leftovers.widget,
            Some("leftovers"),
            &tr("Leftovers"),
            "folder-symbolic",
        );
        let tools = ScanPage::new(Kind::Tools);
        stack.add_titled_with_icon(
            &tools.widget,
            Some("tools"),
            &tr("Command-Line Tools"),
            "utilities-terminal-symbolic",
        );
        stack.set_vexpand(true);
        widget.append(&stack);
        // The tiles only refresh while Installed Apps is on screen.
        let refresh = ui::Refresh::new(&installed);

        let me = Rc::new(Uninstaller {
            widget,
            flow,
            summary,
            selected: RefCell::new(HashSet::new()),
            search: RefCell::new(String::new()),
            sel_label,
            go,
            search_entry,
            leftovers,
            tools,
            stack,
            refresh,
            tiles: RefCell::new(HashMap::new()),
            shown: Cell::new(None),
        });
        {
            let m = Rc::downgrade(&me);
            me.refresh.set_run(move || {
                if let Some(m) = m.upgrade() {
                    m.rebuild();
                }
            });
        }
        {
            let m = Rc::downgrade(&me);
            me.search_entry.connect_search_changed(move |s| {
                if let Some(m) = m.upgrade() {
                    *m.search.borrow_mut() = s.text().to_lowercase();
                    m.rebuild();
                }
            });
        }
        scan.connect_clicked(|_| state().scan(Category::Apps));
        {
            let m = Rc::downgrade(&me);
            me.go.connect_clicked(move |_| {
                if let Some(m) = m.upgrade() {
                    let ids: Vec<String> = m.selected.borrow().iter().cloned().collect();
                    uninstall_ids(ids);
                }
            });
        }
        {
            let m = Rc::downgrade(&me);
            state().subscribe(move |e| {
                let Some(m) = m.upgrade() else { return };
                match e {
                    Event::ScanStarted(Category::Apps)
                    | Event::ScanProgress(Category::Apps)
                    | Event::ScanFinished(Category::Apps) => {
                        m.update_summary();
                        m.refresh.request();
                    }
                    Event::ScanStarted(_)
                    | Event::ScanProgress(_)
                    | Event::ScanFinished(_)
                    | Event::QueueChanged
                    | Event::SettingsChanged
                    | Event::Navigate(_) => {}
                    Event::Cleaned(_) => {
                        m.selected.borrow_mut().clear();
                        state().scan(Category::Apps);
                    }
                }
            });
        }
        me.update_summary();
        me.refresh.request();
        me
    }

    pub fn show_tab(&self, name: &str) {
        self.stack.set_visible_child_name(name);
    }

    pub fn focus_search(&self) {
        match self.stack.visible_child_name().as_deref() {
            Some("leftovers") => self.leftovers.focus_search(),
            Some("tools") => self.tools.focus_search(),
            Some(_) | None => {
                self.search_entry.grab_focus();
            }
        }
    }

    fn update_summary(&self) {
        let st = state();
        let scanning = st.is_scanning(Category::Apps);
        let (n, total) = st.with_items(Category::Apps, |items| {
            (items.len(), items.iter().map(|i| i.size).sum::<u64>())
        });
        self.summary.set_text(&if scanning && n == 0 {
            tr("Scanning…")
        } else {
            format!(
                "{} · {}",
                trn("{n} app", "{n} apps", n as u64),
                format_size(total)
            )
        });
    }

    /// The tiles to show, in order: one per app, or one per suite.
    fn tile_specs(&self, items: &[Item]) -> Vec<TileSpec> {
        let q = self.search.borrow().clone();
        let mut shown_suites: HashSet<String> = HashSet::new();
        let mut sorted: Vec<&Item> = items.iter().collect();
        sorted.sort_by_cached_key(|i| i.name.to_lowercase());
        let mut out = vec![];
        for it in sorted.into_iter().filter(|i| {
            q.is_empty()
                || i.name.to_lowercase().contains(&q)
                || i.detail.to_lowercase().contains(&q)
        }) {
            // Apps from one package source show as one tile.
            let (ids, name, size) = match suite_of(it) {
                Some(s) => {
                    if !shown_suites.insert(s.clone()) {
                        continue;
                    }
                    let members: Vec<&Item> = items
                        .iter()
                        .filter(|o| suite_of(o).as_deref() == Some(&s))
                        .collect();
                    let size = members.iter().map(|m| m.size).max().unwrap_or(0);
                    (
                        members.iter().map(|m| m.id.clone()).collect::<Vec<_>>(),
                        fill(
                            &tr("{name} ({n} apps)"),
                            &[("name", &s), ("n", &members.len().to_string())],
                        ),
                        size,
                    )
                }
                None => (vec![it.id.clone()], it.name.clone(), it.size),
            };
            let mut key = std::collections::hash_map::DefaultHasher::new();
            (&ids, &name, size, &it.icon, &it.detail, &it.note).hash(&mut key);
            out.push(TileSpec {
                key: key.finish(),
                ids,
                name,
                size,
                icon: it.icon.clone(),
                detail: it.detail.clone(),
                note: it.note.clone(),
            });
        }
        out
    }

    pub fn rebuild(self: &Rc<Self>) {
        self.refresh.clear();
        self.update_summary();
        let st = state();
        let scanning = st.is_scanning(Category::Apps);
        let (specs, empty) = st.with_items(Category::Apps, |items| {
            (self.tile_specs(items), items.is_empty())
        });
        let mut key = std::collections::hash_map::DefaultHasher::new();
        (empty, scanning && empty).hash(&mut key);
        for s in &specs {
            s.key.hash(&mut key);
        }
        let key = key.finish();
        // Rebuild the grid only when the tiles on it changed.
        if self.shown.replace(Some(key)) != Some(key) {
            self.flow.remove_all();
            let mut old = std::mem::take(&mut *self.tiles.borrow_mut());
            let mut now = HashMap::new();
            for spec in &specs {
                let tile = old.remove(&spec.key).unwrap_or_else(|| self.new_tile(spec));
                self.flow.append(&tile.child);
                now.insert(spec.key, tile);
            }
            if empty {
                let l = label(
                    &if scanning {
                        tr("Looking for apps…")
                    } else {
                        tr("Press Scan to list your apps.")
                    },
                    &["callout"],
                );
                self.flow.append(&l);
            }
            *self.tiles.borrow_mut() = now;
        }
        // Ticks follow the selection.
        let ticks: Vec<(gtk::CheckButton, bool)> = {
            let sel = self.selected.borrow();
            self.tiles
                .borrow()
                .values()
                .map(|t| (t.check.clone(), t.ids.iter().all(|i| sel.contains(i))))
                .collect()
        };
        for (check, on) in ticks {
            if check.is_active() != on {
                check.set_active(on);
            }
        }
        self.update_selection();
    }

    fn new_tile(self: &Rc<Self>, spec: &TileSpec) -> Tile {
        let tile = vbox(6);
        tile.add_css_class("app-tile");
        tile.set_size_request(150, 130);
        let check = gtk::CheckButton::new();
        check.set_halign(gtk::Align::End);
        let picked = spec.ids.iter().all(|i| self.selected.borrow().contains(i));
        check.set_active(picked);
        if picked {
            tile.add_css_class("selected");
        }
        tile.append(&check);
        let ic = ui::icon(&spec.icon, 48);
        ic.set_halign(gtk::Align::Center);
        tile.append(&ic);
        let n = label(&spec.name, &["row-title"]);
        n.set_xalign(0.5);
        n.set_ellipsize(gtk::pango::EllipsizeMode::End);
        n.set_max_width_chars(18);
        tile.append(&n);
        let s = label(
            &format!("{} · {}", format_size(spec.size), spec.detail),
            &["metadata"],
        );
        s.set_xalign(0.5);
        s.set_ellipsize(gtk::pango::EllipsizeMode::End);
        tile.append(&s);
        if let Some(note) = &spec.note {
            tile.set_tooltip_text(Some(note));
        }
        {
            let m = Rc::downgrade(self);
            let tile2 = tile.clone();
            let ids = spec.ids.clone();
            check.connect_toggled(move |c| {
                if let Some(m) = m.upgrade() {
                    {
                        let mut sel = m.selected.borrow_mut();
                        for i in &ids {
                            if c.is_active() {
                                sel.insert(i.clone());
                            } else {
                                sel.remove(i);
                            }
                        }
                    }
                    if c.is_active() {
                        tile2.add_css_class("selected");
                    } else {
                        tile2.remove_css_class("selected");
                    }
                    m.update_selection();
                }
            });
        }
        let click = gtk::GestureClick::new();
        {
            let c = check.clone();
            click.connect_released(move |_, _, _, _| c.set_active(!c.is_active()));
        }
        tile.add_controller(click);
        let child = gtk::FlowBoxChild::new();
        child.set_child(Some(&tile));
        Tile {
            child,
            check,
            ids: spec.ids.clone(),
        }
    }

    fn update_selection(&self) {
        let (n, size) = {
            let sel = self.selected.borrow();
            state().with_items(Category::Apps, |items| {
                items
                    .iter()
                    .filter(|i| sel.contains(&i.id))
                    .fold((0u64, 0u64), |(n, s), i| (n + 1, s + i.size))
            })
        };
        self.sel_label.set_text(&if n == 0 {
            tr("Select apps to uninstall")
        } else {
            format!(
                "{} · {}",
                trn("{n} app selected", "{n} apps selected", n),
                format_size(size)
            )
        });
        self.go.set_sensitive(n > 0);
    }
}

/// Build the review for these app ids (item ids "app:<id>") and show it.
pub fn uninstall_ids(item_ids: Vec<String>) {
    let env = state().env.clone();
    let extra = state().settings.borrow().app_folders.clone();
    spawn_bg(
        move || {
            let mut all = apps::registry();
            if all.is_empty() {
                all = apps::discover(&env, &extra);
            }
            let chosen: Vec<App> = all
                .iter()
                .filter(|a| item_ids.contains(&format!("app:{}", a.id)))
                .cloned()
                .collect();
            build_plan(&env, &chosen, &all)
        },
        show_plan,
    );
}

fn build_plan(env: &purge_core::Env, chosen: &[App], all: &[App]) -> Vec<Item> {
    let mut plan = vec![];
    let mut packages = HashSet::new();
    for app in chosen {
        let others: Vec<App> = all
            .iter()
            .filter(|o| !chosen.iter().any(|c| c.id == o.id))
            .cloned()
            .collect();
        let mut items = apps::uninstall_plan(env, app, &others);
        // One package removal per package, even when it has several apps.
        if let Source::Deb { package, .. } = &app.source {
            if !packages.insert(package.clone()) {
                items.remove(0);
            }
        }
        plan.extend(items);
    }
    let mut seen = HashSet::new();
    plan.retain(|i| seen.insert(i.id.clone()));
    plan
}

fn show_plan(plan: Vec<Item>) {
    if plan.is_empty() {
        return;
    }
    let managed = plan.iter().any(|i| i.is_permanent());
    let intro = if managed {
        tr("Each app is asked to quit first, gently. Leftovers move to the Trash. Apps from APT, Flatpak or Snap are removed by that package manager, for good, and it may ask for your password.")
    } else {
        tr("Each app is asked to quit first, gently. Everything ticked moves to the Trash, so it can all come back.")
    };
    ui::review(
        plan,
        ui::ReviewOptions {
            title: tr("Uninstall"),
            intro,
            confirm: tr("Uninstall"),
            trigger: Trigger::Uninstall,
            grouped: true,
        },
        |_| {
            state().emit(Event::ScanFinished(Category::Apps));
        },
    );
}

/// Uninstall the app behind a .desktop file or an AppImage (file manager menu, drag and drop).
pub fn uninstall_path(path: &Path) {
    let env = state().env.clone();
    let extra = state().settings.borrow().app_folders.clone();
    let p = path.to_path_buf();
    spawn_bg(
        move || {
            let all = apps::discover(&env, &extra);
            let found: Vec<App> = all
                .iter()
                .filter(|a| {
                    a.desktop_file == p
                        || std::fs::canonicalize(&a.desktop_file).ok()
                            == std::fs::canonicalize(&p).ok()
                        || matches!(&a.source, Source::AppImage { file } if *file == p)
                })
                .cloned()
                .collect();
            if found.is_empty() {
                return Err(());
            }
            Ok(build_plan(&env, &found, &all))
        },
        |r| match r {
            Ok(plan) => show_plan(plan),
            Err(()) => ui::alert(
                &tr("Not an installed app"),
                &tr("Purge couldn't match this file to an app it can uninstall."),
            ),
        },
    );
}

/// Leftover reviews handed over by the deleted-app watcher.
pub fn review_handoffs() {
    let env = state().env.clone();
    spawn_bg(
        move || {
            let pending = purge_core::scan::leftovers::pending_handoffs(&env);
            let mut out = vec![];
            for (path, app) in pending {
                let items = purge_core::scan::leftovers::removed_app_review(&env, &app);
                purge_core::scan::leftovers::clear_handoff(&path);
                if !items.is_empty() {
                    out.push((app.name.clone(), items));
                }
            }
            out
        },
        |reviews| {
            for (name, items) in reviews {
                ui::review(
                    items,
                    ui::ReviewOptions {
                        title: fill(&tr("{app} was removed"), &[("app", &name)]),
                        intro: tr("These files were left behind. Exact matches are ticked; looser matches are not, so check them first."),
                        confirm: tr("Move to Trash"),
                        trigger: Trigger::Uninstall,
                        grouped: false,
                    },
                    |_| {},
                );
            }
        },
    );
}
