//! Everything Orson Code does, apart from drawing it.

pub mod acp;
pub mod agents;
pub mod apps;
pub mod check;
pub mod engine;
pub mod git;
pub mod hermes;
pub mod link;
pub mod local;
pub mod local_agent;
pub mod models;
pub mod notes;
pub mod os;
pub mod proc;
pub mod sandbox;
pub mod setup;
pub mod sites;
pub mod store;
pub mod term;
pub mod types;
pub mod vm;

pub use engine::{Call, Engine};

/// Locks that keep working after a bug elsewhere. The data behind them is only
/// ever replaced whole, so it's never left half changed.
pub(crate) trait Hold<T: ?Sized> { fn hold(&self) -> std::sync::MutexGuard<'_, T>; }
impl<T: ?Sized> Hold<T> for std::sync::Mutex<T> { fn hold(&self) -> std::sync::MutexGuard<'_, T> { self.lock().unwrap_or_else(|e| e.into_inner()) } }

/// Orson starts copies of itself for work that has to be confined or stopped
/// separately. Returns an exit code if this is one of them.
pub fn helper(args: &[String]) -> Option<i32> {
    match args.first().map(String::as_str) {
        Some("local-agent") => { local_agent::main(); Some(0) }
        Some("vm") => Some(vm::client(&args[1..])),
        Some("check") => Some(check::main(&args[1..])),
        #[cfg(windows)]
        Some("fence") => Some(os::fence::main(&args[1..])),
        #[cfg(windows)]
        Some("go") => Some(os::fence::go(&args[1..])),
        Some("hermes") => Some(hermes::main(&args[1..])),
        Some("team") => Some(engine::team::client(&args[1..])),
        Some("memory") => Some(engine::memory::client(&args[1..])),
        Some("apps") => Some(apps::client(&args[1..])),
        _ => None,
    }
}
