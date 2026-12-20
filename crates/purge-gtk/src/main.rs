//! Purge for Linux: free up your computer. Safely.

mod search;
mod state;
mod tray;
mod ui;
mod views;
mod window;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use purge_core::i18n::{fill, tr};
use purge_core::model::Category;
use purge_core::store::{Appearance, Trigger};
use state::{state, Event};
use std::cell::RefCell;
use std::rc::Rc;

thread_local! {
    static WINDOW: RefCell<Option<Rc<window::Window>>> = const { RefCell::new(None) };
    static DARK_CSS: RefCell<Option<gtk::CssProvider>> = const { RefCell::new(None) };
}

fn win() -> Option<Rc<window::Window>> {
    WINDOW.with(|w| w.borrow().clone())
}

/// Show the window, building it the first time.
pub fn present() {
    match win() {
        Some(w) => {
            w.win.set_visible(true);
            w.win.present();
        }
        None => {
            if let Some(app) =
                gio::Application::default().and_then(|a| a.downcast::<adw::Application>().ok())
            {
                build(&app, true);
            }
        }
    }
}

pub fn quit() {
    views::about::install_on_quit();
    if let Some(app) = gio::Application::default() {
        state().hold.borrow_mut().take();
        app.quit();
    }
}

pub fn handle_tray(a: tray::Action) {
    match a {
        tray::Action::Open => present(),
        tray::Action::ScanAll => state().scan_everything(),
        tray::Action::CleanSafe => {
            present();
            views::overview::clean_safe_items();
        }
        tray::Action::Quit => quit(),
    }
}

pub fn apply_appearance() {
    let sm = adw::StyleManager::default();
    sm.set_color_scheme(match state().settings.borrow().appearance {
        Appearance::Auto => adw::ColorScheme::Default,
        Appearance::Light => adw::ColorScheme::ForceLight,
        Appearance::Dark => adw::ColorScheme::ForceDark,
    });
    sync_dark_css(&sm);
}

fn sync_dark_css(sm: &adw::StyleManager) {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    DARK_CSS.with(|c| {
        let mut c = c.borrow_mut();
        if let Some(old) = c.take() {
            gtk::style_context_remove_provider_for_display(&display, &old);
        }
        if sm.is_dark() {
            let p = gtk::CssProvider::new();
            p.load_from_string(include_str!("style-dark.css"));
            gtk::style_context_add_provider_for_display(
                &display,
                &p,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
            );
            *c = Some(p);
        }
    });
}

fn load_css() {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    let p = gtk::CssProvider::new();
    p.load_from_string(include_str!("style.css"));
    gtk::style_context_add_provider_for_display(
        &display,
        &p,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    let sm = adw::StyleManager::default();
    sm.connect_dark_notify(sync_dark_css);
    // Our own icon, when running from the build tree.
    let theme = gtk::IconTheme::for_display(&display);
    let dev_icons = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/icons");
    if dev_icons.is_dir() {
        theme.add_search_path(dev_icons);
    }
}

/// Register the bundled Onest font with fontconfig (OFL).
fn register_font() {
    #[link(name = "fontconfig")]
    extern "C" {
        fn FcConfigAppFontAddFile(
            config: *mut std::ffi::c_void,
            file: *const std::os::raw::c_char,
        ) -> i32;
    }
    for p in [
        std::path::PathBuf::from("/usr/share/purge/fonts/OnestText.ttf"),
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/fonts/OnestText.ttf"),
    ] {
        if p.is_file() {
            if let Ok(c) = std::ffi::CString::new(p.to_string_lossy().as_bytes()) {
                unsafe { FcConfigAppFontAddFile(std::ptr::null_mut(), c.as_ptr()) };
            }
            return;
        }
    }
}

thread_local! {
    /// Categories a due scheduled clean still waits for; empty when none is.
    static SCHEDULED_WAIT: RefCell<Vec<Category>> = const { RefCell::new(Vec::new()) };
    static SCHEDULED_HOOKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A scheduled clean that is due runs now that Purge is open: scan App Caches
/// and Dev Tools, then move the Safe to Clean items to the Trash. Opening
/// the window again while it waits doesn't start a second one.
fn run_scheduled_clean_if_due() {
    let st = state();
    if !purge_core::schedule::is_due(&st.settings.borrow(), purge_core::fsutil::now()) {
        return;
    }
    if SCHEDULED_WAIT.with(|w| !w.borrow().is_empty()) {
        return;
    }
    SCHEDULED_WAIT.with(|w| *w.borrow_mut() = vec![Category::AppCaches, Category::DevTools]);
    // One listener for the app's lifetime.
    if !SCHEDULED_HOOKED.with(|h| h.replace(true)) {
        st.subscribe(|e| {
            let Event::ScanFinished(c) = e else {
                return;
            };
            let all_scanned = SCHEDULED_WAIT.with(|w| {
                let mut w = w.borrow_mut();
                if w.is_empty() {
                    return false;
                }
                w.retain(|x| x != c);
                w.is_empty()
            });
            if all_scanned {
                scheduled_clean_now();
            }
        });
    }
    st.scan(Category::AppCaches);
    st.scan(Category::DevTools);
}

fn scheduled_clean_now() {
    let st = state();
    let items = st.safe_items();
    st.update_settings(|s| s.last_auto_clean = Some(purge_core::fsutil::now()));
    let _ = purge_core::schedule::sync_timer(&st.env, &st.settings.borrow());
    if items.is_empty() {
        return;
    }
    ui::run_clean(items, Trigger::Scheduled, |r| {
        ui::toast(&fill(
            &tr("Scheduled clean: {size} moved to the Trash."),
            &[("size", &purge_core::fsutil::format_size(r.freed()))],
        ));
    });
}

fn maybe_check_updates() {
    let s = state().settings.borrow().clone();
    let day_ago = purge_core::fsutil::now() - 86400;
    if s.check_updates && s.last_update_check.is_none_or(|t| t < day_ago) {
        if let Some(w) = win() {
            w.about.check_now(false);
        }
    }
}

fn build(app: &adw::Application, show: bool) {
    if win().is_some() {
        if show {
            present();
        }
        return;
    }
    load_css();
    apply_appearance();
    ui::preload_icons();
    let w = window::Window::new(app);
    WINDOW.with(|x| *x.borrow_mut() = Some(w.clone()));
    tray::init();
    let st = state();
    if !st.settings.borrow().onboarding_done {
        w.show_onboarding();
    } else {
        // Like the Mac app: opening Purge scans everything on its own.
        st.scan_everything();
        run_scheduled_clean_if_due();
    }
    if show {
        w.win.present();
    }
    glib::timeout_add_seconds_local_once(20, maybe_check_updates);
    if let Ok(dir) = std::env::var("PURGE_SCREENSHOT") {
        screenshots(std::path::PathBuf::from(dir));
    }
    // The scheduled clean also runs when Purge is switched back to.
    w.win.connect_is_active_notify(|w| {
        if w.is_active()
            && state().settings.borrow().onboarding_done
            && !state().cleaning.get()
            && !state().any_scanning()
        {
            run_scheduled_clean_if_due();
        }
    });
}

/// Development aid: open on `PURGE_PAGE`, render the window to a PNG, quit.
fn screenshots(dir: std::path::PathBuf) {
    let page = std::env::var("PURGE_PAGE").unwrap_or_else(|_| "overview".into());
    let _ = std::fs::create_dir_all(&dir);
    let p2 = page.clone();
    glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || {
        state().emit(Event::Navigate(p2))
    });
    glib::timeout_add_local_once(std::time::Duration::from_millis(9000), move || {
        if let Some(w) = win() {
            let paintable = gtk::WidgetPaintable::new(Some(&w.win));
            let snap = gtk::Snapshot::new();
            paintable.snapshot(&snap, w.win.width() as f64, w.win.height() as f64);
            if let (Some(node), Some(r)) = (snap.to_node(), w.win.renderer()) {
                let _ = r
                    .render_texture(node, None)
                    .save_to_png(dir.join(format!("{}.png", page.replace(':', "-"))));
            } else {
                eprintln!("nothing to render");
            }
        }
        quit();
    });
}

fn main() -> glib::ExitCode {
    purge_core::i18n::init(&purge_core::i18n::default_locale_dir());
    register_font();
    // The scanners' parallel walks share rayon's pool; it runs below the
    // window's priority so drawing never waits behind a scan.
    let _ = rayon::ThreadPoolBuilder::new()
        .start_handler(|_| state::lower_priority())
        .build_global();
    let app = adw::Application::builder()
        .application_id(purge_core::integration::APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    app.connect_startup(|app| {
        state::init();
        // The search provider answers even when Purge was started by D-Bus
        // with no window; the window is built when a result is activated.
        if let Some(conn) = app.dbus_connection() {
            search::register(&conn);
        }
        // Search needs the app list.
        let st = state::state();
        if st.items(Category::Apps).is_empty() || purge_core::scan::apps::registry().is_empty() {
            let env = st.env.clone();
            let extra = st.settings.borrow().app_folders.clone();
            std::thread::spawn(move || {
                state::lower_priority();
                purge_core::scan::apps::discover(&env, &extra);
            });
        }
    });
    app.connect_command_line(|app, cmd| {
        let args: Vec<String> = cmd
            .arguments()
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let hidden = args.iter().any(|a| a == "--hidden") && state().settings.borrow().keep_in_tray;
        build(app, !hidden);
        let mut it = args.iter().skip(1);
        while let Some(a) = it.next() {
            match a.as_str() {
                "--uninstall" => {
                    if let Some(p) = it.next() {
                        present();
                        views::uninstaller::uninstall_path(std::path::Path::new(p));
                    }
                }
                "--review-handoff" => {
                    present();
                    views::uninstaller::review_handoffs();
                }
                "--scan" => state().scan_everything(),
                _ => {}
            }
        }
        glib::ExitCode::SUCCESS
    });
    app.connect_activate(|app| build(app, true));
    app.connect_shutdown(|_| views::about::install_on_quit());
    app.run()
}
