//! Orson's hands: the one program that may look at and work in the user's other apps.
//!
//! It's an app of its own inside Orson Code, and not part of it, for two reasons. Whatever a
//! program starts gets its permissions as well, and Orson starts agents. And macOS forgets a
//! permission when the program changes, which Orson does with every version and this rarely does.
//!
//! It runs only while agents are in the user's apps. It does what Orson tells it through a socket
//! and decides nothing: what agents may do is up to `engine/src/apps.rs`. It hangs up on anyone
//! who isn't the Orson Code it came with.
//!
//! Orson sends lines of `{id, do, …}` and gets `{id, ok}` or `{id, error}`. In between it hears
//! `{touched, at}` when the user clicks or types in an app, and `{esc}` when they press Esc twice.

#[cfg(target_os = "macos")]
mod mac;

fn main() {
    #[cfg(target_os = "macos")]
    mac::main();
    #[cfg(not(target_os = "macos"))]
    eprintln!("This only does something on a Mac.");
}
