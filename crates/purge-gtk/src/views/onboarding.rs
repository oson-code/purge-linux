//! First run: a welcome, a first scan, the results with a button that moves
//! the safe items to the Trash, a celebration, and an optional "look deeper".

use crate::state::{state, Event};
use crate::ui::{self, button, label, vbox};
use adw::prelude::*;
use purge_core::fsutil::format_size;
use purge_core::i18n::{fill, tr, trn};
use purge_core::model::Category;
use purge_core::store::Trigger;
use std::rc::Rc;

pub struct Onboarding {
    pub widget: gtk::Stack,
    results_title: gtk::Label,
    results_body: gtk::Label,
    clean: gtk::Button,
    done_size: gtk::Label,
    on_finish: Rc<dyn Fn()>,
}

fn page(children: &[&gtk::Widget]) -> gtk::Box {
    let b = vbox(16);
    b.set_valign(gtk::Align::Center);
    b.set_halign(gtk::Align::Center);
    b.set_width_request(460);
    for c in children {
        b.append(*c);
    }
    b
}

fn center(l: gtk::Label) -> gtk::Label {
    l.set_xalign(0.5);
    l.set_justify(gtk::Justification::Center);
    l.set_wrap(true);
    l.set_max_width_chars(52);
    l
}

impl Onboarding {
    pub fn new(on_finish: impl Fn() + 'static) -> Rc<Onboarding> {
        let stack = gtk::Stack::new();
        stack.set_transition_type(gtk::StackTransitionType::SlideLeft);

        // Welcome
        let icon = gtk::Image::from_icon_name(purge_core::integration::APP_ID);
        icon.set_pixel_size(112);
        let start = button(&tr("Get Started"), &["primary-action"]);
        start.set_halign(gtk::Align::Center);
        let welcome = page(&[
            icon.upcast_ref(),
            center(label(&tr("Free up your computer. Safely."), &["title-big"])).upcast_ref(),
            center(label(&tr("Purge clears the cache and junk your computer piles up on its own. Files go to the Trash, so you can put them back."), &["callout"])).upcast_ref(),
            start.upcast_ref(),
        ]);
        stack.add_named(&welcome, Some("welcome"));

        // Scanning
        let spinner = adw::Spinner::new();
        spinner.set_size_request(48, 48);
        let scanning = page(&[
            spinner.upcast_ref(),
            center(label(
                &tr("Looking through caches and developer tools…"),
                &["section-title"],
            ))
            .upcast_ref(),
            center(label(
                &tr("This takes a moment. Nothing is removed without your say."),
                &["callout"],
            ))
            .upcast_ref(),
        ]);
        stack.add_named(&scanning, Some("scanning"));

        // Results
        let results_title = center(label("", &["display-small"]));
        let results_body = center(label("", &["callout"]));
        let clean = button(&tr("Move Safe Items to Trash"), &["primary-action"]);
        clean.set_halign(gtk::Align::Center);
        let skip = button(&tr("Not Now"), &["flat"]);
        skip.set_halign(gtk::Align::Center);
        let results = page(&[
            results_title.upcast_ref(),
            results_body.upcast_ref(),
            clean.upcast_ref(),
            skip.upcast_ref(),
        ]);
        stack.add_named(&results, Some("results"));

        // Celebration
        let done_size = center(label("", &["display"]));
        let next = button(&tr("Continue"), &["primary-action"]);
        next.set_halign(gtk::Align::Center);
        let celebrate = page(&[
            done_size.upcast_ref(),
            center(label(
                &tr("freed, and all of it is in the Trash if you change your mind."),
                &["callout"],
            ))
            .upcast_ref(),
            next.upcast_ref(),
        ]);
        stack.add_named(&celebrate, Some("celebrate"));

        // Look deeper
        let admin_btn = button(&tr("Set Up the Admin Helper"), &[]);
        admin_btn.set_halign(gtk::Align::Center);
        let finish = button(&tr("Open Purge"), &["primary-action"]);
        finish.set_halign(gtk::Align::Center);
        let deeper = page(&[
            center(label(&tr("Look deeper"), &["title-big"])).upcast_ref(),
            center(label(&tr("Purge works in your home folder without asking. To remove system apps, old package downloads and the system journal, it uses a small admin helper that asks for your password. If you are an administrator, you can let it skip the password in Settings."), &["callout"])).upcast_ref(),
            admin_btn.upcast_ref(),
            finish.upcast_ref(),
        ]);
        stack.add_named(&deeper, Some("deeper"));

        let me = Rc::new(Onboarding {
            widget: stack.clone(),
            results_title,
            results_body,
            clean,
            done_size,
            on_finish: Rc::new(on_finish),
        });
        {
            let s = stack.clone();
            start.connect_clicked(move |_| {
                s.set_visible_child_name("scanning");
                let st = state();
                st.scan(Category::AppCaches);
            });
        }
        {
            let m = Rc::downgrade(&me);
            let s = stack.clone();
            state().subscribe(move |e| {
                let Some(m) = m.upgrade() else { return };
                if s.visible_child_name().as_deref() != Some("scanning") {
                    return;
                }
                match e {
                    Event::ScanFinished(Category::AppCaches) => state().scan(Category::DevTools),
                    Event::ScanFinished(Category::DevTools) => m.show_results(),
                    Event::ScanStarted(_)
                    | Event::ScanProgress(_)
                    | Event::ScanFinished(_)
                    | Event::QueueChanged
                    | Event::SettingsChanged
                    | Event::Cleaned(_)
                    | Event::Navigate(_) => {}
                }
            });
        }
        {
            let m = Rc::downgrade(&me);
            let s = stack.clone();
            me.clean.connect_clicked(move |_| {
                let Some(m) = m.upgrade() else { return };
                let items = state().safe_items();
                let s = s.clone();
                let m2 = Rc::downgrade(&m);
                ui::run_clean(items, Trigger::Onboarding, move |r| {
                    if let Some(m) = m2.upgrade() {
                        m.done_size.set_text(&format_size(r.freed()));
                    }
                    s.set_visible_child_name("celebrate");
                });
            });
        }
        {
            let s = stack.clone();
            skip.connect_clicked(move |_| s.set_visible_child_name("deeper"));
        }
        {
            let s = stack.clone();
            next.connect_clicked(move |_| s.set_visible_child_name("deeper"));
        }
        admin_btn.connect_clicked(|_| {
            if purge_core::delete::helper_path().is_none() {
                ui::alert(
                    &tr("Admin helper not installed"),
                    &tr("Install Purge from its package to use the admin helper."),
                );
            } else {
                ui::toast(&tr(
                    "Turn on \"Remove system apps without a password\" in Settings → Uninstalling.",
                ));
            }
        });
        {
            let m = Rc::downgrade(&me);
            finish.connect_clicked(move |_| {
                state().update_settings(|s| s.onboarding_done = true);
                if let Some(m) = m.upgrade() {
                    (m.on_finish)();
                }
            });
        }
        me
    }

    fn show_results(&self) {
        let items = state().safe_items();
        let size: u64 = items.iter().map(|i| i.size).sum();
        self.results_title.set_text(&format_size(size));
        self.results_body.set_text(&if items.is_empty() {
            tr("Nothing is safe to clean right now. Your computer is tidy.")
        } else {
            fill(&tr("{items} are safe to clean: caches and build files that apps make again by themselves."), &[("items", &trn("{n} item", "{n} items", items.len() as u64))])
        });
        self.clean.set_visible(!items.is_empty());
        self.widget.set_visible_child_name("results");
    }
}
