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
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

/// Rows not on screen kept for reuse, at most.
const SPARE_ROWS: usize = 400;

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

/// A row built for an item, kept while the item looks the same.
struct CachedRow {
    /// `ui::layout_fingerprint` of the item it was built for.
    layout: u64,
    /// `ui::fingerprint` of the item it shows now.
    shows: u64,
    row: ui::ItemRow,
}

/// One section of the list as it will be shown.
struct Section {
    title: String,
    size: u64,
    permanent: bool,
    /// Indices of the rows it shows.
    rows: Vec<usize>,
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
    refresh: Rc<ui::Refresh>,
    /// Rows by item id: what is on screen, plus some spares.
    rows: RefCell<HashMap<String, CachedRow>>,
    /// The list boxes on screen now.
    boxes: RefCell<Vec<gtk::ListBox>>,
    /// The size label of each section header on screen, in order.
    headers: RefCell<Vec<gtk::Label>>,
    /// A hash of what the list shows, to skip rebuilding the same list.
    shown: Cell<Option<u64>>,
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

        // The chips wrap: in a scroller as low as they are, the overlay
        // scrollbar would lie on top of them.
        let chips = adw::WrapBox::builder()
            .child_spacing(6)
            .line_spacing(6)
            .build();
        if kind == Kind::Large {
            inner.append(&chips);
        }

        let sel_row = hbox(8);
        let select_all = gtk::CheckButton::with_label(&tr("Select All"));
        sel_row.append(&select_all);
        sel_row.append(&ui::spacer());
        // Not next to the chips, which would wrap again whenever it shows.
        let extra_btn = button(&tr("Delete Extra Copies"), &[]);
        extra_btn.set_visible(false);
        sel_row.append(&extra_btn);
        if kind == Kind::Large {
            // Room between that button and the list.
            sel_row.set_margin_bottom(8);
        }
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
        let refresh = ui::Refresh::new(&widget);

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
            refresh,
            rows: RefCell::new(HashMap::new()),
            boxes: RefCell::new(vec![]),
            headers: RefCell::new(vec![]),
            shown: Cell::new(None),
        });
        {
            let p = Rc::downgrade(&page);
            page.refresh.set_run(move || {
                if let Some(p) = p.upgrade() {
                    p.rebuild();
                }
            });
        }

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
                        p.refresh.request()
                    }
                    Event::ScanStarted(_) | Event::ScanProgress(_) | Event::ScanFinished(_) => {}
                    Event::QueueChanged
                    | Event::SettingsChanged
                    | Event::Cleaned(_)
                    | Event::Navigate(_) => {}
                }
            });
        }
        // Built when first shown.
        page.refresh.request();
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

    fn keeps(&self, i: &Item, q: &str) -> bool {
        if self.filter.get().is_some_and(|f| i.safety != f) {
            return false;
        }
        if !q.is_empty()
            && !(i.name.to_lowercase().contains(q)
                || i.detail.to_lowercase().contains(q)
                || i.section.to_lowercase().contains(q))
        {
            return false;
        }
        if self.kind == Kind::Large {
            if i.size < self.min_size.get()
                || self.chip.get().is_some_and(|k| i.file_kind != Some(k))
                || (self.dup_only.get() && i.dup_group.is_none())
            {
                return false;
            }
            let days = self.unused_days.get();
            if days > 0
                && !i
                    .accessed
                    .or(i.modified)
                    .is_some_and(|t| now() - t > days * 86400)
            {
                return false;
            }
        }
        true
    }

    fn visible_items(&self) -> Vec<Item> {
        let q = self.search.borrow().clone();
        // Copy only what passes the filters, not the whole category.
        let mut items: Vec<Item> = state().with_items(self.kind.category(), |all| {
            all.iter().filter(|i| self.keeps(i, &q)).cloned().collect()
        });
        match self.sort.get() {
            Sort::Size => items.sort_by(|a, b| b.size.cmp(&a.size)),
            Sort::Date => items.sort_by_key(|a| a.modified.unwrap_or(0)),
            Sort::Name => items.sort_by_cached_key(|a| a.name.to_lowercase()),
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

    /// The sections to show and the rows in each, capped at `limit` rows.
    fn plan(&self, items: &[Item]) -> Vec<Section> {
        let group_by_section = self.kind != Kind::Large;
        let mut titles: Vec<&str> = vec![];
        if group_by_section {
            for i in items {
                if !titles.contains(&i.section.as_str()) {
                    titles.push(&i.section);
                }
            }
            titles.sort_by_key(|s| (Kind::section_rank(s), s.to_string()));
        } else {
            titles.push("");
        }
        let limit = self.limit.get();
        let mut shown = 0;
        let mut out = vec![];
        for title in titles {
            let in_section: Vec<usize> = (0..items.len())
                .filter(|&i| !group_by_section || items[i].section == title)
                .collect();
            if in_section.is_empty() {
                continue;
            }
            let take = in_section.len().min(limit.saturating_sub(shown));
            shown += take;
            out.push(Section {
                title: if group_by_section {
                    title.to_string()
                } else {
                    String::new()
                },
                size: in_section.iter().map(|&i| items[i].size).sum(),
                permanent: in_section.iter().any(|&i| items[i].is_permanent()),
                rows: in_section[..take].to_vec(),
            });
        }
        out
    }

    pub fn rebuild(self: &Rc<Self>) {
        self.refresh.clear();
        self.building.set(true);
        let st = state();
        let cat = self.kind.category();
        let scanning = st.is_scanning(cat);
        let scanned = st.scanned_at.borrow().contains_key(&cat);
        let (count, total, safe) = st.with_items(cat, |all| {
            // Selection only keeps ids still on the list.
            let ids: HashSet<&str> = all.iter().map(|i| i.id.as_str()).collect();
            self.selected
                .borrow_mut()
                .retain(|i| ids.contains(i.as_str()));
            let total: u64 = all.iter().map(|i| i.size).sum();
            let safe: u64 = all
                .iter()
                .filter(|i| i.safety == SafetyLevel::Safe)
                .map(|i| i.size)
                .sum();
            (all.len(), total, safe)
        });
        let mut sum = if count == 0 && !scanned && !scanning {
            tr("Not scanned yet")
        } else {
            let mut s = format!(
                "{} · {}",
                trn("{n} item", "{n} items", count as u64),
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

        let items = self.visible_items();
        let plan = self.plan(&items);
        let mut layouts: HashMap<usize, u64> = HashMap::new();
        let mut key = std::collections::hash_map::DefaultHasher::new();
        if items.is_empty() {
            (0u8, scanning, scanned).hash(&mut key);
        } else {
            1u8.hash(&mut key);
            for s in &plan {
                (&s.title, s.permanent, s.rows.len()).hash(&mut key);
                for &i in &s.rows {
                    let fp = ui::layout_fingerprint(&items[i]);
                    fp.hash(&mut key);
                    layouts.insert(i, fp);
                }
            }
            items.len().saturating_sub(self.limit.get()).hash(&mut key);
        }
        let key = key.finish();
        // Rebuild only when the rows or their order changed. A scan starting,
        // or finding the same things again, leaves the widgets alone.
        if self.shown.get() != Some(key) {
            self.build_list(&items, &plan, &layouts, scanning, scanned);
            self.shown.set(Some(key));
        }
        // Sizes and dates change from scan to scan: update them in place.
        let titled = plan.iter().filter(|s| !s.title.is_empty());
        for (s, l) in titled.zip(self.headers.borrow().iter()) {
            l.set_text(&format_size(s.size));
        }
        {
            let mut rows = self.rows.borrow_mut();
            for &i in plan.iter().flat_map(|s| &s.rows) {
                if let Some(r) = rows.get_mut(&items[i].id) {
                    let fp = ui::fingerprint(&items[i]);
                    if r.shows != fp {
                        r.row.update(&items[i]);
                        r.shows = fp;
                    }
                }
            }
        }
        // Ticks follow the selection; `building` keeps them from echoing back.
        let ticks: Vec<(gtk::CheckButton, bool)> = {
            let sel = self.selected.borrow();
            self.rows
                .borrow()
                .iter()
                .map(|(id, r)| (r.row.check.clone(), sel.contains(id)))
                .collect()
        };
        for (check, on) in ticks {
            if check.is_active() != on {
                check.set_active(on);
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

    fn build_list(
        self: &Rc<Self>,
        items: &[Item],
        plan: &[Section],
        layouts: &HashMap<usize, u64>,
        scanning: bool,
        scanned: bool,
    ) {
        // Detach the rows first so the ones kept can go into the new boxes.
        for lb in self.boxes.borrow_mut().drain(..) {
            lb.remove_all();
        }
        clear(&self.list);
        self.headers.borrow_mut().clear();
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
                    &if scanned {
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
            return;
        }
        let mut old = std::mem::take(&mut *self.rows.borrow_mut());
        let mut now: HashMap<String, CachedRow> = HashMap::new();
        let mut boxes = vec![];
        let mut headers = vec![];
        for s in plan {
            if !s.title.is_empty() {
                let h = hbox(8);
                h.set_margin_top(8);
                h.append(&label(&s.title, &["headline"]));
                let size = label(&format_size(s.size), &["metadata"]);
                h.append(&size);
                headers.push(size);
                if s.permanent {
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
            for &i in &s.rows {
                let it = &items[i];
                let layout = layouts.get(&i).copied().unwrap_or_default();
                // A row for the same item that differs at most in size and
                // dates is reused; the caller brings those up to date.
                let row = match old.remove(&it.id).filter(|r| r.layout == layout) {
                    Some(r) => r,
                    None => self.new_row(it, layout),
                };
                lb.append(&row.row.row);
                now.insert(it.id.clone(), row);
            }
            self.list.append(&lb);
            boxes.push(lb);
        }
        if items.len() > self.limit.get() {
            let more = button(
                &fill(
                    &tr("Show {n} more"),
                    &[("n", &(items.len() - self.limit.get()).min(300).to_string())],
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
        // Keep some rows that left the screen (a filter, a search) for when
        // they come back.
        for (id, r) in old {
            if now.len() >= SPARE_ROWS {
                break;
            }
            now.entry(id).or_insert(r);
        }
        *self.rows.borrow_mut() = now;
        *self.boxes.borrow_mut() = boxes;
        *self.headers.borrow_mut() = headers;
    }

    fn new_row(self: &Rc<Self>, it: &Item, layout: u64) -> CachedRow {
        let id = it.id.clone();
        let p = Rc::downgrade(self);
        let checked = self.selected.borrow().contains(&id);
        let row = ui::ItemRow::new(
            it,
            checked,
            matches!(self.kind, Kind::Caches | Kind::Dev | Kind::Large),
            move |on| {
                let Some(p) = p.upgrade() else { return };
                if p.building.get() {
                    return;
                }
                if on {
                    p.selected.borrow_mut().insert(id.clone());
                } else {
                    p.selected.borrow_mut().remove(&id);
                }
                p.update_selection();
            },
        );
        CachedRow {
            layout,
            shows: ui::fingerprint(it),
            row,
        }
    }

    fn update_selection(&self) {
        let (n, size) = {
            let sel = self.selected.borrow();
            state().with_items(self.kind.category(), |items| {
                items
                    .iter()
                    .filter(|i| sel.contains(&i.id))
                    .fold((0u64, 0u64), |(n, s), i| (n + 1, s + i.size))
            })
        };
        self.sel_label.set_text(&if n == 0 {
            tr("Nothing selected")
        } else {
            format!(
                "{} · {}",
                trn("{n} selected", "{n} selected", n),
                format_size(size)
            )
        });
        self.clean_btn
            .set_sensitive(n > 0 && !state().cleaning.get());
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
