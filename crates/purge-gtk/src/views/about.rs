//! About: version, what Purge has freed so far, links, and updates.

use crate::state::{spawn_bg, state};
use crate::ui::{self, button, label, vbox};
use adw::prelude::*;
use purge_core::fsutil::format_size;
use purge_core::i18n::{fill, tr};
use purge_core::updater;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

thread_local! {
    static READY: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// An update downloaded and verified, waiting to be installed.
pub fn ready_update() -> Option<PathBuf> {
    READY.with(|r| r.borrow().clone())
}

pub struct About {
    pub widget: gtk::Box,
    status: gtk::Label,
    check: gtk::Button,
    restart: gtk::Button,
    freed: gtk::Label,
}

impl About {
    pub fn new() -> Rc<About> {
        let widget = vbox(12);
        widget.set_valign(gtk::Align::Center);
        widget.set_halign(gtk::Align::Center);
        widget.set_margin_top(24);
        widget.set_margin_bottom(24);
        let icon = gtk::Image::from_icon_name(purge_core::integration::APP_ID);
        icon.set_pixel_size(96);
        widget.append(&icon);
        let t = label("Purge", &["title-big"]);
        t.set_xalign(0.5);
        widget.append(&t);
        let sub = label(&tr("Free up your computer. Safely."), &["callout"]);
        sub.set_xalign(0.5);
        widget.append(&sub);
        let v = label(
            &fill(&tr("Version {v}"), &[("v", updater::VERSION)]),
            &["metadata"],
        );
        v.set_xalign(0.5);
        widget.append(&v);
        let freed = label("", &["headline", "numbers"]);
        freed.set_xalign(0.5);
        widget.append(&freed);
        let status = label("", &["callout"]);
        status.set_xalign(0.5);
        status.set_wrap(true);
        status.set_max_width_chars(50);
        widget.append(&status);
        let check = button(&tr("Check for Updates"), &[]);
        check.set_halign(gtk::Align::Center);
        widget.append(&check);
        let restart = button(&tr("Restart to Update"), &["primary-action"]);
        restart.set_halign(gtk::Align::Center);
        restart.set_visible(false);
        widget.append(&restart);
        let links = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        links.set_halign(gtk::Align::Center);
        let upstream = gtk::LinkButton::with_label(
            "https://github.com/jithin-sabu/purge-app",
            &tr("Based on Purge for Mac"),
        );
        links.append(&upstream);
        if let Some(repo) = updater::REPO {
            links.append(&gtk::LinkButton::with_label(
                &format!("https://github.com/{repo}/issues"),
                &tr("Report a problem"),
            ));
        }
        widget.append(&links);
        let lic = label(&tr("Free and open source under the MIT License. Brand icons from Simple Icons (CC0). Onest font under the SIL Open Font License."), &["metadata"]);
        lic.set_wrap(true);
        lic.set_max_width_chars(60);
        lic.set_justify(gtk::Justification::Center);
        widget.append(&lic);

        let me = Rc::new(About {
            widget,
            status,
            check,
            restart,
            freed,
        });
        {
            let m = Rc::downgrade(&me);
            me.check.connect_clicked(move |_| {
                if let Some(m) = m.upgrade() {
                    m.check_now(true);
                }
            });
        }
        me.restart.connect_clicked(|_| install_ready_and_restart());
        me.refresh();
        me
    }

    pub fn refresh(&self) {
        let s = state().settings.borrow().clone();
        self.freed.set_text(&fill(
            &tr("Purge has freed {size} on this computer"),
            &[("size", &format_size(s.lifetime_freed))],
        ));
        if !updater::configured() {
            self.status.set_text(&tr(
                "Update checks are off in this build. Update Purge the way you installed it.",
            ));
            self.check.set_sensitive(false);
        }
        self.restart.set_visible(ready_update().is_some());
    }

    pub fn check_now(self: &Rc<Self>, user: bool) {
        if !updater::configured() {
            return;
        }
        self.status.set_text(&tr("Checking…"));
        let m = Rc::downgrade(self);
        state().update_settings(|s| s.last_update_check = Some(purge_core::fsutil::now()));
        spawn_bg(updater::check, move |r| {
            let Some(m) = m.upgrade() else { return };
            match r {
                Ok(None) => m.status.set_text(&tr("Purge is up to date.")),
                Ok(Some(rel)) => {
                    m.status.set_text(&fill(
                        &tr("Purge {v} is available."),
                        &[("v", &rel.version)],
                    ));
                    if user || state().settings.borrow().auto_install_updates {
                        m.offer(rel);
                    }
                }
                Err(e) => m.status.set_text(&e),
            }
        });
    }

    fn offer(self: &Rc<Self>, rel: updater::Release) {
        let auto = state().settings.borrow().auto_install_updates;
        let m = Rc::downgrade(self);
        let download = move |rel: updater::Release| {
            let dir = state().env.cache.join("purge/updates");
            let m = m.clone();
            spawn_bg(
                move || updater::download(&rel, &dir),
                move |r| {
                    let Some(m) = m.upgrade() else { return };
                    match r {
                        Ok(p) => {
                            READY.with(|x| *x.borrow_mut() = Some(p));
                            m.status.set_text(&tr("The update is ready. It installs when Purge quits, or now with Restart to Update."));
                            m.restart.set_visible(true);
                        }
                        Err(e) => m.status.set_text(&e),
                    }
                },
            );
        };
        if auto {
            download(rel);
            return;
        }
        let Some(win) = ui::window() else { return };
        let d = adw::AlertDialog::new(
            Some(&fill(&tr("Purge {v} is available"), &[("v", &rel.version)])),
            Some(&rel.notes),
        );
        d.add_response("later", &tr("Later"));
        d.add_response("install", &tr("Install Update"));
        d.set_response_appearance("install", adw::ResponseAppearance::Suggested);
        let rel2 = rel.clone();
        d.connect_response(None, move |_, r| {
            if r == "install" {
                download(rel2.clone());
            }
        });
        d.present(Some(&win));
    }
}

/// Install a ready update and start the new version.
pub fn install_ready_and_restart() {
    let Some(p) = ready_update() else { return };
    spawn_bg(
        move || updater::install(&p),
        |r| match r {
            Ok(()) => {
                let exe = purge_core::integration::sibling_binary("purge");
                let _ = std::process::Command::new(exe).spawn();
                if let Some(app) = gtk::gio::Application::default() {
                    app.quit();
                }
            }
            Err(e) => ui::alert(&tr("The update couldn't be installed"), &e),
        },
    );
}

/// At quit: install a downloaded update when installing automatically is on.
/// Runs once, though both Quit and the app's shutdown call it.
pub fn install_on_quit() {
    thread_local! {
        static DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    if let (Some(p), true) = (
        ready_update(),
        state().settings.borrow().auto_install_updates,
    ) {
        let _ = updater::install(&p);
    }
}
