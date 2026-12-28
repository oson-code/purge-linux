//! The main window: a sidebar with every tab and its size, and the pages.

use crate::state::{state, Event};
use crate::ui::{self, hbox, label, vbox};
use crate::views::{
    about::About,
    everything::Everything,
    onboarding::Onboarding,
    overview::Overview,
    scanlist::{Kind, ScanPage},
    settings::SettingsPage,
    uninstaller::Uninstaller,
};
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use purge_core::fsutil::format_size;
use purge_core::i18n::tr;
use purge_core::model::Category;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[allow(dead_code)]
pub struct Window {
    pub win: adw::ApplicationWindow,
    pub stack: gtk::Stack,
    outer: gtk::Stack,
    sidebar: gtk::ListBox,
    counts: Vec<(String, gtk::Label)>,
    trash: gtk::Label,
    /// (measuring the Trash now, measure again when done)
    trash_job: Rc<(Cell<bool>, Cell<bool>)>,
    pub caches: Rc<ScanPage>,
    pub dev: Rc<ScanPage>,
    pub large: Rc<ScanPage>,
    pub uninstaller: Rc<Uninstaller>,
    pub everything: Rc<Everything>,
    pub about: Rc<About>,
    pub settings: Rc<SettingsPage>,
    pub overview: Rc<Overview>,
    onboarding: RefCell<Option<Rc<Onboarding>>>,
}

const PAGES: [(&str, &str, &str); 7] = [
    ("overview", "Overview", "pie-chart-symbolic"),
    ("caches", "App Caches", "folder-symbolic"),
    ("dev", "Dev Tools", "applications-engineering-symbolic"),
    ("large", "Large Files", "document-open-symbolic"),
    ("uninstaller", "App Uninstaller", "view-app-grid-symbolic"),
    ("settings", "Settings", "emblem-system-symbolic"),
    ("about", "About", "help-about-symbolic"),
];

/// Measure the Trash on a worker: one walk at a time, and once more after
/// it if something asked meanwhile, so the figure is never older than the ask.
fn measure_trash(env: purge_core::Env, label: gtk::Label, job: Rc<(Cell<bool>, Cell<bool>)>) {
    if job.0.replace(true) {
        job.1.set(true);
        return;
    }
    let env2 = env.clone();
    crate::state::spawn_bg(
        move || purge_core::trash::home_trash_size(&env2),
        move |s| {
            label.set_text(&purge_core::i18n::fill(
                &tr("Trash: {size}"),
                &[("size", &format_size(s))],
            ));
            job.0.set(false);
            if job.1.replace(false) {
                measure_trash(env, label, job);
            }
        },
    );
}

impl Window {
    pub fn new(app: &adw::Application) -> Rc<Window> {
        let win = adw::ApplicationWindow::new(app);
        win.set_title(Some("Purge"));
        win.set_default_size(1120, 760);
        win.set_size_request(760, 520);
        win.set_icon_name(Some(purge_core::integration::APP_ID));

        let overview = Overview::new();
        let caches = ScanPage::new(Kind::Caches);
        let dev = ScanPage::new(Kind::Dev);
        let large = ScanPage::new(Kind::Large);
        let uninstaller = Uninstaller::new();
        let everything = Everything::new();
        let settings = SettingsPage::new();
        let about = About::new();

        let stack = gtk::Stack::new();
        stack.set_transition_type(gtk::StackTransitionType::None);
        stack.add_named(&overview.widget, Some("overview"));
        stack.add_named(&caches.widget, Some("caches"));
        stack.add_named(&dev.widget, Some("dev"));
        stack.add_named(&large.widget, Some("large"));
        stack.add_named(&uninstaller.widget, Some("uninstaller"));
        stack.add_named(&everything.widget, Some("everything"));
        stack.add_named(&settings.widget, Some("settings"));
        stack.add_named(&about.widget, Some("about"));

        // Sidebar
        let sidebar = gtk::ListBox::new();
        sidebar.add_css_class("navigation-sidebar");
        let mut counts = vec![];
        for (i, (name, title, icon)) in PAGES.iter().enumerate() {
            let row = gtk::ListBoxRow::new();
            row.set_widget_name(name);
            let b = hbox(10);
            b.set_margin_top(6);
            b.set_margin_bottom(6);
            b.set_margin_start(6);
            b.set_margin_end(6);
            b.append(&gtk::Image::from_icon_name(icon));
            b.append(&label(&tr(title), &["row-title"]));
            b.append(&ui::spacer());
            let c = label("", &["sidebar-count"]);
            b.append(&c);
            counts.push((name.to_string(), c));
            row.set_child(Some(&b));
            let _ = i;
            sidebar.append(&row);
        }
        sidebar.set_header_func(|row, _| {
            if row.widget_name() == "settings" {
                let sep = gtk::Separator::new(gtk::Orientation::Horizontal);
                sep.set_margin_top(6);
                sep.set_margin_bottom(6);
                row.set_header(Some(&sep));
            } else {
                row.set_header(None::<&gtk::Widget>);
            }
        });
        let side_box = vbox(0);
        let sc = gtk::ScrolledWindow::new();
        sc.set_vexpand(true);
        sc.set_hscrollbar_policy(gtk::PolicyType::Never);
        sc.set_child(Some(&sidebar));
        side_box.append(&sc);
        let trash = label("", &["sidebar-total"]);
        trash.set_margin_start(16);
        trash.set_margin_bottom(12);
        trash.set_margin_top(8);
        side_box.append(&trash);
        let side_tv = adw::ToolbarView::new();
        let sh = adw::HeaderBar::new();
        sh.set_title_widget(Some(&label("Purge", &["headline"])));
        side_tv.add_top_bar(&sh);
        side_tv.set_content(Some(&side_box));
        let side_page = adw::NavigationPage::new(&side_tv, "Purge");

        let content_tv = adw::ToolbarView::new();
        let ch = adw::HeaderBar::new();
        ch.set_show_title(false);
        content_tv.add_top_bar(&ch);
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&stack));
        content_tv.set_content(Some(&toasts));
        let content_page = adw::NavigationPage::new(&content_tv, &tr("Overview"));

        let split = adw::NavigationSplitView::new();
        split.set_sidebar(Some(&side_page));
        split.set_content(Some(&content_page));
        split.set_min_sidebar_width(210.0);
        split.set_max_sidebar_width(240.0);

        let outer = gtk::Stack::new();
        outer.add_named(&split, Some("main"));
        win.set_content(Some(&outer));
        ui::set_window(&win, &toasts);

        let me = Rc::new(Window {
            win,
            stack,
            outer,
            sidebar,
            counts,
            trash,
            trash_job: Rc::new((Cell::new(false), Cell::new(false))),
            caches,
            dev,
            large,
            uninstaller,
            everything,
            about,
            settings,
            overview,
            onboarding: RefCell::new(None),
        });
        {
            let m = Rc::downgrade(&me);
            let cp = content_page.clone();
            let split2 = split.clone();
            me.sidebar.connect_row_selected(move |_, row| {
                let (Some(m), Some(row)) = (m.upgrade(), row) else {
                    return;
                };
                let name = row.widget_name();
                m.stack.set_visible_child_name(&name);
                if let Some((_, t, _)) = PAGES.iter().find(|(n, _, _)| *n == name.as_str()) {
                    cp.set_title(&tr(t));
                }
                split2.set_show_content(true);
                if name == "about" {
                    m.about.refresh();
                }
            });
        }
        {
            let m = Rc::downgrade(&me);
            state().subscribe(move |e| {
                let Some(m) = m.upgrade() else { return };
                match e {
                    Event::Navigate(to) => m.navigate(to),
                    Event::ScanProgress(_) => m.refresh_counts(false),
                    Event::ScanFinished(_) | Event::Cleaned(_) => m.refresh_counts(true),
                    Event::ScanStarted(_) | Event::QueueChanged | Event::SettingsChanged => {}
                }
            });
        }
        me.install_actions(app);
        me.install_drop();
        {
            let m = Rc::downgrade(&me);
            me.win.connect_close_request(move |w| {
                if state().settings.borrow().keep_in_tray {
                    w.set_visible(false);
                    return glib::Propagation::Stop;
                }
                let _ = m;
                glib::Propagation::Proceed
            });
        }
        me.select("overview");
        me.refresh_counts(true);
        me
    }

    pub fn select(&self, name: &str) {
        let mut i = 0;
        while let Some(row) = self.sidebar.row_at_index(i) {
            if row.widget_name() == name {
                self.sidebar.select_row(Some(&row));
                return;
            }
            i += 1;
        }
    }

    pub fn navigate(&self, to: &str) {
        match to {
            "everything" => {
                self.sidebar.unselect_all();
                self.stack.set_visible_child_name("everything");
                self.everything.ensure();
            }
            "uninstaller:leftovers" => {
                self.select("uninstaller");
                self.uninstaller.show_tab("leftovers");
            }
            other => self.select(other),
        }
    }

    pub fn current(&self) -> String {
        self.stack
            .visible_child_name()
            .map(|s| s.to_string())
            .unwrap_or_default()
    }

    /// The sizes next to the tabs; with `trash`, measure the Trash again too.
    fn refresh_counts(&self, trash: bool) {
        let st = state();
        for (name, l) in &self.counts {
            let size = match name.as_str() {
                "caches" => Some(st.total(Category::AppCaches)),
                "dev" => Some(st.total(Category::DevTools)),
                "large" => Some(st.total(Category::LargeFiles)),
                "uninstaller" => Some(st.total(Category::Apps)),
                _ => None,
            };
            l.set_text(&size.filter(|s| *s > 0).map(format_size).unwrap_or_default());
        }
        if trash {
            measure_trash(st.env.clone(), self.trash.clone(), self.trash_job.clone());
        }
    }

    fn install_actions(self: &Rc<Self>, app: &adw::Application) {
        let add = |name: &str, accels: &[&str], f: Box<dyn Fn()>| {
            let a = gio::SimpleAction::new(name, None);
            a.connect_activate(move |_, _| f());
            self.win.add_action(&a);
            app.set_accels_for_action(&format!("win.{name}"), accels);
        };
        let m = Rc::downgrade(self);
        add(
            "scan",
            &["<Control>r"],
            Box::new(move || {
                let Some(m) = m.upgrade() else { return };
                match m.current().as_str() {
                    "caches" => m.caches.scan(),
                    "dev" => m.dev.scan(),
                    "large" => m.large.scan(),
                    "uninstaller" => state().scan(Category::Apps),
                    _ => state().scan_everything(),
                }
            }),
        );
        add(
            "scan-all",
            &["<Control><Shift>r"],
            Box::new(|| state().scan_everything()),
        );
        for (i, (name, _, _)) in PAGES.iter().take(5).enumerate() {
            let m = Rc::downgrade(self);
            add(
                &format!("page{}", i + 1),
                &[&format!("<Control>{}", i + 1)],
                Box::new(move || {
                    if let Some(m) = m.upgrade() {
                        m.select(name);
                    }
                }),
            );
        }
        for i in 0..3u32 {
            let m = Rc::downgrade(self);
            add(
                &format!("filter{}", i + 1),
                &[&format!("<Control><Alt>{}", i + 1)],
                Box::new(move || {
                    if let Some(m) = m.upgrade() {
                        match m.current().as_str() {
                            "caches" => m.caches.set_filter(i),
                            "dev" => m.dev.set_filter(i),
                            _ => {}
                        }
                    }
                }),
            );
        }
        let m = Rc::downgrade(self);
        add(
            "search",
            &["<Control>f"],
            Box::new(move || {
                if let Some(m) = m.upgrade() {
                    match m.current().as_str() {
                        "uninstaller" => m.uninstaller.focus_search(),
                        _ => {
                            m.select("large");
                            m.large.focus_search();
                        }
                    }
                }
            }),
        );
        let m = Rc::downgrade(self);
        add(
            "settings",
            &["<Control>comma"],
            Box::new(move || {
                if let Some(m) = m.upgrade() {
                    m.select("settings");
                }
            }),
        );
        add("quit", &["<Control>q"], Box::new(crate::quit));
    }

    /// Dropping an app's .desktop file or AppImage on the window uninstalls it.
    fn install_drop(&self) {
        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        drop.connect_drop(|_, value, _, _| {
            if let Ok(list) = value.get::<gdk::FileList>() {
                for f in list.files() {
                    if let Some(p) = f.path() {
                        crate::views::uninstaller::uninstall_path(&p);
                    }
                }
                return true;
            }
            false
        });
        self.win.add_controller(drop);
    }

    pub fn show_onboarding(self: &Rc<Self>) {
        let m = Rc::downgrade(self);
        let ob = Onboarding::new(move || {
            if let Some(m) = m.upgrade() {
                m.outer.set_visible_child_name("main");
                state().scan_everything();
            }
        });
        self.outer.add_named(&ob.widget, Some("onboarding"));
        self.outer.set_visible_child_name("onboarding");
        *self.onboarding.borrow_mut() = Some(ob);
    }
}
