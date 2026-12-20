//! Overview: where the space went, one bar for the whole disk, a row per
//! category, Clean Safe Items, Scan Everything, and what hides in the system.

use crate::state::{spawn_bg, state, Event};
use crate::ui::{self, button, clear, hbox, label, vbox};
use adw::prelude::*;
use purge_core::fsutil::{format_size, relative_time, volume_capacity};
use purge_core::i18n::{fill, tr, trn};
use purge_core::model::{Category, Item};
use purge_core::store::{History, Trigger};
use std::cell::{Cell, RefCell};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

/// A category's row, built once; refreshing only changes its text.
struct CatRow {
    cat: Category,
    row: adw::ActionRow,
    spinner: adw::Spinner,
    size: gtk::Label,
    percent: gtk::Label,
}

pub struct Overview {
    pub widget: gtk::Box,
    bar: gtk::DrawingArea,
    figures: gtk::Label,
    cat_rows: Vec<CatRow>,
    else_size: gtk::Label,
    free_size: gtk::Label,
    hidden: gtk::ListBox,
    clean_btn: gtk::Button,
    scan_btn: gtk::Button,
    status: gtk::Label,
    history_row: gtk::Box,
    segments: Rc<RefCell<Vec<(f64, &'static str, String)>>>,
    refresh: Rc<ui::Refresh>,
    /// A hash of what "Hidden in System" shows, to skip rebuilding it.
    hidden_shown: Cell<Option<u64>>,
    /// Reload the cleaning history on the next refresh (it only changes
    /// when Purge cleans).
    history_stale: Cell<bool>,
}

const SEGMENTS: [(Category, &str, (f64, f64, f64)); 5] = [
    (Category::AppCaches, "caches", (0.0, 0.447, 0.698)),
    (Category::DevTools, "dev", (0.902, 0.624, 0.0)),
    (Category::LargeFiles, "large", (0.8, 0.475, 0.655)),
    (Category::Apps, "apps", (0.0, 0.62, 0.451)),
    (Category::Leftovers, "leftovers", (0.835, 0.369, 0.0)),
];

pub fn color_for(key: &str) -> (f64, f64, f64) {
    match key {
        "caches" => SEGMENTS[0].2,
        "dev" => SEGMENTS[1].2,
        "large" => SEGMENTS[2].2,
        "apps" => SEGMENTS[3].2,
        "leftovers" => SEGMENTS[4].2,
        "else" => (0.659, 0.643, 0.616),
        _ => (0.85, 0.84, 0.82),
    }
}

impl Overview {
    pub fn new() -> Rc<Overview> {
        let outer = vbox(0);
        let sc = gtk::ScrolledWindow::new();
        sc.set_vexpand(true);
        sc.set_hscrollbar_policy(gtk::PolicyType::Never);
        let widget = vbox(16);
        widget.set_margin_start(24);
        widget.set_margin_end(24);
        widget.set_margin_top(12);
        widget.set_margin_bottom(24);
        sc.set_child(Some(&widget));
        outer.append(&sc);

        let head = hbox(12);
        let titles = vbox(2);
        titles.append(&label(&tr("Overview"), &["page-title"]));
        let status = label("", &["callout"]);
        titles.append(&status);
        head.append(&titles);
        head.append(&ui::spacer());
        let scan_btn = button(&tr("Scan Everything"), &[]);
        scan_btn.set_valign(gtk::Align::Center);
        head.append(&scan_btn);
        let clean_btn = button(&tr("Clean Safe Items"), &["primary-action"]);
        clean_btn.set_valign(gtk::Align::Center);
        head.append(&clean_btn);
        widget.append(&head);

        let card = vbox(12);
        card.add_css_class("card-purge");
        card.set_margin_top(4);
        let inner = vbox(10);
        inner.set_margin_start(16);
        inner.set_margin_end(16);
        inner.set_margin_top(16);
        inner.set_margin_bottom(16);
        let figures = label("", &["headline", "numbers"]);
        inner.append(&figures);
        let bar = gtk::DrawingArea::new();
        bar.set_content_height(28);
        bar.set_hexpand(true);
        inner.append(&bar);
        card.append(&inner);
        widget.append(&card);

        let rows = gtk::ListBox::new();
        rows.set_selection_mode(gtk::SelectionMode::None);
        rows.add_css_class("boxed-list");
        widget.append(&rows);
        let (cat_rows, else_size, free_size) = build_rows(&rows);

        widget.append(&label(&tr("Hidden in System"), &["section-title"]));
        widget.append(&ui::wrap_label(&tr("Space the system keeps for itself. Removing these needs an administrator, and they are removed for good."), &["callout"]));
        let hidden = gtk::ListBox::new();
        hidden.set_selection_mode(gtk::SelectionMode::None);
        hidden.add_css_class("boxed-list");
        widget.append(&hidden);

        let history_row = vbox(6);
        widget.append(&history_row);

        let segments: Rc<RefCell<Vec<(f64, &'static str, String)>>> = Rc::new(RefCell::new(vec![]));
        {
            let segs = segments.clone();
            bar.set_draw_func(move |_, cr, w, h| {
                let (w, h) = (w as f64, h as f64);
                let r = 7.0;
                cr.new_sub_path();
                cr.arc(r, r, r, std::f64::consts::PI, 1.5 * std::f64::consts::PI);
                cr.arc(w - r, r, r, 1.5 * std::f64::consts::PI, 0.0);
                cr.arc(w - r, h - r, r, 0.0, 0.5 * std::f64::consts::PI);
                cr.arc(
                    r,
                    h - r,
                    r,
                    0.5 * std::f64::consts::PI,
                    std::f64::consts::PI,
                );
                cr.close_path();
                cr.clip();
                let (fr, fg, fb) = color_for("free");
                cr.set_source_rgb(fr, fg, fb);
                cr.paint().ok();
                let mut x = 0.0;
                for (frac, key, _) in segs.borrow().iter() {
                    let sw = (frac * w).max(if *frac > 0.0 { 2.0 } else { 0.0 });
                    let (r, g, b) = color_for(key);
                    cr.set_source_rgb(r, g, b);
                    cr.rectangle(x, 0.0, sw, h);
                    cr.fill().ok();
                    x += sw;
                }
            });
            bar.set_has_tooltip(true);
            let segs = segments.clone();
            bar.connect_query_tooltip(move |b, x, _, _, tip| {
                let w = b.width() as f64;
                let mut acc = 0.0;
                for (frac, _, name) in segs.borrow().iter() {
                    acc += frac * w;
                    if (x as f64) < acc {
                        tip.set_text(Some(name));
                        return true;
                    }
                }
                false
            });
        }

        let refresh = ui::Refresh::new(&outer);
        let me = Rc::new(Overview {
            widget: outer,
            bar,
            figures,
            cat_rows,
            else_size,
            free_size,
            hidden,
            clean_btn,
            scan_btn,
            status,
            history_row,
            segments,
            refresh,
            hidden_shown: Cell::new(None),
            history_stale: Cell::new(true),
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
            // A clean from the command line shows up when the page is next opened.
            let m = Rc::downgrade(&me);
            me.widget.connect_map(move |_| {
                if let Some(m) = m.upgrade() {
                    m.history_stale.set(true);
                    m.refresh.request();
                }
            });
        }
        me.scan_btn.connect_clicked(|_| state().scan_everything());
        {
            let m = Rc::downgrade(&me);
            me.clean_btn.connect_clicked(move |_| {
                if m.upgrade().is_some() {
                    clean_safe_items();
                }
            });
        }
        {
            let m = Rc::downgrade(&me);
            state().subscribe(move |e| {
                if let Some(m) = m.upgrade() {
                    match e {
                        Event::Cleaned(_) => {
                            m.history_stale.set(true);
                            m.refresh.request();
                        }
                        Event::ScanStarted(_)
                        | Event::ScanFinished(_)
                        | Event::QueueChanged
                        | Event::SettingsChanged => m.refresh.request(),
                        Event::ScanProgress(_) | Event::Navigate(_) => {}
                    }
                }
            });
        }
        me.rebuild();
        me
    }

    fn update(&self) {
        let st = state();
        let (total, avail, used) = volume_capacity(&st.env.home).unwrap_or((0, 0, 0));
        self.figures.set_text(&fill(
            &tr("{used} used of {total} · {free} free"),
            &[
                ("used", &format_size(used)),
                ("total", &format_size(total)),
                ("free", &format_size(avail)),
            ],
        ));
        let mut segs = vec![];
        let mut known = 0u64;
        for (cat, key, _) in SEGMENTS {
            let s = st.total(cat);
            known += s;
            if total > 0 {
                segs.push((
                    s as f64 / total as f64,
                    key,
                    format!("{} · {}", cat.title(), format_size(s)),
                ));
            }
        }
        let rest = used.saturating_sub(known);
        if total > 0 {
            segs.push((
                rest as f64 / total as f64,
                "else",
                format!("{} · {}", tr("Everything else"), format_size(rest)),
            ));
        }
        *self.segments.borrow_mut() = segs;
        self.bar.queue_draw();

        for r in &self.cat_rows {
            let cat = r.cat;
            let size = st.total(cat);
            let scanning = st.is_scanning(cat);
            let sub = if scanning {
                tr("Scanning…")
            } else if st.queued().contains(&cat) {
                tr("Waiting to scan")
            } else if let Some(t) = st.scanned_at.borrow().get(&cat) {
                let n = st.with_items(cat, |v| v.len()) as u64;
                format!(
                    "{} · {}",
                    trn("{n} item", "{n} items", n),
                    fill(&tr("scanned {when}"), &[("when", &relative_time(*t))])
                )
            } else {
                tr("Not scanned yet")
            };
            r.row.set_subtitle(&sub);
            r.spinner.set_visible(scanning);
            r.size.set_text(&format_size(size));
            r.percent.set_visible(total > 0);
            if total > 0 {
                r.percent
                    .set_text(&format!("{:.1}%", size as f64 * 100.0 / total as f64));
            }
        }
        self.else_size.set_text(&format_size(rest));
        self.free_size.set_text(&format_size(avail));

        let safe: u64 = st.safe_items().iter().map(|i| i.size).sum();
        self.clean_btn.set_label(&if safe > 0 {
            fill(
                &tr("Clean Safe Items · {size}"),
                &[("size", &format_size(safe))],
            )
        } else {
            tr("Clean Safe Items")
        });
        self.clean_btn.set_sensitive(safe > 0 && !st.cleaning.get());
        self.scan_btn.set_sensitive(!st.any_scanning());
        self.scan_btn.set_label(&if st.any_scanning() {
            tr("Scanning…")
        } else {
            tr("Scan Everything")
        });
        self.status.set_text(&if st.any_scanning() {
            tr("Scanning one category at a time so your computer stays responsive.")
        } else {
            fill(
                &tr("{size} safe to clean right now"),
                &[("size", &format_size(safe))],
            )
        });

        self.rebuild_hidden();
        if self.history_stale.replace(false) {
            self.rebuild_history();
        }
    }

    pub fn rebuild(&self) {
        self.refresh.clear();
        self.update();
    }

    fn rebuild_hidden(&self) {
        let st = state();
        let junk: Vec<Item> = st.with_items(Category::AppCaches, |v| {
            v.iter().filter(|i| i.is_permanent()).cloned().collect()
        });
        let system: Vec<Item> = st.items(Category::System);
        let scanned = st.scanned_at.borrow().contains_key(&Category::AppCaches);
        let mut key = std::collections::hash_map::DefaultHasher::new();
        scanned.hash(&mut key);
        for it in junk.iter().chain(system.iter()) {
            ui::fingerprint(it).hash(&mut key);
        }
        let key = key.finish();
        if self.hidden_shown.replace(Some(key)) == Some(key) {
            return;
        }
        clear_list(&self.hidden);
        let mut any = false;
        for it in junk {
            any = true;
            let row = adw::ActionRow::new();
            row.set_use_markup(false);
            row.set_title(&it.name);
            row.set_subtitle(&it.detail);
            row.add_prefix(&ui::icon(&it.icon, 28));
            row.add_suffix(&label(&format_size(it.size), &["row-title", "numbers"]));
            let b = button(&tr("Remove…"), &["flat"]);
            b.set_valign(gtk::Align::Center);
            let item = it.clone();
            b.connect_clicked(move |_| {
                let mut it = item.clone();
                it.preselected = true;
                ui::review(vec![it], ui::ReviewOptions { title: tr("Review"), intro: tr("This is removed for good by its own tool, after you sign in as an administrator."), confirm: tr("Remove"), trigger: Trigger::Manual, grouped: false }, |_| {
                    state().scan(Category::AppCaches);
                });
            });
            row.add_suffix(&b);
            row.add_suffix(&ui::info_button(&it));
            self.hidden.append(&row);
        }
        for it in system {
            any = true;
            let row = adw::ActionRow::new();
            row.set_title(&it.name);
            row.set_subtitle(&tr(
                "Purge keeps the newest snapshot. Listing them needs an administrator.",
            ));
            row.add_prefix(&gtk::Image::from_icon_name("document-open-recent-symbolic"));
            let b = button(&tr("Review…"), &["flat"]);
            b.set_valign(gtk::Align::Center);
            b.connect_clicked(|_| review_snapshots());
            row.add_suffix(&b);
            self.hidden.append(&row);
        }
        if !any {
            let row = adw::ActionRow::new();
            row.set_title(&if scanned {
                tr("Nothing here needs attention.")
            } else {
                tr("Scan to see what the system keeps.")
            });
            self.hidden.append(&row);
        }
    }

    fn rebuild_history(&self) {
        clear(&self.history_row);
        let h = History::load(&state().env);
        if let Some(last) = h.entries.first() {
            self.history_row
                .append(&label(&tr("Last cleanup"), &["section-title"]));
            let lb = gtk::ListBox::new();
            lb.add_css_class("boxed-list");
            lb.set_selection_mode(gtk::SelectionMode::None);
            let row = adw::ActionRow::new();
            row.set_title(&fill(
                &tr("{size} freed"),
                &[("size", &format_size(last.freed))],
            ));
            row.set_subtitle(&format!(
                "{} · {} · {}",
                last.trigger.title(),
                relative_time(last.date),
                trn("{n} item", "{n} items", last.lines.len() as u64)
            ));
            row.set_activatable(true);
            row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
            let e = last.clone();
            row.connect_activated(move |_| super::settings::history_detail(&e));
            lb.append(&row);
            self.history_row.append(&lb);
        }
    }
}

/// The category rows, "Everything else" and "Free": built once, updated in place.
fn build_rows(rows: &gtk::ListBox) -> (Vec<CatRow>, gtk::Label, gtk::Label) {
    let mut cat_rows = vec![];
    for (cat, key, _) in SEGMENTS {
        let row = adw::ActionRow::new();
        row.set_title(&cat.title());
        let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        dot.add_css_class("legend-dot");
        dot.add_css_class(&format!("dot-{key}"));
        dot.set_valign(gtk::Align::Center);
        row.add_prefix(&dot);
        let spinner = adw::Spinner::new();
        spinner.set_visible(false);
        row.add_suffix(&spinner);
        let size = label("", &["row-title", "numbers"]);
        row.add_suffix(&size);
        let percent = label("", &["metadata"]);
        row.add_suffix(&percent);
        row.set_activatable(true);
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let page = match cat {
            Category::AppCaches => "caches",
            Category::DevTools => "dev",
            Category::LargeFiles => "large",
            Category::Apps | Category::Leftovers | Category::CliTools => "uninstaller",
            Category::System => "overview",
        };
        let leftovers = cat == Category::Leftovers;
        row.connect_activated(move |_| {
            state().emit(Event::Navigate(if leftovers {
                "uninstaller:leftovers".into()
            } else {
                page.into()
            }));
        });
        rows.append(&row);
        cat_rows.push(CatRow {
            cat,
            row,
            spinner,
            size,
            percent,
        });
    }
    let row = adw::ActionRow::new();
    row.set_title(&tr("Everything else"));
    row.set_subtitle(&tr("What the rest holds, and what you can do about it"));
    let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dot.add_css_class("legend-dot");
    dot.add_css_class("dot-else");
    dot.set_valign(gtk::Align::Center);
    row.add_prefix(&dot);
    let else_size = label("", &["row-title", "numbers"]);
    row.add_suffix(&else_size);
    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    row.set_activatable(true);
    row.connect_activated(|_| state().emit(Event::Navigate("everything".into())));
    rows.append(&row);
    let free = adw::ActionRow::new();
    free.set_title(&tr("Free"));
    let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dot.add_css_class("legend-dot");
    dot.add_css_class("dot-free");
    dot.set_valign(gtk::Align::Center);
    free.add_prefix(&dot);
    let free_size = label("", &["row-title", "numbers"]);
    free.add_suffix(&free_size);
    rows.append(&free);
    (cat_rows, else_size, free_size)
}

fn clear_list(l: &gtk::ListBox) {
    while let Some(c) = l.first_child() {
        l.remove(&c);
    }
}

/// Clean Safe Items: every Safe to Clean item to the Trash, after one confirmation.
pub fn clean_safe_items() {
    let items = state().safe_items();
    if items.is_empty() {
        return;
    }
    let size: u64 = items.iter().map(|i| i.size).sum();
    ui::confirm(
        &tr("Clean Safe Items?"),
        &fill(&tr("{n} items, {size}, move to the Trash. They are caches and build files apps make again by themselves."), &[("n", &items.len().to_string()), ("size", &format_size(size))]),
        &tr("Move to Trash"),
        true,
        move || ui::run_clean(items.clone(), Trigger::SafeItems, |_| {}),
    );
}

/// List snapshots through the admin helper and review which to remove.
pub fn review_snapshots() {
    spawn_bg(
        || purge_core::delete::run_helper("list-snapshots", ""),
        |r| match r {
            Ok(out) => {
                let items = purge_core::scan::system::parse_snapshot_list(&out);
                if items.is_empty() {
                    ui::alert(
                        &tr("No snapshots"),
                        &tr("Timeshift and Snapper have no snapshots Purge can remove."),
                    );
                    return;
                }
                ui::review(
                    items,
                    ui::ReviewOptions {
                        title: tr("System Snapshots"),
                        intro: tr("Snapshots are removed for good by Timeshift or Snapper. Purge never removes the newest one. Nothing is ticked for you."),
                        confirm: tr("Remove"),
                        trigger: Trigger::Manual,
                        grouped: true,
                    },
                    |_| {},
                );
            }
            Err(e) => ui::alert(&tr("Couldn't list snapshots"), &e),
        },
    );
}
