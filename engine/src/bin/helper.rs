//! The parts of Orson that run as their own process, without the app around them. Only for tests.
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Whether a socket lets this program in.
    if let [what, at] = &args[..] && what == "knock" { return println!("{}", if orson::os::UnixStream::connect(at).is_ok() { "open" } else { "closed" }); }
    if let Some(code) = orson::helper(&args) { std::process::exit(code); }
}
