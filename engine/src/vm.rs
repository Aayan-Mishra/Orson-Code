//! Throwaway Linux machines, for checks and for whatever an agent would rather not run here.

use crate::Hold;
use crate::git::{self, Res};
use crate::local::MEMORY;
use crate::os::{self, UnixListener, UnixStream};
use crate::proc::{self, Cancel, Output, Run, quick};
use crate::setup;
use crate::types::{Need, VmInfo};
use serde_json::{Value, json};
use std::collections::{HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// A limited number of places, for whoever comes first.
pub struct Slots { line: Mutex<Line>, changed: Condvar }
struct Line { places: usize, taken: usize, next: u64, waiting: VecDeque<u64> }
pub struct Slot<'a>(&'a Slots);
impl Slots {
    pub fn new(places: usize) -> Self { Slots { line: Mutex::new(Line { places, taken: 0, next: 0, waiting: VecDeque::new() }), changed: Condvar::new() } }
    pub fn full(&self) -> bool { let l = self.line.hold(); l.taken >= l.places }
    /// With fewer places than are taken, nobody has to leave, but nobody new gets in for a while.
    pub fn resize(&self, places: usize) { self.line.hold().places = places; self.changed.notify_all(); }
    /// None if cancelled while waiting.
    pub fn take(&self, cancel: &Cancel) -> Option<Slot<'_>> {
        let mut l = self.line.hold();
        let me = l.next;
        l.next += 1;
        l.waiting.push_back(me);
        loop {
            let (gone, turn) = (cancel.cancelled(), l.taken < l.places && l.waiting.front() == Some(&me));
            if gone || turn {
                l.waiting.retain(|w| *w != me);
                if !gone { l.taken += 1; }
                // Whoever is next may be able to go too.
                self.changed.notify_all();
                // Only made if it's wanted: dropping one gives a place back.
                return if gone { None } else { Some(Slot(self)) };
            }
            l = self.changed.wait_timeout(l, Duration::from_millis(150)).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}
impl Drop for Slot<'_> { fn drop(&mut self) { self.0.line.hold().taken -= 1; self.0.changed.notify_all(); } }

fn gb() -> f64 { *MEMORY as f64 / 1_073_741_824.0 }
fn vm_memory_mb() -> usize { if gb() < 12.0 { 1536 } else { 3072 } }
/// Leave 4 GB for the system and the agents themselves.
static SLOTS: LazyLock<Slots> = LazyLock::new(|| Slots::new((((gb() - 4.0) * 1024.0) as usize / vm_memory_mb()).max(1)));
/// VMs outlive the command that starts them, so they're tracked by name.
static LIVE: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
static DRIVER: Mutex<Option<&str>> = Mutex::new(None);
const LINUX: bool = cfg!(target_os = "linux");

pub fn probe() -> VmInfo {
    let found = |bin: &'static str, name: &str, is_vm: bool| { *DRIVER.hold() = Some(bin); sweep(bin); VmInfo { ready: true, is_vm, name: Some(name.into()), reason: None, fix: None } };
    let apple = cfg!(target_os = "macos").then(|| quick(&["container", "system", "status"], 10));
    if apple.as_ref().is_some_and(|r| r.ok()) { return found("container", "Apple container", true); }
    // The clients work without an engine, so ask for the engine's version.
    if quick(&["docker", "version", "--format", "{{.Server.Version}}"], 10).ok() { return found("docker", "Docker", !LINUX); }
    if quick(&["podman", "info", "--format", "{{.Version.Version}}"], 10).ok() { return found("podman", "Podman", !LINUX); }
    *DRIVER.hold() = None;
    let fix = setup::vm(apple.is_some_and(|r| !r.missing));
    let reason = if fix.need == Need::Start { "Apple's container tool isn't running" } else if fix.command.is_some() { "Apple's container tool isn't installed" } else { "Docker or Podman isn't running" };
    VmInfo { ready: false, is_vm: false, name: None, reason: Some(reason.into()), fix: Some(fix) }
}
pub fn ready() -> bool { DRIVER.hold().is_some() }

pub fn id() -> String { let mut b = [0u8; 4]; getrandom::fill(&mut b).expect("the system has randomness"); b.iter().map(|x| format!("{x:02x}")).collect() }

/// Printed first, to tell a VM that never started from a command that failed.
const STARTED: &str = "__orson_vm_started__";
/// Remove VMs left behind by an Orson that crashed.
fn sweep(bin: &str) {
    let all = if bin == "container" { quick(&[bin, "list", "--all", "--quiet"], 15) } else { quick(&[bin, "ps", "--all", "--filter", "name=orson-", "--format", "{{.Names}}"], 15) };
    for name in all.text.split_whitespace() {
        let owner = name.strip_prefix("orson-").and_then(|r| r.split_once('-')).and_then(|r| r.0.parse().ok());
        if owner.is_some_and(|pid| !os::alive(pid)) { quick(&[bin, "rm", "--force", name], 30); }
    }
}

/// One command, one new VM. It sees `source` at /work and a package cache, nothing else.
fn boot(data_dir: &Path, source: &Path, image: &str, cmd: &str, cancel: &Cancel, on_line: Option<&mut dyn FnMut(&str)>) -> Output {
    let failed = |s: &str| Output { text: s.into(), missing: true, ..Default::default() };
    let Some(bin) = *DRIVER.hold() else { return failed("No VM tool is running.") };
    let Some(_slot) = SLOTS.take(cancel) else { return failed("Stopped") };
    let (name, cache) = (format!("orson-{}-{}", std::process::id(), id()), data_dir.join("vm-cache"));
    if let Err(e) = std::fs::create_dir_all(&cache) { return failed(&e.to_string()); }
    // Docker on Linux writes as root, which would leave files here nobody else can delete.
    let own = if LINUX && bin == "docker" { let (user, group) = os::ids(); format!("trap 'chown -R {user}:{group} /work /cache' EXIT\n") } else { String::new() };
    let mut argv: Vec<String> = vec![bin.into(), "run".into(), "--rm".into(), "--name".into(), name.clone(), "--memory".into(), format!("{}M", vm_memory_mb()), "--cpus".into(), "2".into()];
    // Or how the download of an image goes would be in the command's output.
    if bin == "container" { argv.extend(["--progress".into(), "none".into()]); } else { argv.push("--quiet".into()); }
    argv.extend(["--volume".into(), format!("{}:/work", source.display()), "--volume".into(), format!("{}:/cache", cache.display()), "--workdir".into(), "/work".into()]);
    for e in ["CI=1", "npm_config_cache=/cache/npm", "PIP_CACHE_DIR=/cache/pip", "npm_config_update_notifier=false"] { argv.extend(["--env".into(), e.into()]); }
    argv.extend([image.into(), "sh".into(), "-c".into(), format!("echo {STARTED}\n{own}{cmd}")]);
    LIVE.hold().insert(name.clone());
    // Stopping the client doesn't stop the VM.
    let doomed = name.clone();
    cancel.on_cancel(move || { std::thread::spawn(move || quick(&[bin, "rm", "--force", &doomed], 30)); });
    // The first run also downloads the image.
    let (mut started, mut on_line) = (false, on_line);
    let mut line = |l: &str| if l == STARTED { started = true } else if let Some(f) = on_line.as_mut() { f(l) };
    let mut out = proc::run(Run { cancel: Some(cancel), on_line: Some(&mut line), ..Run::new(&argv, data_dir, Duration::from_secs(1800)) });
    out.text = out.text.replacen(&format!("{STARTED}\n"), "", 1);
    out.missing = !started;
    quick(&[bin, "rm", "--force", &name], 30);
    LIVE.hold().remove(&name);
    out
}
pub fn shutdown() {
    let Some(bin) = *DRIVER.hold() else { return };
    let names: Vec<String> = LIVE.hold().drain().collect();
    std::thread::scope(|s| for n in &names { s.spawn(move || quick(&[bin, "rm", "--force", n], 10)); });
}

struct Scratch(PathBuf);
impl Scratch {
    fn new(data_dir: &Path) -> Res<Self> { let d = data_dir.join("vm").join(id()); std::fs::create_dir_all(&d).map_err(|e| e.to_string())?; Ok(Scratch(d)) }
}
impl Drop for Scratch { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

/// Run a check against exactly the files in a commit.
pub fn check(data_dir: &Path, project: &Path, commit: &str, image: &str, setup: &str, cmd: &str, cancel: &Cancel) -> Res<Output> {
    let dir = Scratch::new(data_dir)?;
    git::export(project, commit, &dir.0)?;
    let cmd = if setup.is_empty() { cmd.to_string() } else { format!("{{ {setup}\n}} && {{ {cmd}\n}}") };
    let out = boot(data_dir, &dir.0, image, &cmd, cancel, None);
    // That's no reflection on the code, so it mustn't count as a failed check.
    if out.missing && !cancel.cancelled() { return Err(format!("The VM for the check didn't start.\n{}", proc::tail(out.text.trim(), 1_500))); }
    Ok(out)
}

pub type OnRun = Arc<dyn Fn(&str, &Output, Duration) + Send + Sync>;
/// The other end of `orson-vm` and `orson-team`. Each thread gets its own sockets and
/// can't reach the others, so holding one says which thread is asking.
pub struct Broker { stop: Arc<AtomicBool>, socket: PathBuf }
impl Broker {
    pub fn start(data_dir: PathBuf, socket: PathBuf, worktree: PathBuf, image: String, cancel: Cancel, on_run: OnRun) -> Res<Broker> {
        Broker::listen(socket, move |conn| { let _ = serve(conn, &data_dir, &worktree, &image, &cancel, &on_run); }).map_err(|e| format!("Couldn't offer VMs to the agent: {e}"))
    }
    pub fn listen(socket: PathBuf, answer: impl Fn(UnixStream) + Send + Sync + 'static) -> Res<Broker> {
        let _ = std::fs::remove_file(&socket);
        let (listener, answer) = (UnixListener::bind(&socket).map_err(|e| e.to_string())?, Arc::new(answer));
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::spawn(move || while !stopped.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((conn, _)) => { let answer = answer.clone(); std::thread::spawn(move || answer(conn)); }
                Err(_) => std::thread::sleep(Duration::from_millis(40)),
            }
        });
        Ok(Broker { stop, socket })
    }
}
impl Drop for Broker { fn drop(&mut self) { self.stop.store(true, Ordering::SeqCst); let _ = std::fs::remove_file(&self.socket); } }

fn serve(conn: UnixStream, data_dir: &Path, worktree: &Path, image: &str, thread: &Cancel, on_run: &OnRun) -> std::io::Result<()> {
    conn.set_nonblocking(false)?;
    let mut line = String::new();
    let mut from = BufReader::new(conn.try_clone()?.take(200_000));
    from.read_line(&mut line)?;
    let cmd = serde_json::from_str::<Value>(&line).ok().and_then(|v| v["cmd"].as_str().map(String::from)).unwrap_or_default();
    let mut to = conn.try_clone()?;
    let mut send = |v: Value| { let _ = writeln!(to, "{v}"); };
    // Stop if the thread stops, or if whoever asked goes away.
    let cancel = Cancel::default();
    let both = cancel.clone();
    thread.on_cancel(move || both.cancel());
    let gone = cancel.clone();
    std::thread::spawn(move || { let _ = from.read(&mut [0u8; 1]); gone.cancel(); });

    if SLOTS.full() { send(json!({ "out": "[orson-vm] Waiting for a free VM..." })); }
    let start = Instant::now();
    let result = Scratch::new(data_dir).and_then(|dir| {
        git::copy_dir(worktree, &dir.0, &[".git", "node_modules", ".venv", "target"]).map_err(|e| e.to_string())?;
        Ok(boot(data_dir, &dir.0, image, &format!("{{ {cmd}\n}} 2>&1"), &cancel, Some(&mut |l| send(json!({ "out": l })))))
    });
    match result {
        Ok(out) => {
            if out.code.is_none() || !out.stderr.is_empty() { send(json!({ "out": if out.timed_out { "[orson-vm] Stopped: it took too long." } else if out.stderr.is_empty() { out.text.trim() } else { out.stderr.trim() } })); }
            on_run(&cmd, &out, start.elapsed());
            send(json!({ "exit": out.code.unwrap_or(1) }));
        }
        Err(e) => { send(json!({ "out": format!("[orson-vm] {e}") })); send(json!({ "exit": 1 })); }
    }
    conn.shutdown(std::net::Shutdown::Both)
}

/// What runs when an agent calls `orson-vm '<command>'`.
pub fn client(args: &[String]) -> i32 {
    let cmd = args.join(" ");
    // cmd passes on single quotes, which mean nothing to it, instead of taking them off.
    let cmd = cmd.strip_prefix('\'').and_then(|c| c.strip_suffix('\'')).filter(|_| cfg!(windows)).map_or(cmd.clone(), String::from);
    if cmd.trim().is_empty() || cmd == "--help" || cmd == "-h" {
        println!("Usage: orson-vm '<command>'\nRuns the command in a new Linux machine with a copy of this folder at /work, then deletes it.\nNothing it does reaches this computer. Nothing is kept between calls, so chain steps with &&.");
        return if cmd.is_empty() { 2 } else { 0 };
    }
    let Some(socket) = std::env::var_os("ORSON_VM_SOCKET") else { eprintln!("orson-vm: no VM is available here."); return 127 };
    let mut conn = match UnixStream::connect(socket) { Ok(c) => c, Err(e) => { eprintln!("orson-vm: {e}"); return 1 } };
    if writeln!(conn, "{}", json!({ "cmd": cmd })).is_err() { return 1; }
    for l in BufReader::new(conn).lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<Value>(&l) else { continue };
        if let Some(o) = v["out"].as_str() { println!("{o}"); }
        if let Some(c) = v["exit"].as_i64() { return c as i32; }
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    #[test]
    fn leaving_the_line_frees_nothing_and_holds_nobody_up() {
        let (slots, gone, here) = (Slots::new(1), Cancel::default(), Cancel::default());
        let first = slots.take(&here).unwrap();
        std::thread::scope(|s| {
            let quitter = s.spawn(|| slots.take(&gone).is_none());
            std::thread::sleep(Duration::from_millis(50));
            let next = s.spawn(|| slots.take(&here).is_some());
            gone.cancel();
            assert!(quitter.join().unwrap());
            assert!(slots.full() && !next.is_finished(), "the first one still has the only place");
            drop(first);
            let start = Instant::now();
            assert!(next.join().unwrap() && start.elapsed() < Duration::from_secs(2));
        });
        assert!(!slots.full());
    }
}
