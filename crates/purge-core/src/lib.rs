//! Purge core: scanning, safety gates, trash and stores. No UI code lives here.
//!
//! Every removal goes through `delete::FileDeleter`, which re-runs the gate that
//! produced the item, from disk, right before anything moves.

pub mod catalog;
pub mod delete;
pub mod env;
pub mod fsutil;
pub mod i18n;
pub mod integration;
pub mod model;
pub mod process;
pub mod safety;
pub mod scan;
pub mod schedule;
pub mod store;
pub mod trash;
pub mod treemap;

pub use env::Env;
pub use model::{Category, Item, Removal, Rule};
pub use safety::SafetyLevel;
pub mod updater;
