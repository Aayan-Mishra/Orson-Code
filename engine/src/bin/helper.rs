//! The parts of Orson that run as their own process, without the app around them.
fn main() { if let Some(code) = orson::helper(&std::env::args().skip(1).collect::<Vec<_>>()) { std::process::exit(code); } }
