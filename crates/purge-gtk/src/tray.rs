//! The menu bar companion: recoverable space at a glance, quick open, and
//! scan / clean actions. Optional and off on a new install.

use crate::state::{state, Event};
use gtk::gio::prelude::*;
use gtk::glib;
use ksni::blocking::TrayMethods;
use purge_core::fsutil::format_size;
use purge_core::i18n::{fill, tr};
use std::cell::RefCell;

#[derive(Clone, Copy, Debug)]
pub enum Action {
    Open,
    ScanAll,
    CleanSafe,
    Quit,
}

struct PurgeTray {
    safe: u64,
    scanning: bool,
    tx: async_channel::Sender<Action>,
}

impl ksni::Tray for PurgeTray {
    fn id(&self) -> String {
        purge_core::integration::APP_ID.into()
    }
    fn title(&self) -> String {
        "Purge".into()
    }
    fn icon_name(&self) -> String {
        "io.github.PurgeLinux-symbolic".into()
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "Purge".into(),
            description: fill(
                &tr("{size} safe to clean"),
                &[("size", &format_size(self.safe))],
            ),
            ..Default::default()
        }
    }
    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.tx.send_blocking(Action::Open);
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;
        let send = |a: Action| -> Box<dyn Fn(&mut Self) + Send> {
            Box::new(move |t: &mut Self| {
                let _ = t.tx.send_blocking(a);
            })
        };
        vec![
            StandardItem {
                label: fill(
                    &tr("Recoverable: {size}"),
                    &[("size", &format_size(self.safe))],
                ),
                enabled: false,
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: tr("Open Purge"),
                activate: send(Action::Open),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: if self.scanning {
                    tr("Scanning…")
                } else {
                    tr("Scan Everything")
                },
                enabled: !self.scanning,
                activate: send(Action::ScanAll),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: tr("Clean Safe Files"),
                enabled: self.safe > 0,
                activate: send(Action::CleanSafe),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: tr("Quit Purge"),
                activate: send(Action::Quit),
                ..Default::default()
            }
            .into(),
        ]
    }
}

thread_local! {
    static HANDLE: RefCell<Option<ksni::blocking::Handle<PurgeTray>>> = const { RefCell::new(None) };
}

/// Show or hide the tray to match the setting.
pub fn sync() {
    let st = state();
    let on = st.settings.borrow().keep_in_tray;
    let running = HANDLE.with(|h| h.borrow().is_some());
    if on && !running {
        let (tx, rx) = async_channel::unbounded();
        let tray = PurgeTray {
            safe: st.safe_items().iter().map(|i| i.size).sum(),
            scanning: st.any_scanning(),
            tx,
        };
        match tray.spawn() {
            Ok(h) => HANDLE.with(|x| *x.borrow_mut() = Some(h)),
            Err(e) => {
                eprintln!("tray: {e}");
                return;
            }
        }
        glib::spawn_future_local(async move {
            while let Ok(a) = rx.recv().await {
                crate::handle_tray(a);
            }
        });
        let app = gtk::gio::Application::default();
        if let Some(app) = app {
            *st.hold.borrow_mut() = Some(app.hold());
        }
    } else if !on && running {
        HANDLE.with(|x| {
            if let Some(h) = x.borrow_mut().take() {
                h.shutdown().wait();
            }
        });
        st.hold.borrow_mut().take();
    }
}

pub fn refresh() {
    let st = state();
    let safe: u64 = st.safe_items().iter().map(|i| i.size).sum();
    let scanning = st.any_scanning();
    HANDLE.with(|x| {
        if let Some(h) = x.borrow().as_ref() {
            h.update(|t| {
                t.safe = safe;
                t.scanning = scanning;
            });
        }
    });
}

pub fn init() {
    sync();
    state().subscribe(|e| match e {
        Event::ScanFinished(_)
        | Event::ScanStarted(_)
        | Event::Cleaned(_)
        | Event::QueueChanged => refresh(),
        Event::SettingsChanged => sync(),
        Event::ScanProgress(_) | Event::Navigate(_) => {}
    });
}
