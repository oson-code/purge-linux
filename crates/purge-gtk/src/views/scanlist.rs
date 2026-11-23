//! One scan tab: App Caches, Dev Tools, Large Files, Leftovers or
//! Command-Line Tools. Filter by safety, sort, search, select, review, clean.

use crate::state::{state, Event};
use crate::ui::{self, button, clear, hbox, label, vbox};
use adw::prelude::*;
use purge_core::fsutil::{format_size, now, relative_time};
use purge_core::i18n::{fill, tr, trn};
use purge_core::model::{Category, FileKind, Item};
use purge_core::store::Trigger;
use purge_core::SafetyLevel;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Caches,
    Dev,
    Large,
    Leftovers,
    Tools,
}

impl Kind {
    pub fn category(self) -> Category {
        match self {
            Kind::Caches => Category::AppCaches,
            Kind::Dev => Category::DevTools,
            Kind::Large => Category::LargeFiles,
            Kind::Leftovers => Category::Leftovers,
            Kind::Tools => Category::CliTools,
        }
    }
    fn title(self) -> String {
        self.category().title()
    }
    fn empty_text(self) -> String {
        match self {
            Kind::Caches => tr("No app caches found. Your computer is tidy."),
            Kind::Dev => tr("No developer caches or stale projects found."),
            Kind::Large => tr("No files over 5 MB in your folders."),
            Kind::Leftovers => tr("No leftovers from removed apps."),
            Kind::Tools => tr("No command-line tools Purge can remove."),
        }
    }
    fn section_rank(s: &str) -> usize {
        let order = [
            tr("App Caches"),
            tr("System Junk"),
            tr("Global Caches"),
            tr("Older Versions"),
            tr("Android Emulators"),
            tr("Android SDK"),
            tr("Developer Projects"),
            tr("Orphaned Git Worktrees"),
            tr("AI Models"),
        ];
        order.iter().position(|o| o == s).unwrap_or(50)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Sort {
    Size,
    Date,
    Name,
}

pub struct ScanPage {
    pub widget: gtk::Box,
    kind: Kind,
    list: gtk::Box,
    summary: gtk::Label,
    selected: RefCell<HashSet<String>>,
    filter: Cell<Option<SafetyLevel>>,
    sort: Cell<Sort>,
    search: RefCell<String>,
    chip: Cell<Option<FileKind>>,
    dup_only: Cell<bool>,
    min_size: Cell<u64>,
    unused_days: Cell<i64>,
    limit: Cell<usize>,
    sel_label: gtk::Label,
    clean_btn: gtk::Button,
    select_all: gtk::CheckButton,
    scan_btn: gtk::Button,
    pub search_entry: Option<gtk::SearchEntry>,
    pub safety_group: Option<adw::ToggleGroup>,
    extra_btn: gtk::Button,
    building: Cell<bool>,
}

impl ScanPage {
    pub fn new(kind: Kind) -> Rc<ScanPage> {
        let widget = vbox(0);
        let inner = vbox(12);
        inner.set_margin_start(24);
        inner.set_margin_end(24);
        inner.set_margin_top(12);

        let head = hbox(12);
        let titles = vbox(2);
        titles.append(&label(&kind.title(), &["page-title"]));
        let summary = label("", &["callout", "numbers"]);
        titles.append(&summary);
        head.append(&titles);
        head.append(&ui::spacer());
        let scan_btn = button(&tr("Scan"), &[]);
        scan_btn.set_valign(gtk::Align::Center);
        head.append(&scan_btn);
        inner.append(&head);

        let controls = hbox(8);
        let safety_group = if matches!(kind, Kind::Caches | Kind::Dev) {
            let g = adw::ToggleGroup::new();
            for (name, text) in [
                ("all", tr("All")),
                ("safe", tr("Safe to Clean")),
                ("check", tr("Check First")),
            ] {
                g.add(adw::Toggle::builder().name(name).label(text).build());
            }
            g.set_active_name(Some("all"));
            controls.append(&g);
            Some(g)
        } else {
            None
        };
        let search_entry = if matches!(kind, Kind::Large | Kind::Leftovers | Kind::Tools) {
            let s = gtk::SearchEntry::new();
            s.set_placeholder_text(Some(&tr("Search")));
            s.set_width_chars(24);
            controls.append(&s);
            Some(s)
        } else {
            None
        };
        controls.append(&ui::spacer());
        let size_dd =
            gtk::DropDown::from_strings(&["5 MB", "10 MB", "50 MB", "100 MB", "500 MB", "1 GB"]);
        let used_dd = {
            let a = tr("Any time");
            let b = tr("Over 1 month ago");
            let c = tr("Over 3 months ago");
            let d = tr("Over 6 months ago");
            let e = tr("Over 1 year ago");
            gtk::DropDown::from_strings(&[
                a.as_str(),
                b.as_str(),
                c.as_str(),
                d.as_str(),
                e.as_str(),
            ])
        };
        if kind == Kind::Large {
            controls.append(&label(&tr("Size"), &["callout"]));
            controls.append(&size_dd);
            controls.append(&label(&tr("Last used"), &["callout"]));
            controls.append(&used_dd);
        }
        let sort_dd = {
            let a = tr("Size");
            let b = tr("Date");
            let c = tr("Name");
            gtk::DropDown::from_strings(&[a.as_str(), b.as_str(), c.as_str()])
        };
        controls.append(&label(&tr("Sort"), &["callout"]));
        controls.append(&sort_dd);
        inner.append(&controls);

        let chips = hbox(6);
        let extra_btn = button(&tr("Delete Extra Copies"), &[]);
        extra_btn.set_visible(false);
        if kind == Kind::Large {
            let sc = gtk::ScrolledWindow::new();
            sc.set_vscrollbar_policy(gtk::PolicyType::Never);
            sc.set_child(Some(&chips));
            let row = hbox(8);
            sc.set_hexpand(true);
            row.append(&sc);
            row.append(&extra_btn);
            inner.append(&row);
        }

        let sel_row = hbox(8);
        let select_all = gtk::CheckButton::with_label(&tr("Select All"));
        sel_row.append(&select_all);
        inner.append(&sel_row);
        widget.append(&inner);

        let list = vbox(8);
        list.set_margin_start(24);
        list.set_margin_end(24);
        list.set_margin_bottom(24);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_vexpand(true);
        scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
        scroll.set_child(Some(&list));
        widget.append(&scroll);

        let bar = hbox(8);
        bar.add_css_class("bottom-bar");
        let sel_label = label("", &["headline", "numbers"]);
        bar.append(&sel_label);
        bar.append(&ui::spacer());
        let clean_btn = button(
            &if matches!(kind, Kind::Large | Kind::Leftovers) {
                tr("Move to Trash…")
            } else if kind == Kind::Tools {
                tr("Remove…")
            } else {
                tr("Clean Selected…")
            },
            &["primary-action"],
        );
        bar.append(&clean_btn);
        widget.append(&bar);

        let page = Rc::new(ScanPage {
            widget,
            kind,
            list,
            summary,
            selected: RefCell::new(HashSet::new()),
            filter: Cell::new(None),
            sort: Cell::new(Sort::Size),
            search: RefCell::new(String::new()),
            chip: Cell::new(None),
            dup_only: Cell::new(false),
            min_size: Cell::new(5_000_000),
            unused_days: Cell::new(0),
            limit: Cell::new(300),
            sel_label,
            clean_btn,
            select_all,
            scan_btn,
            search_entry,
            safety_group,
            extra_btn,
            building: Cell::new(false),
        });

        if kind == Kind::Large {
            let mut group: Option<gtk::ToggleButton> = None;
            let mut add_chip = |text: String, f: Box<dyn Fn(&ScanPage)>| {
                let b = gtk::ToggleButton::with_label(&text);
                b.add_css_class("chip");
                if let Some(g) = &group {
                    b.set_group(Some(g));
                } else {
                    b.set_active(true);
                    group = Some(b.clone());
                }
                let p = Rc::downgrade(&page);
                b.connect_toggled(move |b| {
                    if let (true, Some(p)) = (b.is_active(), p.upgrade()) {
                        f(&p);
                        p.limit.set(300);
                        p.rebuild();
                    }
                });
                chips.append(&b);
            };
            add_chip(
                tr("All"),
                Box::new(|p| {
                    p.chip.set(None);
                    p.dup_only.set(false);
                }),
            );
            add_chip(
                tr("Duplicates"),
                Box::new(|p| {
                    p.chip.set(None);
                    p.dup_only.set(true);
                }),
            );
            for k in FileKind::ALL {
                add_chip(
                    k.title(),
                    Box::new(move |p| {
                        p.chip.set(Some(k));
                        p.dup_only.set(false);
                    }),
                );
            }
        }

        {
            let p = Rc::downgrade(&page);
            page.scan_btn.connect_clicked(move |_| {
                if let Some(p) = p.upgrade() {
                    p.scan();
                }
            });
        }
        if let Some(g) = &page.safety_group {
            let p = Rc::downgrade(&page);
            g.connect_active_name_notify(move |g| {
                if let Some(p) = p.upgrade() {
                    p.filter.set(match g.active_name().as_deref() {
                        Some("safe") => Some(SafetyLevel::Safe),
                        Some("check") => Some(SafetyLevel::CheckFirst),
                        Some(_) | None => None,
                    });
                    p.rebuild();
                }
            });
        }
        if let Some(s) = &page.search_entry {
            let p = Rc::downgrade(&page);
            s.connect_search_changed(move |s| {
                if let Some(p) = p.upgrade() {
                    *p.search.borrow_mut() = s.text().to_lowercase();
                    p.rebuild();
                }
            });
        }
        {
            let p = Rc::downgrade(&page);
            sort_dd.connect_selected_notify(move |d| {
                if let Some(p) = p.upgrade() {
                    p.sort.set(match d.selected() {
                        1 => Sort::Date,
                        2 => Sort::Name,
                        _ => Sort::Size,
                    });
                    p.rebuild();
                }
            });
        }
        {
            let p = Rc::downgrade(&page);
            size_dd.connect_selected_notify(move |d| {
                if let Some(p) = p.upgrade() {
                    p.min_size.set(
                        [
                            5_000_000u64,
                            10_000_000,
                            50_000_000,
                            100_000_000,
                            500_000_000,
                            1_000_000_000,
                        ][d.selected().min(5) as usize],
                    );
                    p.rebuild();
                }
            });
        }
        {
            let p = Rc::downgrade(&page);
            used_dd.connect_selected_notify(move |d| {
                if let Some(p) = p.upgrade() {
                    p.unused_days
                        .set([0i64, 30, 90, 180, 365][d.selected().min(4) as usize]);
                    p.rebuild();
                }
            });
        }
        {
            let p = Rc::downgrade(&page);
            page.select_all.connect_toggled(move |c| {
                let Some(p) = p.upgrade() else { return };
                if p.building.get() {
                    return;
                }
                let vis = p.visible_items();
                {
                    let mut sel = p.selected.borrow_mut();
                    for i in vis.iter().filter(|i| i.selectable) {
                        if c.is_active() {
                            // Select All stays safe-first: on App Caches and Dev Tools it
                            // takes Safe items unless Check First is the active filter.
                            let safe_first = matches!(p.kind, Kind::Caches | Kind::Dev)
                                && p.filter.get().is_none();
                            if !safe_first || i.safety == SafetyLevel::Safe {
                                sel.insert(i.id.clone());
                            }
                        } else {
                            sel.remove(&i.id);
                        }
                    }
                }
                p.rebuild();
            });
        }
        {
            let p = Rc::downgrade(&page);
            page.clean_btn.connect_clicked(move |_| {
                if let Some(p) = p.upgrade() {
                    p.review_selected();
                }
            });
        }
        {
            let p = Rc::downgrade(&page);
            page.extra_btn.connect_clicked(move |_| {
                if let Some(p) = p.upgrade() {
                    p.delete_extra_copies();
                }
            });
        }
        {
            let p = Rc::downgrade(&page);
            state().subscribe(move |e| {
                let Some(p) = p.upgrade() else { return };
                let cat = p.kind.category();
                match e {
                    Event::ScanStarted(c) | Event::ScanProgress(c) | Event::ScanFinished(c)
                        if *c == cat =>
                    {
                        p.rebuild()
                    }
                    Event::ScanStarted(_) | Event::ScanProgress(_) | Event::ScanFinished(_) => {}
                    Event::QueueChanged
                    | Event::SettingsChanged
                    | Event::Cleaned(_)
                    | Event::Navigate(_) => {}
                }
            });
        }
        page.rebuild();
        page
    }

    pub fn scan(&self) {
        let st = state();
        if self.kind == Kind::Leftovers {
            st.scan(Category::Apps);
        }
        st.scan(self.kind.category());
    }

    pub fn set_filter(&self, n: u32) {
        if let Some(g) = &self.safety_group {
            g.set_active_name(Some(["all", "safe", "check"][n.min(2) as usize]));
        }
    }

    fn visible_items(&self) -> Vec<Item> {
        let mut items = state().items(self.kind.category());
        if let Some(f) = self.filter.get() {
            items.retain(|i| i.safety == f);
        }
        let q = self.search.borrow().clone();
        if !q.is_empty() {
            items.retain(|i| {
                i.name.to_lowercase().contains(&q)
                    || i.detail.to_lowercase().contains(&q)
                    || i.section.to_lowercase().contains(&q)
            });
        }
        if self.kind == Kind::Large {
            let min = self.min_size.get();
            items.retain(|i| i.size >= min);
            if let Some(k) = self.chip.get() {
                items.retain(|i| i.file_kind == Some(k));
            }
            if self.dup_only.get() {
                items.retain(|i| i.dup_group.is_some());
            }
            let days = self.unused_days.get();
            if days > 0 {
                items.retain(|i| {
                    i.accessed
                        .or(i.modified)
                        .is_some_and(|t| now() - t > days * 86400)
                });
            }
        }
        match self.sort.get() {
            Sort::Size => items.sort_by(|a, b| b.size.cmp(&a.size)),
            Sort::Date => items.sort_by_key(|a| a.modified.unwrap_or(0)),
            Sort::Name => items.sort_by_key(|a| a.name.to_lowercase()),
        }
        if self.dup_only.get() {
            items.sort_by(|a, b| {
                b.size
                    .cmp(&a.size)
                    .then(a.dup_group.cmp(&b.dup_group))
                    .then(b.dup_keeper.cmp(&a.dup_keeper))
            });
        }
        items
    }

    pub fn rebuild(self: &Rc<Self>) {
        self.building.set(true);
        let st = state();
        let cat = self.kind.category();
        let all = st.items(cat);
        let scanning = st.is_scanning(cat);
        let total: u64 = all.iter().map(|i| i.size).sum();
        let safe: u64 = all
            .iter()
            .filter(|i| i.safety == SafetyLevel::Safe)
            .map(|i| i.size)
            .sum();
        let mut sum = if all.is_empty() && !st.scanned_at.borrow().contains_key(&cat) && !scanning {
            tr("Not scanned yet")
        } else {
            let mut s = format!(
                "{} · {}",
                trn("{n} item", "{n} items", all.len() as u64),
                format_size(total)
            );
            if matches!(self.kind, Kind::Caches | Kind::Dev) {
                s = format!(
                    "{s} · {}",
                    fill(&tr("{size} safe to clean"), &[("size", &format_size(safe))])
                );
            }
            if let Some(t) = st.scanned_at.borrow().get(&cat) {
                s = format!(
                    "{s} · {}",
                    fill(&tr("scanned {when}"), &[("when", &relative_time(*t))])
                );
            }
            s
        };
        if scanning {
            sum = format!("{} {sum}", tr("Scanning…"));
        }
        self.summary.set_text(&sum);
        self.scan_btn.set_sensitive(!scanning);
        self.scan_btn.set_label(&if scanning {
            tr("Scanning…")
        } else {
            tr("Scan")
        });

        // Selection only keeps ids still on the list.
        let ids: HashSet<String> = all.iter().map(|i| i.id.clone()).collect();
        self.selected.borrow_mut().retain(|i| ids.contains(i));

        clear(&self.list);
        let items = self.visible_items();
        if items.is_empty() {
            let bx = vbox(12);
            bx.set_margin_top(60);
            if scanning {
                let sp = adw::Spinner::new();
                sp.set_size_request(32, 32);
                bx.append(&sp);
                let l = label(&tr("Looking…"), &["callout"]);
                l.set_xalign(0.5);
                bx.append(&l);
                for _ in 0..4 {
                    let sk = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                    sk.add_css_class("skeleton");
                    sk.set_size_request(-1, 44);
                    bx.append(&sk);
                }
            } else {
                let l = label(
                    &if st.scanned_at.borrow().contains_key(&cat) {
                        self.kind.empty_text()
                    } else {
                        tr("Press Scan to look.")
                    },
                    &["callout"],
                );
                l.set_xalign(0.5);
                bx.append(&l);
            }
            self.list.append(&bx);
        } else {
            let mut sections: Vec<String> = vec![];
            for i in &items {
                if !sections.contains(&i.section) {
                    sections.push(i.section.clone());
                }
            }
            let group_by_section = self.kind != Kind::Large;
            if group_by_section {
                sections.sort_by_key(|s| (Kind::section_rank(s), s.clone()));
            } else {
                sections = vec![String::new()];
            }
            let limit = self.limit.get();
            let mut shown = 0;
            for sec in sections {
                let sec_items: Vec<&Item> = items
                    .iter()
                    .filter(|i| !group_by_section || i.section == sec)
                    .collect();
                if sec_items.is_empty() {
                    continue;
                }
                if group_by_section && !sec.is_empty() {
                    let h = hbox(8);
                    h.set_margin_top(8);
                    h.append(&label(&sec, &["headline"]));
                    let size: u64 = sec_items.iter().map(|i| i.size).sum();
                    h.append(&label(&format_size(size), &["metadata"]));
                    if sec_items.iter().any(|i| i.is_permanent()) {
                        h.append(&ui::tag(
                            &tr("Deleted permanently, not moved to the Trash"),
                            "tag-check",
                        ));
                    }
                    self.list.append(&h);
                }
                let lb = gtk::ListBox::new();
                lb.set_selection_mode(gtk::SelectionMode::None);
                lb.add_css_class("boxed-list");
                for it in sec_items {
                    if shown >= limit {
                        break;
                    }
                    shown += 1;
                    let id = it.id.clone();
                    let p = Rc::downgrade(self);
                    let checked = self.selected.borrow().contains(&id);
                    let row = ui::item_row(
                        it,
                        checked,
                        matches!(self.kind, Kind::Caches | Kind::Dev | Kind::Large),
                        move |on| {
                            if let Some(p) = p.upgrade() {
                                if on {
                                    p.selected.borrow_mut().insert(id.clone());
                                } else {
                                    p.selected.borrow_mut().remove(&id);
                                }
                                p.update_selection();
                            }
                        },
                    );
                    lb.append(&row);
                }
                self.list.append(&lb);
            }
            if items.len() > limit {
                let more = button(
                    &fill(
                        &tr("Show {n} more"),
                        &[("n", &(items.len() - limit).min(300).to_string())],
                    ),
                    &["flat"],
                );
                let p = Rc::downgrade(self);
                more.connect_clicked(move |_| {
                    if let Some(p) = p.upgrade() {
                        p.limit.set(p.limit.get() + 300);
                        p.rebuild();
                    }
                });
                self.list.append(&more);
            }
        }
        self.extra_btn.set_visible(
            self.kind == Kind::Large
                && self.dup_only.get()
                && items.iter().any(|i| i.dup_group.is_some()),
        );
        self.update_selection();
        self.building.set(false);
    }

    fn update_selection(&self) {
        let items = state().items(self.kind.category());
        let sel = self.selected.borrow();
        let chosen: Vec<&Item> = items.iter().filter(|i| sel.contains(&i.id)).collect();
        let size: u64 = chosen.iter().map(|i| i.size).sum();
        self.sel_label.set_text(&if chosen.is_empty() {
            tr("Nothing selected")
        } else {
            format!(
                "{} · {}",
                trn("{n} selected", "{n} selected", chosen.len() as u64),
                format_size(size)
            )
        });
        self.clean_btn
            .set_sensitive(!chosen.is_empty() && !state().cleaning.get());
    }

    fn selected_items(&self) -> Vec<Item> {
        let sel = self.selected.borrow();
        state()
            .items(self.kind.category())
            .into_iter()
            .filter(|i| sel.contains(&i.id))
            .collect()
    }

    fn review_selected(self: &Rc<Self>) {
        let mut items = self.selected_items();
        if items.is_empty() {
            return;
        }
        for i in items.iter_mut() {
            i.preselected = true;
        }
        let intro = match self.kind {
            Kind::Large | Kind::Leftovers => tr("These move to the Trash, so you can put them back."),
            Kind::Tools => tr("Tools from a script move to the Trash. Tools from a package manager are removed by that manager, for good."),
            Kind::Caches | Kind::Dev => tr("Purge checks each item again right before it moves. Files go to the Trash unless marked otherwise."),
        };
        let confirm = if items.iter().all(|i| i.is_permanent()) {
            tr("Remove")
        } else {
            tr("Move to Trash")
        };
        let p = Rc::downgrade(self);
        ui::review(
            items,
            ui::ReviewOptions {
                title: tr("Review"),
                intro,
                confirm,
                trigger: Trigger::Manual,
                grouped: true,
            },
            move |_| {
                if let Some(p) = p.upgrade() {
                    p.selected.borrow_mut().clear();
                    p.rebuild();
                }
            },
        );
    }

    /// Delete extra copies: every copy but the suggested keeper of each set is
    /// ticked; the sheet lets you tick a different copy to keep instead.
    fn delete_extra_copies(self: &Rc<Self>) {
        let mut items: Vec<Item> = self
            .visible_items()
            .into_iter()
            .filter(|i| i.dup_group.is_some())
            .collect();
        items.sort_by(|a, b| {
            a.dup_group
                .cmp(&b.dup_group)
                .then(b.dup_keeper.cmp(&a.dup_keeper))
        });
        let keepers: std::collections::HashMap<u64, String> = items
            .iter()
            .filter(|i| i.dup_keeper)
            .filter_map(|i| Some((i.dup_group?, i.name.clone())))
            .collect();
        for i in items.iter_mut() {
            i.preselected = !i.dup_keeper;
            let keeper_name = i
                .dup_group
                .and_then(|g| keepers.get(&g).cloned())
                .unwrap_or_else(|| i.name.clone());
            i.section = format!(
                "{} · #{}",
                fill(&tr("Copies of {name}"), &[("name", &keeper_name)]),
                i.dup_group.unwrap_or(0)
            );
            if i.dup_keeper {
                i.note = Some(tr("Suggested copy to keep"));
            }
        }
        let p = Rc::downgrade(self);
        ui::review(
            items,
            ui::ReviewOptions {
                title: tr("Delete Extra Copies"),
                intro: tr("One copy of each set stays. Purge suggests which, and you can keep a different one by changing the ticks. If every copy of a set is ticked, the last one is kept."),
                confirm: tr("Move to Trash"),
                trigger: Trigger::Manual,
                grouped: true,
            },
            move |_| {
                if let Some(p) = p.upgrade() {
                    p.rebuild();
                }
            },
        );
    }

    pub fn focus_search(&self) {
        if let Some(s) = &self.search_entry {
            s.grab_focus();
        }
    }
}
