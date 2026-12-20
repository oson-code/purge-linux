//! Settings, in five groups: General, Cleaning, Uninstalling, Updates and
//! History, and Uninstall.

use crate::state::{spawn_bg, state, Event};
use crate::ui::{self, button, label, vbox};
use adw::prelude::*;
use gtk::gio;
use purge_core::fsutil::{format_size, relative_time};
use purge_core::i18n::{fill, tr, trn};
use purge_core::integration as integ;
use purge_core::store::{Appearance, CleanInterval, History, HistoryEntry, IntervalUnit, Outcome};
use std::path::PathBuf;
use std::rc::Rc;

pub struct SettingsPage {
    pub widget: adw::PreferencesPage,
    other_group: adw::PreferencesGroup,
    excluded_group: adw::PreferencesGroup,
    apps_group: adw::PreferencesGroup,
    history_group: adw::PreferencesGroup,
    next_row: adw::ActionRow,
    dynamic: std::cell::RefCell<Vec<(adw::PreferencesGroup, gtk::Widget)>>,
    history_rows: std::cell::RefCell<Vec<gtk::Widget>>,
    /// Reload the history on the next refresh; it only changes with a clean.
    history_stale: std::cell::Cell<bool>,
    refresh: Rc<ui::Refresh>,
}

fn switch(title: &str, subtitle: &str, active: bool, f: impl Fn(bool) + 'static) -> adw::SwitchRow {
    let r = adw::SwitchRow::new();
    r.set_title(title);
    if !subtitle.is_empty() {
        r.set_subtitle(subtitle);
    }
    r.set_active(active);
    r.connect_active_notify(move |r| f(r.is_active()));
    r
}

fn combo(
    title: &str,
    options: &[String],
    selected: u32,
    f: impl Fn(u32) + 'static,
) -> adw::ComboRow {
    let r = adw::ComboRow::new();
    r.set_title(title);
    let refs: Vec<&str> = options.iter().map(|s| s.as_str()).collect();
    r.set_model(Some(&gtk::StringList::new(&refs)));
    r.set_selected(selected);
    r.connect_selected_notify(move |r| f(r.selected()));
    r
}

fn pick_folder(done: impl Fn(PathBuf) + 'static) {
    let d = gtk::FileDialog::new();
    d.set_modal(true);
    d.select_folder(ui::window().as_ref(), gio::Cancellable::NONE, move |r| {
        if let Ok(f) = r {
            if let Some(p) = f.path() {
                done(p);
            }
        }
    });
}

const STALE: [u32; 6] = [30, 90, 180, 365, 730, 0];

impl SettingsPage {
    pub fn new() -> Rc<SettingsPage> {
        let st = state();
        let s = st.settings.borrow().clone();
        let page = adw::PreferencesPage::new();
        page.set_title(&tr("Settings"));

        // General
        let g = adw::PreferencesGroup::new();
        g.set_title(&tr("General"));
        let login = switch(&tr("Launch Purge at login"), "", s.launch_at_login, |on| {
            let st = state();
            st.update_settings(|s| s.launch_at_login = on);
            let hidden = st.settings.borrow().start_hidden;
            if integ::set_launch_at_login(&st.env, on, hidden).is_err() {
                ui::toast(&tr("Couldn't change the login item."));
            }
        });
        let hidden = switch(
            &tr("Start in the menu bar"),
            &tr("At login, open only the menu bar companion, not the window."),
            s.start_hidden,
            |on| {
                let st = state();
                st.update_settings(|s| s.start_hidden = on);
                let login = st.settings.borrow().launch_at_login;
                let _ = integ::set_launch_at_login(&st.env, login, on);
            },
        );
        login.set_sensitive(s.keep_in_tray);
        hidden.set_sensitive(s.keep_in_tray);
        let (l2, h2) = (login.clone(), hidden.clone());
        let tray = switch(&tr("Keep Purge in the menu bar"), &tr("Purge keeps running after you close the window. On GNOME this needs the AppIndicator extension."), s.keep_in_tray, move |on| {
            state().update_settings(|s| s.keep_in_tray = on);
            l2.set_sensitive(on);
            h2.set_sensitive(on);
            crate::tray::sync();
        });
        g.add(&tray);
        g.add(&login);
        g.add(&hidden);
        let appearance = combo(
            &tr("Appearance"),
            &[tr("Auto"), tr("Light"), tr("Dark")],
            match s.appearance {
                Appearance::Auto => 0,
                Appearance::Light => 1,
                Appearance::Dark => 2,
            },
            |i| {
                state().update_settings(|s| {
                    s.appearance = match i {
                        1 => Appearance::Light,
                        2 => Appearance::Dark,
                        _ => Appearance::Auto,
                    }
                });
                crate::apply_appearance();
            },
        );
        g.add(&appearance);
        page.add(&g);

        // Cleaning
        let g = adw::PreferencesGroup::new();
        g.set_title(&tr("Cleaning"));
        let next_row = adw::ActionRow::new();
        next_row.set_title(&tr("Next clean"));
        let freq_idx = match s.clean_interval {
            CleanInterval::Weekly => 0,
            CleanInterval::Monthly => 1,
            CleanInterval::Quarterly => 2,
            CleanInterval::Custom { .. } => 3,
        };
        let custom = adw::SpinRow::with_range(1.0, 365.0, 1.0);
        custom.set_title(&tr("Every"));
        let unit = gtk::DropDown::from_strings(&[
            tr("days").as_str(),
            tr("weeks").as_str(),
            tr("months").as_str(),
        ]);
        unit.set_valign(gtk::Align::Center);
        custom.add_suffix(&unit);
        if let CleanInterval::Custom { amount, unit: u } = s.clean_interval {
            custom.set_value(amount as f64);
            unit.set_selected(match u {
                IntervalUnit::Days => 0,
                IntervalUnit::Weeks => 1,
                IntervalUnit::Months => 2,
            });
        } else {
            custom.set_value(2.0);
            unit.set_selected(1);
        }
        custom.set_visible(freq_idx == 3);
        let set_custom = {
            let custom = custom.clone();
            let unit = unit.clone();
            move || {
                let u = match unit.selected() {
                    0 => IntervalUnit::Days,
                    2 => IntervalUnit::Months,
                    _ => IntervalUnit::Weeks,
                };
                let amount = custom.value() as u32;
                state().update_settings(|s| {
                    s.clean_interval = CleanInterval::Custom { amount, unit: u }
                });
            }
        };
        let sc1 = set_custom.clone();
        custom.connect_value_notify(move |_| sc1());
        let sc2 = set_custom.clone();
        unit.connect_selected_notify(move |_| sc2());
        let freq = {
            let custom = custom.clone();
            combo(
                &tr("How often"),
                &[
                    tr("Weekly"),
                    tr("Monthly"),
                    tr("Every 3 months"),
                    tr("Custom"),
                ],
                freq_idx,
                move |i| {
                    custom.set_visible(i == 3);
                    match i {
                        0 => state().update_settings(|s| s.clean_interval = CleanInterval::Weekly),
                        1 => state().update_settings(|s| s.clean_interval = CleanInterval::Monthly),
                        2 => {
                            state().update_settings(|s| s.clean_interval = CleanInterval::Quarterly)
                        }
                        _ => set_custom(),
                    }
                },
            )
        };
        freq.set_sensitive(s.auto_clean);
        custom.set_sensitive(s.auto_clean);
        let (f2, c2) = (freq.clone(), custom.clone());
        let auto = switch(&tr("Clean automatically"), &tr("Purge reminds you when a clean is due and runs it the next time you open Purge. It never cleans in the background."), s.auto_clean, move |on| {
            let st = state();
            st.update_settings(|s| {
                s.auto_clean = on;
                if on && s.auto_clean_enabled_at.is_none() {
                    s.auto_clean_enabled_at = Some(purge_core::fsutil::now());
                }
            });
            f2.set_sensitive(on);
            c2.set_sensitive(on);
            let s = st.settings.borrow().clone();
            let _ = purge_core::schedule::sync_timer(&st.env, &s);
        });
        g.add(&auto);
        g.add(&freq);
        g.add(&custom);
        g.add(&next_row);
        let stale_idx = STALE.iter().position(|d| *d == s.stale_days).unwrap_or(1) as u32;
        let stale = combo(
            &tr("Projects count as stale after"),
            &[
                tr("1 month"),
                tr("3 months"),
                tr("6 months"),
                tr("1 year"),
                tr("2 years"),
                tr("Show all"),
            ],
            stale_idx,
            |i| {
                state().update_settings(|s| s.stale_days = STALE[i.min(5) as usize]);
                state().scan(purge_core::Category::DevTools);
            },
        );
        stale.set_subtitle(&tr(
            "Age is measured from the last change anywhere in the project, including git activity.",
        ));
        g.add(&stale);
        page.add(&g);

        let other_group = adw::PreferencesGroup::new();
        other_group.set_title(&tr("Other folders to scan"));
        other_group.set_description(Some(&tr("Folders and drives Large Files and Developer Projects scan besides your home folders. Only disks attached to this computer.")));
        let add = button(&tr("Add Folder…"), &["flat"]);
        add.connect_clicked(|_| {
            pick_folder(|p| {
                let env = state().env.clone();
                if purge_core::safety::is_protected(&p, &env)
                    && p != *"/"
                    && !p.starts_with("/media")
                    && !p.starts_with("/mnt")
                    && !p.starts_with("/run/media")
                {
                    ui::alert(
                        &tr("Can't add this folder"),
                        &tr(
                            "Purge doesn't scan system folders or your whole home folder this way.",
                        ),
                    );
                    return;
                }
                if !purge_core::fsutil::is_on_local_disk(&p)
                    || purge_core::scan::large::is_off_limits(&p)
                {
                    ui::alert(
                        &tr("Can't add this folder"),
                        &tr(
                            "It is on a network share, a cloud drive, a backup or a synced folder.",
                        ),
                    );
                    return;
                }
                state().update_settings(|s| {
                    if !s.other_folders.contains(&p) {
                        s.other_folders.push(p.clone())
                    }
                });
            })
        });
        other_group.set_header_suffix(Some(&add));
        page.add(&other_group);

        let excluded_group = adw::PreferencesGroup::new();
        excluded_group.set_title(&tr("Excluded folders"));
        excluded_group.set_description(Some(&tr("Right-click a row in App Caches, Dev Tools or Large Files and choose Exclude from Scans to add one. Excluding only ever narrows what Purge looks at.")));
        page.add(&excluded_group);

        // Uninstalling
        let g = adw::PreferencesGroup::new();
        g.set_title(&tr("Uninstalling"));
        let fm_sub = if integ::nautilus_python_available() {
            tr("Right-click an app's .desktop file or AppImage in Files and choose Uninstall with Purge.")
        } else {
            tr("Needs the nautilus-python package (sudo apt install python3-nautilus).")
        };
        g.add(&switch(
            &tr("Uninstall from the Files right-click menu"),
            &fm_sub,
            s.file_manager_menu,
            |on| {
                let st = state();
                st.update_settings(|s| s.file_manager_menu = on);
                if integ::set_file_manager_menu(&st.env, on).is_err() {
                    ui::toast(&tr("Couldn't change the Files extension."));
                } else if on {
                    ui::toast(&tr("Restart Files (nautilus -q) to see the new menu item."));
                }
            },
        ));
        g.add(&switch(&tr("Review leftovers when an app is deleted"), &tr("A small background watcher notices when an app is removed, even while Purge is closed, and opens Purge with just that app's leftovers. Nothing moves without your review."), s.watch_deleted_apps, |on| {
            let st = state();
            st.update_settings(|s| s.watch_deleted_apps = on);
            let _ = integ::set_watcher(&st.env, on);
        }));
        let admin = integ::is_admin_user();
        let admin_row = switch(
            &if admin {
                tr("Remove system apps without a password")
            } else {
                tr("Remove system apps")
            },
            &if admin {
                tr("Lets the Purge admin helper remove APT and Snap apps and system junk without asking for your password each time. Needs Purge installed system-wide.")
            } else {
                tr("Purge asks for an administrator's password each time.")
            },
            s.admin_without_password && integ::admin_rule_installed(),
            |on| {
                spawn_bg(
                    move || integ::set_admin_without_password(on),
                    move |r| match r {
                        Ok(()) => state().update_settings(|s| s.admin_without_password = on),
                        Err(e) => ui::alert(&tr("Couldn't change this"), &e),
                    },
                )
            },
        );
        admin_row.set_sensitive(admin);
        g.add(&admin_row);
        page.add(&g);
        let apps_group = adw::PreferencesGroup::new();
        apps_group.set_title(&tr("Where Purge looks for apps"));
        apps_group.set_description(Some(&tr("Besides the system's app lists, ~/Applications and the Applications folder at the top of any drive you plug in.")));
        let add = button(&tr("Add Folder…"), &["flat"]);
        add.connect_clicked(|_| {
            pick_folder(|p| {
                // Everything in an app folder can be uninstalled as an app, so
                // it must not be one that holds settings or the system.
                if !purge_core::safety::is_usable_app_folder(&p, &state().env) {
                    ui::alert(
                        &tr("Can't add this folder"),
                        &tr("Apps can't be looked for in your home folder itself, a hidden folder in it, or a system folder. Choose the folder your apps are in, such as ~/Applications."),
                    );
                    return;
                }
                state().update_settings(|s| {
                    if !s.app_folders.contains(&p) {
                        s.app_folders.push(p.clone())
                    }
                });
                state().scan(purge_core::Category::Apps);
            })
        });
        apps_group.set_header_suffix(Some(&add));
        page.add(&apps_group);

        // Updates and History
        let g = adw::PreferencesGroup::new();
        g.set_title(&tr("Updates and History"));
        g.add(&switch(
            &tr("Check for updates automatically"),
            "",
            s.check_updates,
            |on| state().update_settings(|s| s.check_updates = on),
        ));
        g.add(&switch(
            &tr("Install updates automatically"),
            &tr("New versions download in the background and install the next time Purge quits."),
            s.auto_install_updates,
            |on| state().update_settings(|s| s.auto_install_updates = on),
        ));
        page.add(&g);
        let history_group = adw::PreferencesGroup::new();
        history_group.set_title(&tr("Cleaning history"));
        page.add(&history_group);

        // Uninstall
        let g = adw::PreferencesGroup::new();
        g.set_title(&tr("Uninstall"));
        let row = adw::ActionRow::new();
        row.set_title(&tr("Uninstall Purge"));
        row.set_subtitle(&tr(
            "Turns off everything Purge runs in the background, then moves Purge to the Trash.",
        ));
        let b = button(&tr("Uninstall…"), &["destructive-action"]);
        b.set_valign(gtk::Align::Center);
        b.connect_clicked(|_| self_uninstall_sheet());
        row.add_suffix(&b);
        g.add(&row);
        page.add(&g);

        let refresh = ui::Refresh::new(&page);
        let me = Rc::new(SettingsPage {
            widget: page,
            other_group,
            excluded_group,
            apps_group,
            history_group,
            next_row,
            dynamic: Default::default(),
            history_rows: Default::default(),
            history_stale: std::cell::Cell::new(true),
            refresh,
        });
        {
            let m = Rc::downgrade(&me);
            me.refresh.set_run(move || {
                if let Some(m) = m.upgrade() {
                    m.refresh();
                }
            });
        }
        {
            let m = Rc::downgrade(&me);
            state().subscribe(move |e| {
                if let Some(m) = m.upgrade() {
                    match e {
                        Event::SettingsChanged => m.refresh.request(),
                        Event::Cleaned(_) => {
                            m.history_stale.set(true);
                            m.refresh.request();
                        }
                        Event::ScanStarted(_)
                        | Event::ScanProgress(_)
                        | Event::ScanFinished(_)
                        | Event::QueueChanged
                        | Event::Navigate(_) => {}
                    }
                }
            });
        }
        // Filled in when first shown.
        me.refresh.request();
        me
    }

    /// Rebuild the lists that change: folders, exclusions, next clean, and
    /// the history after a clean.
    pub fn refresh(&self) {
        self.refresh.clear();
        if self.history_stale.replace(false) {
            self.refresh_history();
        }
        for (g, w) in self.dynamic.borrow_mut().drain(..) {
            g.remove(&w);
        }
        let st = state();
        let s = st.settings.borrow().clone();
        self.next_row
            .set_subtitle(&match purge_core::schedule::next_due(&s) {
                Some(t) => chrono::DateTime::from_timestamp(t, 0)
                    .map(|d| d.with_timezone(&chrono::Local).format("%x").to_string())
                    .unwrap_or_default(),
                None => tr("Off"),
            });
        let mut dynamic = vec![];
        let mut add_list = |group: &adw::PreferencesGroup,
                            entries: Vec<(PathBuf, String)>,
                            empty: String,
                            remove: Rc<dyn Fn(PathBuf)>| {
            if entries.is_empty() {
                let r = adw::ActionRow::new();
                r.set_title(&empty);
                r.add_css_class("dim-label");
                group.add(&r);
                dynamic.push((group.clone(), r.upcast::<gtk::Widget>()));
            }
            for (p, sub) in entries {
                let r = adw::ActionRow::new();
                r.set_use_markup(false);
                r.set_title(&st.env.display(&p));
                if !sub.is_empty() {
                    r.set_subtitle(&sub);
                }
                let b = gtk::Button::from_icon_name("list-remove-symbolic");
                b.add_css_class("flat");
                b.add_css_class("circular");
                b.set_valign(gtk::Align::Center);
                b.set_tooltip_text(Some(&tr("Remove from the list")));
                let rm = remove.clone();
                let p2 = p.clone();
                b.connect_clicked(move |_| rm(p2.clone()));
                r.add_suffix(&b);
                group.add(&r);
                dynamic.push((group.clone(), r.upcast::<gtk::Widget>()));
            }
        };
        add_list(
            &self.other_group,
            s.other_folders
                .iter()
                .map(|p| {
                    (
                        p.clone(),
                        if p.exists() {
                            String::new()
                        } else {
                            tr("Not connected: skipped until it is back")
                        },
                    )
                })
                .collect(),
            tr("None yet"),
            Rc::new(|p| state().update_settings(|s| s.other_folders.retain(|x| *x != p))),
        );
        add_list(
            &self.excluded_group,
            s.excluded_sizes
                .iter()
                .map(|(p, size)| (p.clone(), format_size(*size)))
                .collect(),
            tr("Nothing excluded"),
            Rc::new(|p| state().update_settings(|s| s.unexclude(&p))),
        );
        add_list(
            &self.apps_group,
            s.app_folders
                .iter()
                .map(|p| (p.clone(), String::new()))
                .collect(),
            tr("No extra folders"),
            Rc::new(|p| state().update_settings(|s| s.app_folders.retain(|x| *x != p))),
        );
        *self.dynamic.borrow_mut() = dynamic;
    }

    fn refresh_history(&self) {
        for w in self.history_rows.borrow_mut().drain(..) {
            self.history_group.remove(&w);
        }
        let st = state();
        let mut rows: Vec<gtk::Widget> = vec![];
        let h = History::load(&st.env);
        if h.entries.is_empty() {
            let r = adw::ActionRow::new();
            r.set_title(&tr("No cleanups yet"));
            self.history_group.add(&r);
            rows.push(r.upcast());
        } else {
            let total: u64 = h.entries.iter().map(|e| e.freed).sum();
            self.history_group.set_description(Some(&fill(
                &tr("{size} freed in all"),
                &[("size", &format_size(total))],
            )));
        }
        for e in h.entries.iter().take(30) {
            let r = adw::ActionRow::new();
            r.set_title(&format!("{} · {}", format_size(e.freed), e.trigger.title()));
            r.set_subtitle(&format!(
                "{} · {}",
                relative_time(e.date),
                trn("{n} item", "{n} items", e.lines.len() as u64)
            ));
            r.set_activatable(true);
            r.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
            let e2 = e.clone();
            r.connect_activated(move |_| history_detail(&e2));
            self.history_group.add(&r);
            rows.push(r.upcast());
        }
        *self.history_rows.borrow_mut() = rows;
    }
}

/// One clean: what went to the Trash, what was removed for good, what was skipped.
pub fn history_detail(e: &HistoryEntry) {
    let Some(win) = ui::window() else { return };
    let d = adw::Dialog::new();
    d.set_title(&e.trigger.title());
    d.set_content_width(560);
    d.set_content_height(520);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    let page = adw::PreferencesPage::new();
    let date = chrono::DateTime::from_timestamp(e.date, 0)
        .map(|d| d.with_timezone(&chrono::Local).format("%c").to_string())
        .unwrap_or_default();
    let head = adw::PreferencesGroup::new();
    head.set_title(&fill(
        &tr("{size} freed"),
        &[("size", &format_size(e.freed))],
    ));
    head.set_description(Some(&date));
    page.add(&head);
    for (title, pred) in [
        (
            tr("Moved to the Trash"),
            Box::new(|o: &Outcome| *o == Outcome::Trashed) as Box<dyn Fn(&Outcome) -> bool>,
        ),
        (
            tr("Removed for good"),
            Box::new(|o: &Outcome| *o == Outcome::Deleted),
        ),
        (
            tr("Skipped"),
            Box::new(|o: &Outcome| matches!(o, Outcome::Skipped(_))),
        ),
    ] {
        let lines: Vec<_> = e.lines.iter().filter(|l| pred(&l.outcome)).collect();
        if lines.is_empty() {
            continue;
        }
        let g = adw::PreferencesGroup::new();
        g.set_title(&title);
        for l in lines {
            let r = adw::ActionRow::new();
            r.set_use_markup(false);
            r.set_title(&l.name);
            r.set_subtitle(&match &l.outcome {
                Outcome::Skipped(why) => why.clone(),
                Outcome::Trashed | Outcome::Deleted => l.path.clone(),
            });
            r.add_suffix(&label(&format_size(l.size), &["metadata"]));
            g.add(&r);
        }
        page.add(&g);
    }
    tv.set_content(Some(&page));
    d.set_child(Some(&tv));
    d.present(Some(&win));
}

/// Uninstall Purge: list what runs in the background, turn each off and
/// check it really stopped, then move Purge to the Trash and quit.
pub fn self_uninstall_sheet() {
    let Some(win) = ui::window() else { return };
    let env = state().env.clone();
    let d = adw::Dialog::new();
    d.set_title(&tr("Uninstall Purge"));
    d.set_content_width(480);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    let bx = vbox(12);
    bx.set_margin_start(20);
    bx.set_margin_end(20);
    bx.set_margin_top(8);
    bx.set_margin_bottom(20);
    bx.append(&ui::wrap_label(&tr("Purge turns off what it runs in the background, checks each one really stopped, then moves itself to the Trash and quits."), &["callout"]));
    let lb = gtk::ListBox::new();
    lb.add_css_class("boxed-list");
    lb.set_selection_mode(gtk::SelectionMode::None);
    for p in integ::background_parts(&env) {
        let r = adw::ActionRow::new();
        r.set_title(&p.name);
        r.add_suffix(&ui::tag(
            &if p.on { tr("On") } else { tr("Off") },
            if p.on { "tag-check" } else { "tag-label" },
        ));
        lb.append(&r);
    }
    bx.append(&lb);
    let data = gtk::CheckButton::with_label(&tr("Also move settings and history to the Trash"));
    bx.append(&data);
    bx.append(&ui::wrap_label(
        &tr("Nothing is deleted permanently; you empty the Trash when you're ready."),
        &["callout"],
    ));
    let go = button(&tr("Uninstall"), &["destructive-action"]);
    go.set_halign(gtk::Align::End);
    bx.append(&go);
    tv.set_content(Some(&bx));
    d.set_child(Some(&tv));
    {
        let d2 = d.clone();
        go.connect_clicked(move |_| {
            let with_data = data.is_active();
            let env = env.clone();
            d2.close();
            let env2 = env.clone();
            spawn_bg(move || integ::turn_off_background(&env2), move |left| {
                let proceed = {
                    let env = env.clone();
                    move || {
                        let env = env.clone();
                        spawn_bg(move || integ::uninstall_self(&env, with_data), |r| match r {
                            Ok(()) => {
                                let dlg = adw::AlertDialog::new(Some(&tr("Purge is uninstalled")), Some(&tr("Your files were not touched. Purge is in the Trash and will quit now.")));
                                dlg.add_response("quit", &tr("Quit"));
                                dlg.connect_response(None, |_, _| {
                                    if let Some(app) = gio::Application::default() {
                                        app.quit();
                                    }
                                });
                                if let Some(w) = ui::window() {
                                    dlg.present(Some(&w));
                                }
                            }
                            Err(e) => ui::alert(&tr("Purge couldn't uninstall itself"), &e),
                        });
                    }
                };
                if left.is_empty() {
                    proceed();
                } else {
                    let names: Vec<String> = left.iter().map(|p| p.name.clone()).collect();
                    ui::confirm(&tr("Some parts are still on"), &names.join("\n"), &tr("Uninstall Anyway"), true, proceed);
                }
            });
        });
    }
    d.present(Some(&win));
}
