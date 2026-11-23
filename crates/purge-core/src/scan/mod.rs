//! Scanners. Each one streams items to a sink as it finds them, and exposes
//! the `recheck_*` functions the deletion gate calls.

pub mod ai;
pub mod apps;
pub mod caches;
pub mod clitools;
pub mod dev;
pub mod everything;
pub mod large;
pub mod leftovers;
pub mod projects;
pub mod system;

use crate::env::Env;
use crate::model::{Category, Item};
use crate::store::Settings;

pub type Sink<'a> = &'a (dyn Fn(Item) + Sync);

/// Everything a scan needs to know.
#[derive(Clone)]
pub struct ScanContext {
    pub env: Env,
    pub settings: Settings,
}

impl ScanContext {
    pub fn load(env: &Env) -> ScanContext {
        ScanContext {
            env: env.clone(),
            settings: Settings::load(env),
        }
    }

    pub fn excluded(&self, p: &std::path::Path) -> bool {
        crate::safety::is_excluded(p, &self.settings.excluded)
    }
}

/// Run one category's scan, streaming items.
pub fn scan_category(cat: Category, ctx: &ScanContext, sink: Sink) {
    match cat {
        Category::AppCaches => caches::scan(ctx, sink),
        Category::DevTools => {
            dev::scan(ctx, sink);
            projects::scan(ctx, sink);
        }
        Category::LargeFiles => {
            large::scan(ctx, sink);
            ai::scan(ctx, sink);
        }
        Category::Apps => apps::scan_installed(ctx, sink),
        Category::Leftovers => leftovers::scan(ctx, sink),
        Category::CliTools => clitools::scan(ctx, sink),
        Category::System => system::scan(ctx, sink),
    }
}

/// Collect a scan into a vector (CLI and tests).
pub fn collect(cat: Category, ctx: &ScanContext) -> Vec<Item> {
    let out = std::sync::Mutex::new(vec![]);
    scan_category(cat, ctx, &|i| out.lock().unwrap().push(i));
    let mut v = out.into_inner().unwrap();
    if cat == Category::LargeFiles {
        large::mark_duplicates(&mut v);
    }
    v
}

/// Measure a list of paths in parallel and return items with sizes, dropping
/// empty ones.
pub fn sized(items: Vec<Item>, sink: Sink) {
    use rayon::prelude::*;
    items.into_par_iter().for_each(|mut it| {
        let mut size = 0;
        let mut newest = None;
        for p in &it.paths {
            let (s, n) = crate::fsutil::size_and_newest(p);
            size += s;
            newest = newest.max(n);
        }
        it.size = size;
        if it.modified.is_none() {
            it.modified = newest;
        }
        if it.size > 0 {
            sink(it);
        }
    });
}
