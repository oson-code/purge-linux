//! Shared widgets: icons, tags, rows, the review sheet, progress, and the
//! clean result.

use crate::state::{state, Event};
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use purge_core::fsutil::{format_size, relative_time};
use purge_core::i18n::{fill, tr, trn};
use purge_core::model::Item;
use purge_core::store::{Outcome, Trigger};
use purge_core::SafetyLevel;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

include!(concat!(env!("OUT_DIR"), "/brands.rs"));

thread_local! {
    static WINDOW: RefCell<Option<adw::ApplicationWindow>> = const { RefCell::new(None) };
    static TOASTS: RefCell<Option<adw::ToastOverlay>> = const { RefCell::new(None) };
}

pub fn set_window(w: &adw::ApplicationWindow, t: &adw::ToastOverlay) {
    WINDOW.with(|x| *x.borrow_mut() = Some(w.clone()));
    TOASTS.with(|x| *x.borrow_mut() = Some(t.clone()));
}

pub fn window() -> Option<adw::ApplicationWindow> {
    WINDOW.with(|w| w.borrow().clone())
}

pub fn toast(msg: &str) {
    TOASTS.with(|t| {
        if let Some(t) = t.borrow().as_ref() {
            t.add_toast(adw::Toast::new(msg));
        }
    });
}

pub fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.set_xalign(0.0);
    l.set_wrap(false);
    for c in classes {
        l.add_css_class(c);
    }
    l
}

pub fn wrap_label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = label(text, classes);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l
}

pub fn vbox(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}

pub fn hbox(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, spacing)
}

pub fn button(text: &str, classes: &[&str]) -> gtk::Button {
    let b = gtk::Button::with_label(text);
    b.add_css_class("pill");
    for c in classes {
        b.add_css_class(c);
    }
    b
}

/// An icon for an item: a brand logo, an app's own icon, or a symbolic icon.
pub fn icon(name: &str, size: i32) -> gtk::Widget {
    let tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    tile.add_css_class("icon-tile");
    tile.set_size_request(size, size);
    tile.set_valign(gtk::Align::Center);
    tile.set_halign(gtk::Align::Center);
    tile.set_hexpand(false);
    tile.set_vexpand(false);
    let img = if let Some(slug) = name.strip_prefix("brand:") {
        match BRANDS
            .iter()
            .find(|(s, _)| *s == slug)
            .and_then(|(_, b)| gdk::Texture::from_bytes(&glib::Bytes::from_static(b)).ok())
        {
            Some(tex) => {
                tile.add_css_class("brand-tile");
                let i = gtk::Image::from_paintable(Some(&tex));
                i.set_pixel_size(size * 6 / 10);
                i
            }
            None => gtk::Image::from_icon_name("folder-symbolic"),
        }
    } else if let Some(app) = name.strip_prefix("app:") {
        let theme = gtk::IconTheme::for_display(&gdk::Display::default().expect("display"));
        if std::path::Path::new(app).is_absolute() {
            let i = gtk::Image::from_file(app);
            i.set_pixel_size(size);
            tile.remove_css_class("icon-tile");
            i
        } else if theme.has_icon(app) {
            tile.remove_css_class("icon-tile");
            let i = gtk::Image::from_icon_name(app);
            i.set_pixel_size(size);
            i
        } else {
            gtk::Image::from_icon_name("application-x-executable-symbolic")
        }
    } else {
        gtk::Image::from_icon_name(if name.is_empty() {
            "folder-symbolic"
        } else {
            name
        })
    };
    if img.pixel_size() <= 0 {
        img.set_pixel_size(size / 2);
    }
    img.set_hexpand(true);
    img.set_halign(gtk::Align::Center);
    img.set_valign(gtk::Align::Center);
    tile.append(&img);
    tile.upcast()
}

pub fn tag(text: &str, class: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.add_css_class("tag");
    l.add_css_class(class);
    l.set_valign(gtk::Align::Center);
    l
}

pub fn safety_tag(s: SafetyLevel) -> gtk::Label {
    tag(&s.title(), s.css_class())
}

pub fn size_label(bytes: u64) -> gtk::Label {
    let l = label(&format_size(bytes), &["numbers", "row-title"]);
    l.set_xalign(1.0);
    l.set_width_chars(9);
    l
}

pub fn show_in_files(path: &std::path::Path) {
    let f = gio::File::for_path(path);
    let launcher = gtk::FileLauncher::new(Some(&f));
    launcher.open_containing_folder(window().as_ref(), gio::Cancellable::NONE, |_| {});
}

pub fn open_file(path: &std::path::Path) {
    let f = gio::File::for_path(path);
    let launcher = gtk::FileLauncher::new(Some(&f));
    launcher.launch(window().as_ref(), gio::Cancellable::NONE, |_| {});
}

pub fn open_uri(uri: &str) {
    let l = gtk::UriLauncher::new(uri);
    l.launch(window().as_ref(), gio::Cancellable::NONE, |_| {});
}

/// The explanation popover behind a row's info button.
pub fn info_button(item: &Item) -> gtk::MenuButton {
    let b = gtk::MenuButton::new();
    b.set_icon_name("help-about-symbolic");
    b.add_css_class("flat");
    b.add_css_class("circular");
    b.set_valign(gtk::Align::Center);
    b.set_tooltip_text(Some(&tr("What is this?")));
    let pop = gtk::Popover::new();
    let bx = vbox(8);
    bx.set_margin_top(12);
    bx.set_margin_bottom(12);
    bx.set_margin_start(12);
    bx.set_margin_end(12);
    bx.set_width_request(320);
    bx.append(&label(&item.name, &["headline"]));
    let t = hbox(6);
    t.append(&safety_tag(item.safety));
    if item.is_permanent() {
        t.append(&tag(&tr("Removed for good"), "tag-danger"));
    }
    bx.append(&t);
    let text = item
        .explanation
        .as_deref()
        .and_then(purge_core::catalog::explanation)
        .unwrap_or_else(|| tr("Purge recognises this item by where it is and what it holds."));
    let l = wrap_label(&text, &["callout"]);
    l.set_max_width_chars(48);
    bx.append(&l);
    for p in item.paths.iter().take(6) {
        let pl = wrap_label(&state().env.display(p), &["mono", "secondary"]);
        pl.set_selectable(true);
        bx.append(&pl);
    }
    if let Some(n) = &item.note {
        bx.append(&wrap_label(n, &["callout"]));
    }
    for l in item.labels.iter().filter(|l| !l.contains(':')) {
        if item.category == purge_core::Category::DevTools {
            bx.append(&wrap_label(
                &fill(&tr("To get it back: {how}"), &[("how", l)]),
                &["mono", "secondary"],
            ));
        }
    }
    pop.set_child(Some(&bx));
    b.set_popover(Some(&pop));
    b
}

/// The right-click menu of a row.
pub fn attach_context_menu(widget: &impl IsA<gtk::Widget>, item: &Item, allow_exclude: bool) {
    let gesture = gtk::GestureClick::new();
    gesture.set_button(3);
    let item = item.clone();
    let w = widget.as_ref().clone();
    gesture.connect_pressed(move |g, _, x, y| {
        g.set_state(gtk::EventSequenceState::Claimed);
        let pop = gtk::Popover::new();
        pop.set_has_arrow(false);
        let bx = vbox(0);
        let path = item.path().to_path_buf();
        let add = |text: &str, f: Box<dyn Fn()>| {
            let b = gtk::Button::with_label(text);
            b.add_css_class("flat");
            b.child()
                .and_then(|c| c.downcast::<gtk::Label>().ok())
                .inspect(|l| l.set_xalign(0.0));
            let pop2 = pop.clone();
            b.connect_clicked(move |_| {
                pop2.popdown();
                f();
            });
            bx.append(&b);
        };
        if !path.as_os_str().is_empty() {
            let p = path.clone();
            add(&tr("Show in Files"), Box::new(move || show_in_files(&p)));
            if item.category == purge_core::Category::LargeFiles && path.is_file() {
                let p = path.clone();
                add(&tr("Open"), Box::new(move || open_file(&p)));
            }
            let p = path.clone();
            add(
                &tr("Copy Path"),
                Box::new(move || {
                    if let Some(d) = gdk::Display::default() {
                        d.clipboard().set_text(&p.to_string_lossy());
                    }
                }),
            );
            if allow_exclude {
                let p = path.clone();
                let size = item.size;
                add(
                    &tr("Exclude from Scans"),
                    Box::new(move || {
                        let st = state();
                        st.update_settings(|s| s.exclude(p.clone(), size));
                        let id = p.to_string_lossy().into_owned();
                        for v in st.items.borrow_mut().values_mut() {
                            v.retain(|i| !i.paths.iter().any(|x| x.starts_with(&p)) && i.id != id);
                        }
                        for c in crate::state::SCAN_ORDER {
                            st.emit(Event::ScanFinished(c));
                        }
                        toast(&tr("Excluded. Purge will leave it alone."));
                    }),
                );
            }
        }
        pop.set_child(Some(&bx));
        pop.set_parent(&w);
        pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        pop.connect_closed(|p| p.unparent());
        pop.popup();
    });
    widget.as_ref().add_controller(gesture);
}

/// One list row for an item. `on_toggle` is called when its box changes.
pub fn item_row(
    item: &Item,
    checked: bool,
    allow_exclude: bool,
    on_toggle: impl Fn(bool) + 'static,
) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.set_use_markup(false);
    row.set_title(&item.name);
    let mut sub = item.detail.clone();
    if let Some(m) = item.modified {
        if item.category == purge_core::Category::LargeFiles
            || matches!(item.rule, purge_core::Rule::Project { .. })
        {
            sub = format!(
                "{sub} · {}",
                fill(&tr("Changed {when}"), &[("when", &relative_time(m))])
            );
        }
    }
    row.set_subtitle(&sub);
    row.set_subtitle_lines(1);
    row.set_title_lines(1);
    let check = gtk::CheckButton::new();
    check.set_active(checked);
    check.set_sensitive(item.selectable);
    check.set_valign(gtk::Align::Center);
    check.connect_toggled(move |c| on_toggle(c.is_active()));
    // add_prefix packs at the start, so the icon goes in first and the box lands left of it.
    let ic = icon(&item.icon, 28);
    row.add_prefix(&ic);
    row.add_prefix(&check);
    row.set_activatable_widget(Some(&check));
    for l in item
        .labels
        .iter()
        .filter(|l| !l.contains(':') && item.category != purge_core::Category::DevTools)
    {
        row.add_suffix(&tag(l, "tag-label"));
    }
    if item.dup_group.is_some() {
        row.add_suffix(&tag(
            &if item.dup_keeper {
                tr("Keep")
            } else {
                tr("Duplicate")
            },
            "tag-label",
        ));
    }
    if let Some(n) = &item.note {
        if !item.selectable {
            row.add_suffix(&tag(n, "tag-danger"));
        }
    }
    if item.is_permanent() {
        row.add_suffix(&tag(&tr("Removed for good"), "tag-danger"));
    }
    row.add_suffix(&safety_tag(item.safety));
    row.add_suffix(&size_label(item.size));
    row.add_suffix(&info_button(item));
    attach_context_menu(&row, item, allow_exclude);
    row
}

// ---- review sheet, progress, result ----

pub struct ReviewOptions {
    pub title: String,
    pub intro: String,
    pub confirm: String,
    pub trigger: Trigger,
    /// Sections shown with a header each (e.g. per app).
    pub grouped: bool,
}

/// Show the review sheet. Everything listed arrives ticked unless the item
/// says otherwise; nothing moves until the user confirms.
pub fn review(
    items: Vec<Item>,
    opts: ReviewOptions,
    after: impl Fn(purge_core::delete::Report) + 'static,
) {
    let Some(win) = window() else { return };
    let dialog = adw::Dialog::new();
    dialog.set_title(&opts.title);
    dialog.set_content_width(620);
    dialog.set_content_height(560);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    let body = vbox(12);
    body.set_margin_start(20);
    body.set_margin_end(20);
    body.set_margin_top(8);
    body.set_margin_bottom(8);
    body.append(&wrap_label(&opts.intro, &["callout"]));
    let permanent = items.iter().any(|i| i.is_permanent());
    if permanent {
        body.append(&wrap_label(&tr("Items marked \"Removed for good\" don't go to the Trash: their own tool removes them permanently."), &["callout", "tag", "tag-check"]));
    }
    let selected: Rc<RefCell<HashSet<String>>> = Rc::new(RefCell::new(
        items
            .iter()
            .filter(|i| i.preselected && i.selectable)
            .map(|i| i.id.clone())
            .collect(),
    ));
    let total_label = label("", &["headline", "numbers"]);
    let items_rc = Rc::new(items);
    let refresh_total = {
        let selected = selected.clone();
        let items = items_rc.clone();
        let total_label = total_label.clone();
        Rc::new(move || {
            let sel = selected.borrow();
            let (n, s) = items
                .iter()
                .filter(|i| sel.contains(&i.id))
                .fold((0u64, 0u64), |(n, s), i| (n + 1, s + i.size));
            total_label.set_text(&format!(
                "{} · {}",
                trn("{n} item", "{n} items", n),
                format_size(s)
            ));
        })
    };
    let list_box = vbox(12);
    let mut current_section = String::new();
    let mut group: Option<gtk::ListBox> = None;
    for it in items_rc.iter() {
        if group.is_none() || (opts.grouped && it.section != current_section) {
            current_section = it.section.clone();
            if opts.grouped {
                list_box.append(&label(&current_section, &["headline"]));
            }
            let lb = gtk::ListBox::new();
            lb.set_selection_mode(gtk::SelectionMode::None);
            lb.add_css_class("boxed-list");
            list_box.append(&lb);
            group = Some(lb);
        }
        let sel = selected.clone();
        let id = it.id.clone();
        let rt = refresh_total.clone();
        let is_on = sel.borrow().contains(&id);
        let row = item_row(it, is_on, false, move |on| {
            if on {
                sel.borrow_mut().insert(id.clone());
            } else {
                sel.borrow_mut().remove(&id);
            }
            rt();
        });
        if let Some(n) = &it.note {
            if it.selectable {
                row.set_subtitle(&format!("{} — {}", it.detail, n));
            }
        }
        group.as_ref().unwrap().append(&row);
    }
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_vexpand(true);
    scroll.set_child(Some(&list_box));
    body.append(&scroll);
    refresh_total();
    tv.set_content(Some(&body));

    let bar = hbox(8);
    bar.add_css_class("bottom-bar");
    bar.append(&total_label);
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    bar.append(&spacer);
    let cancel = button(&tr("Cancel"), &[]);
    let go = button(&opts.confirm, &["destructive-action"]);
    bar.append(&cancel);
    bar.append(&go);
    tv.add_bottom_bar(&bar);
    dialog.set_child(Some(&tv));
    {
        let d = dialog.clone();
        cancel.connect_clicked(move |_| {
            d.close();
        });
    }
    let after = Rc::new(after);
    {
        let d = dialog.clone();
        let trigger = opts.trigger;
        go.connect_clicked(move |_| {
            let sel = selected.borrow().clone();
            let mut chosen: Vec<Item> = items_rc
                .iter()
                .filter(|i| sel.contains(&i.id))
                .cloned()
                .collect();
            // A duplicate set never loses every copy: when all are ticked, the
            // suggested keeper (or the last copy) stays.
            let groups: HashSet<u64> = chosen.iter().filter_map(|i| i.dup_group).collect();
            for g in groups {
                let total = items_rc.iter().filter(|i| i.dup_group == Some(g)).count();
                let picked: Vec<&Item> = chosen.iter().filter(|i| i.dup_group == Some(g)).collect();
                if picked.len() == total {
                    let keep = picked
                        .iter()
                        .find(|i| i.dup_keeper)
                        .or(picked.last())
                        .map(|i| i.id.clone());
                    chosen.retain(|i| Some(&i.id) != keep.as_ref());
                }
            }
            d.close();
            if chosen.is_empty() {
                return;
            }
            let after = after.clone();
            run_clean(chosen, trigger, move |r| after(r));
        });
    }
    dialog.present(Some(&win));
}

/// Clean with a progress sheet, then show what happened.
pub fn run_clean(
    items: Vec<Item>,
    trigger: Trigger,
    after: impl Fn(purge_core::delete::Report) + 'static,
) {
    let Some(win) = window() else { return };
    let dialog = adw::Dialog::new();
    dialog.set_can_close(false);
    dialog.set_content_width(420);
    let bx = vbox(12);
    bx.set_margin_top(28);
    bx.set_margin_bottom(28);
    bx.set_margin_start(28);
    bx.set_margin_end(28);
    let title = label(&tr("Cleaning…"), &["section-title"]);
    let bar = gtk::ProgressBar::new();
    let now = label("", &["callout"]);
    now.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    bx.append(&title);
    bx.append(&bar);
    bx.append(&now);
    dialog.set_child(Some(&bx));
    dialog.present(Some(&win));
    let d = dialog.clone();
    state().clean(
        items,
        trigger,
        move |a, b, n| {
            bar.set_fraction(if b == 0 { 1.0 } else { a as f64 / b as f64 });
            now.set_text(&n);
        },
        move |report| {
            d.set_can_close(true);
            d.close();
            show_result(&report);
            after(report);
        },
    );
}

/// The cleanup result: freed space, then anything skipped and why.
pub fn show_result(report: &purge_core::delete::Report) {
    let Some(win) = window() else { return };
    let dialog = adw::Dialog::new();
    dialog.set_content_width(460);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    let bx = vbox(12);
    bx.add_css_class("celebrate");
    let trashed = report.entry.count(|o| *o == Outcome::Trashed);
    let deleted = report.entry.count(|o| *o == Outcome::Deleted);
    let skipped = report.skipped();
    let big = label(&format_size(report.freed()), &["display-small"]);
    big.set_xalign(0.5);
    bx.append(&big);
    let sub = label(&tr("freed"), &["callout"]);
    sub.set_xalign(0.5);
    bx.append(&sub);
    if trashed > 0 {
        let l = wrap_label(
            &trn(
                "{n} item moved to the Trash. You can put it back from there.",
                "{n} items moved to the Trash. You can put them back from there.",
                trashed as u64,
            ),
            &["callout"],
        );
        l.set_justify(gtk::Justification::Center);
        bx.append(&l);
    }
    if deleted > 0 {
        bx.append(&wrap_label(
            &trn(
                "{n} item removed for good.",
                "{n} items removed for good.",
                deleted as u64,
            ),
            &["callout"],
        ));
    }
    if !skipped.is_empty() {
        bx.append(&label(
            &trn(
                "{n} item skipped",
                "{n} items skipped",
                skipped.len() as u64,
            ),
            &["headline"],
        ));
        let lb = gtk::ListBox::new();
        lb.add_css_class("boxed-list");
        lb.set_selection_mode(gtk::SelectionMode::None);
        for s in skipped.iter().take(30) {
            let r = adw::ActionRow::new();
            r.set_use_markup(false);
            r.set_title(&s.name);
            if let Outcome::Skipped(why) = &s.outcome {
                r.set_subtitle(why);
            }
            lb.append(&r);
        }
        let sc = gtk::ScrolledWindow::new();
        sc.set_max_content_height(240);
        sc.set_propagate_natural_height(true);
        sc.set_child(Some(&lb));
        bx.append(&sc);
    }
    let ok = button(&tr("Done"), &["primary-action"]);
    ok.set_halign(gtk::Align::Center);
    {
        let d = dialog.clone();
        ok.connect_clicked(move |_| {
            d.close();
        });
    }
    bx.append(&ok);
    tv.set_content(Some(&bx));
    dialog.set_child(Some(&tv));
    dialog.present(Some(&win));
    maybe_support_nudge(report.freed());
}

fn maybe_support_nudge(freed: u64) {
    let st = state();
    if freed < 1_000_000_000 || st.settings.borrow().support_nudge_shown {
        return;
    }
    st.update_settings(|s| s.support_nudge_shown = true);
    toast(&tr(
        "Purge is free and open source. If it helped, star it or tell a friend.",
    ));
}

pub fn alert(heading: &str, body: &str) {
    let Some(win) = window() else { return };
    let d = adw::AlertDialog::new(Some(heading), Some(body));
    d.add_response("ok", &tr("OK"));
    d.present(Some(&win));
}

/// A yes/no question; `yes` runs on the confirm response.
pub fn confirm(
    heading: &str,
    body: &str,
    yes_label: &str,
    destructive: bool,
    yes: impl Fn() + 'static,
) {
    let Some(win) = window() else { return };
    let d = adw::AlertDialog::new(Some(heading), Some(body));
    d.add_response("cancel", &tr("Cancel"));
    d.add_response("yes", yes_label);
    d.set_response_appearance(
        "yes",
        if destructive {
            adw::ResponseAppearance::Destructive
        } else {
            adw::ResponseAppearance::Suggested
        },
    );
    d.set_default_response(Some("cancel"));
    d.connect_response(None, move |_, r| {
        if r == "yes" {
            yes();
        }
    });
    d.present(Some(&win));
}

pub fn clear(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

pub fn spacer() -> gtk::Box {
    let s = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    s.set_hexpand(true);
    s
}
