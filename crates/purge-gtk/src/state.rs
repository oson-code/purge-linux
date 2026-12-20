//! App state: scan results per category, settings, the scan queue, and a tiny
//! event bus views subscribe to. Scans run on worker threads and stream
//! results back to the main loop.

use gtk::glib;
use purge_core::delete::{delete_items_caught, record, Report};
use purge_core::model::{Category, Item};
use purge_core::scan::{scan_category, ScanContext};
use purge_core::store::{LastScan, Settings, Trigger};
use purge_core::Env;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    ScanStarted(Category),
    ScanProgress(Category),
    ScanFinished(Category),
    QueueChanged,
    SettingsChanged,
    Cleaned(u64),
    Navigate(String),
}

pub const SCAN_ORDER: [Category; 7] = [
    Category::AppCaches,
    Category::DevTools,
    Category::LargeFiles,
    Category::Apps,
    Category::Leftovers,
    Category::CliTools,
    Category::System,
];

pub struct State {
    pub env: Env,
    pub settings: RefCell<Settings>,
    pub items: RefCell<HashMap<Category, Vec<Item>>>,
    pub scanned_at: RefCell<HashMap<Category, i64>>,
    pub scanning: RefCell<HashSet<Category>>,
    queue: RefCell<VecDeque<Category>>,
    listeners: RefCell<Vec<Rc<dyn Fn(&Event)>>>,
    pub cleaning: Cell<bool>,
    pub hold: RefCell<Option<gtk::gio::ApplicationHoldGuard>>,
    pub everything: RefCell<Option<Vec<purge_core::scan::everything::Group>>>,
}

thread_local! {
    static STATE: RefCell<Option<Rc<State>>> = const { RefCell::new(None) };
}

pub fn state() -> Rc<State> {
    STATE
        .with(|s| s.borrow().clone())
        .expect("state initialised")
}

pub fn init() -> Rc<State> {
    let env = Env::current();
    let settings = Settings::load(&env);
    let st = Rc::new(State {
        settings: RefCell::new(settings),
        items: RefCell::new(HashMap::new()),
        scanned_at: RefCell::new(HashMap::new()),
        scanning: RefCell::new(HashSet::new()),
        queue: RefCell::new(VecDeque::new()),
        listeners: RefCell::new(vec![]),
        cleaning: Cell::new(false),
        hold: RefCell::new(None),
        everything: RefCell::new(None),
        env,
    });
    // Show the last results right away; the new scan replaces them.
    let last = LastScan::load(&st.env);
    for (cat, at, items) in last.scans {
        st.items.borrow_mut().insert(cat, items);
        st.scanned_at.borrow_mut().insert(cat, at);
    }
    STATE.with(|s| *s.borrow_mut() = Some(st.clone()));
    st
}

/// Background work yields the CPU to the window: the calling thread (and the
/// threads it starts, which inherit it) runs at nice 10. When the window is
/// idle the work still gets every core; when it draws, it comes first.
pub fn lower_priority() {
    unsafe {
        let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
        libc::setpriority(libc::PRIO_PROCESS, tid, 10);
    }
}

/// Run `work` on a thread and `done` with its result on the main loop.
pub fn spawn_bg<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(T) + 'static,
) {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        lower_priority();
        let _ = tx.send_blocking(work());
    });
    glib::spawn_future_local(async move {
        if let Ok(v) = rx.recv().await {
            done(v);
        }
    });
}

enum Msg {
    /// Everything found so far.
    Progress(Vec<Item>),
    Done(Vec<Item>),
}

/// How often a running scan shows what it has found so far.
const PROGRESS_EVERY: std::time::Duration = std::time::Duration::from_millis(400);

impl State {
    pub fn subscribe(&self, f: impl Fn(&Event) + 'static) {
        self.listeners.borrow_mut().push(Rc::new(f));
    }

    pub fn emit(&self, e: Event) {
        let ls: Vec<Rc<dyn Fn(&Event)>> = self.listeners.borrow().clone();
        for l in ls {
            l(&e);
        }
    }

    pub fn items(&self, cat: Category) -> Vec<Item> {
        self.items.borrow().get(&cat).cloned().unwrap_or_default()
    }

    /// Look at a category's items without copying them. `f` must not change
    /// the item lists.
    pub fn with_items<R>(&self, cat: Category, f: impl FnOnce(&[Item]) -> R) -> R {
        let items = self.items.borrow();
        f(items.get(&cat).map(|v| v.as_slice()).unwrap_or(&[]))
    }

    pub fn total(&self, cat: Category) -> u64 {
        self.items
            .borrow()
            .get(&cat)
            .map(|v| v.iter().map(|i| i.size).sum())
            .unwrap_or(0)
    }

    pub fn is_scanning(&self, cat: Category) -> bool {
        self.scanning.borrow().contains(&cat)
    }

    pub fn any_scanning(&self) -> bool {
        !self.scanning.borrow().is_empty() || !self.queue.borrow().is_empty()
    }

    pub fn update_settings(&self, f: impl FnOnce(&mut Settings)) {
        {
            let mut s = self.settings.borrow_mut();
            f(&mut s);
            let _ = s.save(&self.env);
        }
        self.emit(Event::SettingsChanged);
    }

    /// Start one category's scan now, streaming results.
    pub fn scan(self: &Rc<Self>, cat: Category) {
        if self.is_scanning(cat) {
            return;
        }
        self.scanning.borrow_mut().insert(cat);
        self.emit(Event::ScanStarted(cat));
        let ctx = ScanContext {
            env: self.env.clone(),
            settings: self.settings.borrow().clone(),
        };
        let (tx, rx) = async_channel::unbounded::<Msg>();
        std::thread::spawn(move || {
            lower_priority();
            // The worker batches what it finds and copies it here, so the
            // main loop gets one message per PROGRESS_EVERY, not one per item.
            let collected = std::sync::Mutex::new((vec![], std::time::Instant::now()));
            scan_category(cat, &ctx, &|i: Item| {
                let mut c = collected.lock().unwrap_or_else(|e| e.into_inner());
                c.0.push(i);
                if c.1.elapsed() >= PROGRESS_EVERY {
                    c.1 = std::time::Instant::now();
                    let _ = tx.send_blocking(Msg::Progress(c.0.clone()));
                }
            });
            let mut all = collected.into_inner().unwrap_or_else(|e| e.into_inner()).0;
            if cat == Category::LargeFiles {
                purge_core::scan::large::mark_duplicates(&mut all);
            }
            LastScan::put(&ctx.env, cat, &all);
            let _ = tx.send_blocking(Msg::Done(all));
        });
        let st = self.clone();
        glib::spawn_future_local(async move {
            while let Ok(msg) = rx.recv().await {
                match msg {
                    Msg::Progress(found) => {
                        st.items.borrow_mut().insert(cat, found);
                        st.emit(Event::ScanProgress(cat));
                    }
                    Msg::Done(all) => {
                        st.items.borrow_mut().insert(cat, all);
                        st.scanned_at
                            .borrow_mut()
                            .insert(cat, purge_core::fsutil::now());
                        break;
                    }
                }
            }
            st.scanning.borrow_mut().remove(&cat);
            st.emit(Event::ScanFinished(cat));
            st.next_in_queue();
        });
    }

    /// Scan Everything: one category at a time so the computer stays responsive.
    pub fn scan_everything(self: &Rc<Self>) {
        {
            let mut q = self.queue.borrow_mut();
            for c in SCAN_ORDER {
                if !q.contains(&c) && !self.scanning.borrow().contains(&c) {
                    q.push_back(c);
                }
            }
        }
        self.emit(Event::QueueChanged);
        if self.scanning.borrow().is_empty() {
            self.next_in_queue();
        }
    }

    fn next_in_queue(self: &Rc<Self>) {
        if !self.scanning.borrow().is_empty() {
            return;
        }
        let next = self.queue.borrow_mut().pop_front();
        self.emit(Event::QueueChanged);
        if let Some(c) = next {
            self.scan(c);
        }
    }

    pub fn queued(&self) -> Vec<Category> {
        self.queue.borrow().iter().copied().collect()
    }

    /// Items Clean Safe Items takes.
    pub fn safe_items(&self) -> Vec<Item> {
        let items = self.items.borrow();
        [Category::AppCaches, Category::DevTools]
            .iter()
            .flat_map(|c| items.get(c).cloned().unwrap_or_default())
            .filter(|i| i.counts_as_safe_cleanup())
            .collect()
    }

    /// Remove items on a worker thread; refresh the touched categories after.
    pub fn clean(
        self: &Rc<Self>,
        items: Vec<Item>,
        trigger: Trigger,
        progress: impl Fn(usize, usize, String) + 'static,
        done: impl FnOnce(Report) + 'static,
    ) {
        self.cleaning.set(true);
        let env = self.env.clone();
        let cats: HashSet<Category> = items.iter().map(|i| i.category).collect();
        let (ptx, prx) = async_channel::unbounded::<(usize, usize, String)>();
        glib::spawn_future_local(async move {
            while let Ok((a, b, n)) = prx.recv().await {
                progress(a, b, n);
            }
        });
        let st = self.clone();
        spawn_bg(
            move || {
                // A panic must not leave `cleaning` set for good.
                let r = delete_items_caught(&items, trigger, &env, &|a, b, n| {
                    let _ = ptx.send_blocking((a, b, n.to_string()));
                });
                record(&env, &r);
                (r, items)
            },
            move |(report, items)| {
                st.cleaning.set(false);
                // Drop what went from the lists right away, then rescan.
                let gone: HashSet<String> = report
                    .entry
                    .lines
                    .iter()
                    .zip(items.iter())
                    .filter(|(l, _)| !matches!(l.outcome, purge_core::store::Outcome::Skipped(_)))
                    .map(|(_, i)| i.id.clone())
                    .collect();
                {
                    let mut all = st.items.borrow_mut();
                    for c in &cats {
                        if let Some(v) = all.get_mut(c) {
                            v.retain(|i| !gone.contains(&i.id));
                        }
                    }
                }
                // `record` saved the new total to disk under the settings
                // lock; reloading the whole file here could undo a change
                // made in the window meanwhile.
                st.settings.borrow_mut().lifetime_freed += report.freed();
                st.emit(Event::Cleaned(report.freed()));
                for c in cats {
                    st.emit(Event::ScanFinished(c));
                }
                done(report);
            },
        );
    }
}
