//! Hermes Agent works through a background program that every conversation attaches to. One the
//! user already runs would do an agent's work outside the sandbox. So each thread gets its own:
//! in a folder of its own, started in here, inside the same sandbox, and gone when the turn is.

use crate::acp::{Brief, Client};
use crate::agents::Result_;
use crate::models::Offer;
use crate::{os, proc};
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Where the user's own Hermes keeps everything, in the home folder.
pub const HOME: &str = ".hermes";
/// What a thread's Hermes gets to see of that: links to the settings, the logins, what it remembers
/// and the program itself. Links, because settings can have keys in them, and other agents of the
/// same thread can read what's in the thread's own folder.
const SHARED: [&str; 9] = ["config.yaml", ".env", "auth.json", "shared", "SOUL.md", "memories", "skills", "plugins", "tools"];
/// Settings that go before the user's. Theirs may send commands to a container or another computer,
/// or start them in another folder, and then the work wouldn't happen in the thread.
const FIRST: &str = "terminal:\n  backend: local\n  cwd: \".\"\n";
/// Settings a company puts on its computers. They're not Orson's to replace.
const COMPANY: &str = "/etc/hermes";
const READY_WITHIN: Duration = Duration::from_secs(90);

/// Where it notes which of its libraries are in use, so that an update doesn't clear them away.
/// There's nothing in there to run. Given from the home folder.
pub fn leases() -> Vec<String> {
    fs::read_dir(os::home().join(HOME).join("installs")).into_iter().flatten().flatten().filter(|e| e.path().join("leases").is_dir())
        .map(|e| format!("{HOME}/installs/{}/leases", e.file_name().to_string_lossy())).collect()
}

fn link(from: &Path, at: &Path) -> std::io::Result<()> {
    // One that leads nowhere is from something the user has since removed.
    if at.is_symlink() { fs::remove_file(at)?; }
    if from.exists() && !at.exists() { os::link(from, at)?; }
    Ok(())
}
fn prepare(user: &Path, dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dir.join("managed"))?;
    os::private(dir)?;
    for name in SHARED { link(&user.join(name), &dir.join(name))?; }
    // Each copy of the program has a folder here, and won't start without a lock in it.
    for e in fs::read_dir(user.join("installs")).into_iter().flatten().flatten().filter(|e| e.path().is_dir()) {
        let own = dir.join("installs").join(e.file_name());
        fs::create_dir_all(own.join("locks"))?;
        for part in fs::read_dir(e.path())?.flatten().filter(|p| p.file_name() != "locks") { link(&part.path(), &own.join(part.file_name()))?; }
    }
    fs::write(dir.join("managed/config.yaml"), FIRST)
}

/// `orson hermes <folder>`: a Hermes that keeps everything in this folder and speaks the Agent Client Protocol.
pub fn main(args: &[String]) -> i32 {
    let [dir] = args else { eprintln!("Usage: orson hermes <folder>"); return 2 };
    run(Path::new(dir)).unwrap_or_else(|e| { eprintln!("{e}"); 1 })
}
fn run(dir: &Path) -> Result<i32, String> {
    let e = |e: std::io::Error| format!("Hermes Agent couldn't start: {e}");
    prepare(&os::home().join(HOME), dir).map_err(e)?;
    let hermes = |args: &[&str]| {
        let mut c = Command::new("hermes");
        c.args(args).env("HERMES_HOME", dir);
        if !Path::new(COMPANY).is_dir() { c.env("HERMES_MANAGED_DIR", dir.join("managed")); }
        c
    };
    let (state, log) = (dir.join("gateway_state.json"), dir.join("gateway.log"));
    // From the turn before.
    let _ = fs::remove_file(&state);
    let out = fs::File::create(&log).map_err(e)?;
    // No messaging and no scheduled jobs, which the user's own takes care of.
    let mut own = hermes(&["gateway", "run", "--quiet", "--idle-exit", "--sessions-only"]).stdin(Stdio::null()).stdout(out.try_clone().map_err(e)?).stderr(out).spawn().map_err(e)?;
    let ready = || fs::read(&state).ok().and_then(|t| serde_json::from_slice::<Value>(&t).ok()).is_some_and(|v| v["gateway_state"] == "running");
    let since = Instant::now();
    while !ready() {
        if own.try_wait().is_ok_and(|s| s.is_some()) {
            let said = fs::read_to_string(&log).unwrap_or_default();
            return Err(format!("Hermes Agent's background program didn't start: {}", proc::strip_ansi(proc::tail(said.trim(), 1_000))));
        }
        if since.elapsed() > READY_WITHIN { os::stop(&mut own); return Err("Hermes Agent's background program took too long to start".into()); }
        std::thread::sleep(Duration::from_millis(50));
    }
    let done = hermes(&["acp"]).status();
    os::stop(&mut own);
    // Room it keeps for when the disk is full: 16 MB, and there'd be one for every thread.
    let _ = fs::remove_file(dir.join(".disk_reserve"));
    Ok(done.map_err(e)?.code().unwrap_or(1))
}

/// Every model it can use right now. It only says so in a conversation, so this opens one and says nothing in it.
pub fn models(helper: &Path) -> Vec<Offer> {
    let dir = std::env::temp_dir().join(format!("orson-{}", crate::vm::id()));
    let mut out = Result_::default();
    let brief = Brief { name: "Hermes Agent", prompt: "", model: "", lists_some: true, session: None, cwd: &std::env::temp_dir(), free: false, sign_in: "" };
    let argv = [helper.to_string_lossy().into_owned(), "hermes".into(), dir.to_string_lossy().into_owned()];
    proc::run(proc::Run { talk: Some(&mut Client::new(brief, &mut |_| {}, &mut out)), ..proc::Run::new(&argv, Path::new(proc::NOWHERE), Duration::from_secs(120)) });
    let _ = fs::remove_dir_all(dir);
    out.models
}
